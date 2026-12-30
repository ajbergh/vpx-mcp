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
/// Largest configured system script (`core.vbs`, `spike2.vbs`, `VPMKeys.vbs`)
/// read from a script root.
const MAX_SYSTEM_SCRIPT: u64 = 4 * 1024 * 1024;
/// Configured system scripts whose declarations share the table namespace.
const SYSTEM_SCRIPTS: [&str; 3] = ["core.vbs", "spike2.vbs", "VPMKeys.vbs"];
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
        id: "script.core-vbs-collision",
        severity: "warning",
        title: "declaration also present in a configured core or system script",
        why: "VPX loads `core.vbs`, `spike2.vbs` and `VPMKeys.vbs` into the table script's namespace. A table declaration with the same name overrides or collides with the system routine; when the parameter signature differs, the table loads and the call fails at runtime with \"Wrong number of arguments or invalid property assignment\", and even an equal signature can silently replace the table's routine.",
        fix: "Rename the table routine, or match the configured system script's signature when the override is intentional.",
        source: "VPX 10.9 scripts/core.vbs (SolAutoPlunger(p, e)) and the 2026-12-27 tfmt_100h conversion field report",
    },
    RuleSpec {
        id: "script.timer-missing",
        severity: "warning",
        title: "timer referenced by the script with no matching Timer item",
        why: "A `<Name>_Timer` handler, `<Name>.Interval` reference or `vpmTimer` use expects a stored Timer game item with that name. VPinMAME/core.vbs looks timers up by name and fails at runtime (for example \"This table has no timer named PulseTimer\"), while the table still loads.",
        fix: "Add a Timer object with that exact name to the table, or correct/remove the stale timer reference. Match names case-insensitively against the stored Timer items.",
        source: "Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30) and vpxcompat missing-pulse-timer (CI-12)",
    },
    RuleSpec {
        id: "script.solcallback-builtin-collision",
        severity: "warning",
        title: "`SolCallback` handler name collides with a system script built-in",
        why: "A callback handler registered by `SolCallback(n) = \"Name\"` (or `SolModCallback`/`SolMask`) that is also a built-in procedure in the configured `core.vbs`, `spike2.vbs` or `VPMKeys.vbs` overrides or is shadowed by the system definition; calls can fail with \"Wrong number of arguments or invalid property assignment\" or silently run the wrong routine.",
        fix: "Rename the registered handler routine and its definitions, unless the override is intentional and matches the system signature.",
        source: "Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30) and VPX 10.9 scripts/core.vbs built-ins",
    },
    RuleSpec {
        id: "script.handler-object-missing",
        severity: "warning",
        title: "event handler whose object does not exist in the table",
        why: "VPX invokes `Sub X_Hit`, `X_UnHit`, `X_Slingshot` and `X_Spin` for the table object named `X`. If no game item or collection has that name (case-insensitively), the handler is dead code and the event it was meant to drive never reaches it, often because an object was renamed or deleted.",
        fix: "Create or rename the table object to match the handler prefix, or remove/rename the stale handler.",
        source: "Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30) and VPX 10.9 scripting event names",
    },
    RuleSpec {
        id: "object.unreferenced-event-geometry",
        severity: "info",
        title: "event-bearing object never referenced by the script",
        why: "Bumpers, kickers, hit targets and spinners normally drive a script event. A stored object whose name appears nowhere in the script has no handler or direct reference, so its event is unwired (common when objects are copied or renamed).",
        fix: "Add the needed `<Object>_Hit` / `_UnHit` / `_Spin` handler or reference, or confirm the object is intentionally script-free.",
        source: "Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30) and VPX 10.9 scripting part events",
    },
    RuleSpec {
        id: "script.vpm-option-order",
        severity: "warning",
        title: "VPM option flag assigned after controller initialization",
        why: "`UseLamps`, `UseSolenoids` and `UseVPMModSol` are read by the VPM core/controller setup when the table initializes. Assigning them after `Controller.GameName` or `vpmInit` is too late, so the controller runs with the wrong lamp/solenoid configuration.",
        fix: "Move the assignment or `Const` above the controller initialization (in the header with the other VPM option constants, before `LoadVPM`/`Controller.GameName`/`vpmInit`).",
        source: "VPX 10.9 docs/scripting.md (VPM core scripts header) and Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30)",
    },
    RuleSpec {
        id: "script.const-redefinition",
        severity: "warning",
        title: "`Const` declared twice in the same scope",
        why: "The second `Const` of the same name in one scope is rejected or silently overrides the first depending on the host, and converted/injected scripts frequently append duplicate header constants. Class and procedure scopes are separate.",
        fix: "Remove or rename the later `Const`; keep one definition in the global scope.",
        source: "Transformers LE/vpx-mcp_usage_report_whitewood.md §5.5 (2026-12-30)",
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
    /// `new` or `existing` when a baseline was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_state: Option<String>,
}

/// A rule that could not run, and why.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NotRun {
    pub rule: String,
    pub reason: String,
}

/// Counts by severity after exclusions and severity overrides.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SeveritySummary {
    pub warning: usize,
    pub info: usize,
    pub other: usize,
    pub total: usize,
    /// Findings hidden by `--exclude` / severity `off`.
    #[serde(default)]
    pub excluded: usize,
}

/// Baseline comparison summary for CI-style "no new findings" checks.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BaselineSummary {
    pub baseline_findings: usize,
    pub new_findings: usize,
    pub existing_findings: usize,
    pub resolved_findings: usize,
    pub new_only: bool,
}

/// Options accepted by both the CLI and the MCP tool.
#[derive(Debug, Clone, Default)]
pub struct LintOptions {
    pub excluded: BTreeSet<String>,
    pub severity_overrides: BTreeMap<String, String>,
    pub baseline: Option<Vec<Finding>>,
    pub new_only: bool,
}

impl LintOptions {
    pub fn validate(&self) -> Result<()> {
        for rule_id in self.excluded.iter().chain(self.severity_overrides.keys()) {
            if rule(rule_id).is_none() {
                bail!("unknown lint rule id '{rule_id}'");
            }
        }
        for (rule_id, level) in &self.severity_overrides {
            if !matches!(level.as_str(), "warning" | "info" | "off") {
                bail!("severity override for '{rule_id}' must be warning, info or off");
            }
        }
        Ok(())
    }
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
    /// Finding counts by severity after exclusions and overrides.
    #[serde(default)]
    pub summary: SeveritySummary,
    /// Baseline comparison, present only when a baseline was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<BaselineSummary>,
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
        baseline_state: None,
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

/// A procedure parameter list normalized for call-site comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcedureParams {
    /// Rendered parameter list including parentheses, for example `(p, e)`.
    display: String,
    /// Full shape key: parameter count plus optional/array/ByVal/ByRef markers.
    key: String,
    /// Call-shape key: parameter count plus optional/array markers, ignoring
    /// parameter direction because it does not change call-site arity.
    call_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SystemDeclaration {
    script: &'static str,
    kind: &'static str,
    params: ProcedureParams,
}

type SystemDeclarations = BTreeMap<String, Vec<SystemDeclaration>>;

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "sub" => "Sub",
        "function" => "Function",
        "property_get" => "Property Get",
        "property_let" => "Property Let",
        "property_set" => "Property Set",
        _ => "Procedure",
    }
}

fn render_tokens(tokens: &[&Token<'_>]) -> String {
    let mut out = String::new();
    for token in tokens {
        match token {
            Token::Symbol(b',') => {
                out.push_str(", ");
                continue;
            }
            Token::Symbol(b')') => {
                out.push(')');
                continue;
            }
            Token::Symbol(b'(') => {
                out.push('(');
                continue;
            }
            _ => {}
        }
        let text = match token {
            Token::Word(word) => (*word).to_string(),
            Token::Number(number) => (*number).to_string(),
            Token::Quoted(value) => format!("\"{value}\""),
            Token::Symbol(symbol) => char::from(*symbol).to_string(),
            Token::Unterminated => "\"".to_string(),
            Token::Other => "?".to_string(),
        };
        let previous_word = out
            .chars()
            .last()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '"'));
        if previous_word {
            out.push(' ');
        }
        out.push_str(&text);
    }
    out.trim().to_string()
}

fn parameter_shape(tokens: &[&Token<'_>]) -> (String, String) {
    let mut words = BTreeSet::new();
    for token in tokens {
        if let Token::Word(word) = token {
            words.insert(word.to_ascii_lowercase());
        }
    }
    let mut call_shape = String::new();
    if words.contains("optional") {
        call_shape.push_str("optional ");
    }
    if words.contains("paramarray") {
        call_shape.push_str("paramarray ");
    }
    if tokens
        .iter()
        .any(|token| matches!(token, Token::Symbol(b'(')))
    {
        call_shape.push_str("array ");
    }
    let mut shape = call_shape.clone();
    // VBScript parameters are ByRef unless marked ByVal.
    if words.contains("byval") {
        shape.push_str("byval");
    } else {
        shape.push_str("byref");
    }
    (shape, call_shape)
}

/// Parameter signature of a procedure declaration block. Names are ignored for
/// the call-shape key; the rendered list keeps them for the finding message.
fn declaration_params(tokens: &[Token<'_>]) -> ProcedureParams {
    let Some(open) = tokens
        .iter()
        .position(|token| matches!(token, Token::Symbol(b'(')))
    else {
        return ProcedureParams {
            display: "()".to_string(),
            key: "0[]".to_string(),
            call_key: "0[]".to_string(),
        };
    };
    let mut depth = 0usize;
    let mut params: Vec<Vec<&Token<'_>>> = vec![Vec::new()];
    let mut closed = false;
    for token in tokens.iter().skip(open) {
        match token {
            Token::Symbol(b'(') => {
                depth += 1;
                if depth > 1 {
                    params.last_mut().expect("parameter list").push(token);
                }
            }
            Token::Symbol(b')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    closed = true;
                    break;
                }
                params.last_mut().expect("parameter list").push(token);
            }
            Token::Symbol(b',') if depth == 1 => params.push(Vec::new()),
            _ => params.last_mut().expect("parameter list").push(token),
        }
    }
    if !closed || (params.len() == 1 && params[0].is_empty()) {
        params.clear();
    }
    let display = format!(
        "({})",
        params
            .iter()
            .map(|param| render_tokens(param))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let shapes: Vec<(String, String)> = params.iter().map(|param| parameter_shape(param)).collect();
    let key = format!(
        "{}[{}]",
        params.len(),
        shapes
            .iter()
            .map(|(shape, _)| shape.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    let call_key = format!(
        "{}[{}]",
        params.len(),
        shapes
            .iter()
            .map(|(_, call)| call.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    ProcedureParams {
        display,
        key,
        call_key,
    }
}

fn declaration_with_params<'a>(
    tokens: &[Token<'a>],
) -> Option<(&'a str, &'static str, ProcedureParams)> {
    let (name, kind) = declaration(tokens)?;
    Some((name, kind, declaration_params(tokens)))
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

/// Table-object names the statement pass needs for object-binding rules.
#[derive(Debug, Default)]
struct TableContext {
    /// Table name lowercased, so `<Table>_Timer` is not reported as a missing timer.
    table_name: Option<String>,
    /// Every game item and collection name, lowercased.
    all_names: BTreeSet<String>,
    /// Stored Timer game item names, lowercased.
    timer_names: BTreeSet<String>,
    /// Event-bearing game items as (type label, stored name).
    geometry: Vec<(&'static str, String)>,
}

/// Bounded display name for messages and findings; keeps the end of a very
/// long identifier from producing an unbounded report.
fn bounded_label(name: &str) -> String {
    const LIMIT: usize = 64;
    let mut end = name.len().min(LIMIT);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    if end < name.len() {
        format!("{}…", &name[..end])
    } else {
        name[..end].to_string()
    }
}

/// A VBScript identifier safe for name matching (letters, digits, underscore,
/// not starting with a digit).
fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// `Sub Name_Event` split into owner and event when `event` is one of the
/// supplied event suffixes (case-insensitive).
fn split_event<'a>(name: &'a str, events: &[&str]) -> Option<(&'a str, &'a str)> {
    let (owner, event) = name.rsplit_once('_')?;
    if owner.is_empty() || event.is_empty() {
        return None;
    }
    events
        .iter()
        .any(|expected| event.eq_ignore_ascii_case(expected))
        .then_some((owner, event))
}

/// Names introduced by a `Const` statement (`Const a = 1, b = 2`).
fn const_names<'a>(tokens: &[Token<'a>]) -> Vec<&'a str> {
    let mut start = 0;
    while ["public", "private", "global"]
        .iter()
        .any(|keyword| word_is(tokens.get(start), keyword))
    {
        start += 1;
    }
    if !word_is(tokens.get(start), "const") {
        return Vec::new();
    }
    let mut names = Vec::new();
    let mut expect_name = true;
    let mut depth = 0usize;
    for token in tokens.iter().skip(start + 1) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => depth = depth.saturating_sub(1),
            Token::Symbol(b',') if depth == 0 => expect_name = true,
            Token::Word(word) if depth == 0 && expect_name => {
                names.push(*word);
                expect_name = false;
            }
            _ => {}
        }
    }
    names
}

/// `UseLamps = …`, `UseSolenoids = …` or `UseVPMModSol = …` assignment (with
/// optional `Const`/visibility prefix).
fn option_assignment<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    let mut start = 0;
    while ["const", "public", "private"]
        .iter()
        .any(|keyword| word_is(tokens.get(start), keyword))
    {
        start += 1;
    }
    let name = word(tokens.get(start))?;
    if !["uselamps", "usesolenoids", "usevpmmodsol"]
        .iter()
        .any(|option| name.eq_ignore_ascii_case(option))
    {
        return None;
    }
    matches!(tokens.get(start + 1), Some(Token::Symbol(b'='))).then_some(name)
}

/// `Controller.GameName = …` or `.GameName = …` inside `With Controller`.
fn assigns_gamename(tokens: &[Token<'_>]) -> bool {
    let index = if word_is(tokens.first(), "controller")
        && matches!(tokens.get(1), Some(Token::Symbol(b'.')))
    {
        2
    } else if matches!(tokens.first(), Some(Token::Symbol(b'.'))) {
        1
    } else {
        return false;
    };
    word_is(tokens.get(index), "gamename")
        && matches!(tokens.get(index + 1), Some(Token::Symbol(b'=')))
        && tokens.get(index + 2).is_some()
}

/// `vpmInit Me` call.
fn calls_vpm_init(tokens: &[Token<'_>]) -> bool {
    if word_is(tokens.first(), "dim")
        || word_is(tokens.first(), "const")
        || word_is(tokens.first(), "redim")
    {
        return false;
    }
    word_is(tokens.first(), "vpminit")
}

/// Any `vpmTimer` use that expects the core script's PulseTimer object.
fn vpmtimer_reference(tokens: &[Token<'_>]) -> bool {
    if ["dim", "const", "redim", "sub", "function", "property"]
        .iter()
        .any(|keyword| word_is(tokens.first(), keyword))
    {
        return false;
    }
    // `Set vpmTimer = New cvpmTimer` is an object assignment, not a use of the
    // core script helper.
    if word_is(tokens.first(), "set")
        && word_is(tokens.get(1), "vpmtimer")
        && matches!(tokens.get(2), Some(Token::Symbol(b'=')))
    {
        return false;
    }
    tokens.iter().any(|token| word_is(Some(token), "vpmtimer"))
}

/// Clear explicit timer reference `<name>.Interval`.
fn timer_property_reference<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    tokens.windows(3).find_map(|window| {
        let name = word(window.first())?;
        if !matches!(window.get(1), Some(Token::Symbol(b'.'))) {
            return None;
        }
        word_is(window.get(2), "interval").then_some(name)
    })
}

/// Handler name registered by `SolCallback(n) = "Name"` (or the equivalent
/// `SolModCallback`/`SolMask` assignment).
fn callback_registration(tokens: &[Token<'_>]) -> Option<String> {
    let method = word(tokens.first())?;
    if !["solcallback", "solmodcallback", "solmask"]
        .iter()
        .any(|name| method.eq_ignore_ascii_case(name))
    {
        return None;
    }
    if !matches!(tokens.get(1), Some(Token::Symbol(b'('))) {
        return None;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (index, token) in tokens.iter().enumerate().skip(1) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    if !matches!(tokens.get(close + 1), Some(Token::Symbol(b'='))) {
        return None;
    }
    let Some(Token::Quoted(value)) = tokens.get(close + 2) else {
        return None;
    };
    let name = value.trim();
    if name.is_empty() || name.len() > 128 {
        return None;
    }
    Some(name.to_string())
}

/// Findings of the statement pass: the script rules of [`RULES`].
#[allow(clippy::too_many_arguments)]
fn lint_script_with(
    script: &str,
    plugin: Option<&BTreeSet<String>>,
    system: Option<&SystemDeclarations>,
    table: Option<&TableContext>,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let mut procedures: BTreeMap<String, usize> = BTreeMap::new();
    let mut class_stack: Vec<String> = Vec::new();
    let mut procedure: Option<String> = None;
    let mut dims: BTreeSet<String> = BTreeSet::new();
    let mut colours: BTreeSet<String> = BTreeSet::new();
    let mut consts: BTreeMap<String, usize> = BTreeMap::new();
    let mut timer_refs: Vec<(usize, String, &'static str)> = Vec::new();
    let mut callbacks: Vec<(usize, String)> = Vec::new();
    let mut handler_candidates: Vec<(usize, String, String, String)> = Vec::new();
    let mut handler_owners: BTreeSet<String> = BTreeSet::new();
    let mut option_assignments: Vec<(usize, String)> = Vec::new();
    let mut init_line: Option<usize> = None;
    let mut script_words: BTreeSet<String> = BTreeSet::new();
    scan_statements(script, |line, tokens| {
        for token in tokens {
            if let Token::Word(word) = token {
                script_words.insert(word.to_ascii_lowercase());
            }
        }
        // Class blocks scope their members: class methods are not global
        // procedures and do not share the table/system namespace.
        if word_is(tokens.first(), "end") && word_is(tokens.get(1), "class") {
            class_stack.pop();
            dims.clear();
            colours.clear();
            return;
        }
        if word_is(tokens.first(), "class") {
            let name = word(tokens.get(1)).unwrap_or("class").to_ascii_lowercase();
            class_stack.push(name);
            dims.clear();
            colours.clear();
            return;
        }
        if let Some((name, kind)) = declaration(tokens) {
            let params = declaration_params(tokens);
            let lower = name.to_ascii_lowercase();
            let scope = class_stack.join(".");
            let key = format!("{scope}\0{lower}");
            match procedures.get(&key) {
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
                    procedures.insert(key, line);
                }
            }
            dims.clear();
            colours.clear();
            procedure = Some(lower.clone());
            if scope.is_empty() && kind == "sub" {
                if let Some((owner, _)) = split_event(name, &["timer"]) {
                    timer_refs.push((line, owner.to_string(), "handler"));
                    handler_owners.insert(owner.to_ascii_lowercase());
                }
                if let Some((owner, event)) =
                    split_event(name, &["hit", "unhit", "slingshot", "spin"])
                {
                    handler_owners.insert(owner.to_ascii_lowercase());
                    handler_candidates.push((
                        line,
                        name.to_string(),
                        owner.to_string(),
                        event.to_string(),
                    ));
                }
            }
            if let Some(word) = reserved_parameter(tokens) {
                push(
                    findings,
                    "dialect.reserved-parameter",
                    Some(line),
                    None,
                    format!(
                        "'{name}' has a parameter named '{word}'; 'On' is reserved (On Error) and Windows fails at load with \"Expected '('\"",
                    ),
                );
            }
            if scope.is_empty() && plugin.is_some_and(|declared| declared.contains(&lower)) {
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
            if scope.is_empty()
                && let Some(declarations) = system.and_then(|declarations| declarations.get(&lower))
            {
                let own = format!("{} {}{}", kind_label(kind), name, params.display);
                for declaration in declarations {
                    let own_property = kind.starts_with("property_");
                    let external_property = declaration.kind.starts_with("property_");
                    if own_property && external_property && kind != declaration.kind {
                        // Property Get/Let/Set accessors legitimately coexist
                        // under one property name.
                        continue;
                    }
                    let external = format!(
                        "{} {}{}",
                        kind_label(declaration.kind),
                        name,
                        declaration.params.display
                    );
                    let message = if kind != declaration.kind {
                        format!(
                            "'{name}' is declared here as {own} but {} declares {external}; the table loads and a call fails at runtime with \"Wrong number of arguments or invalid property assignment: '{name}'\"",
                            declaration.script
                        )
                    } else if params.call_key != declaration.params.call_key {
                        format!(
                            "'{name}' is declared here as {own} but {} declares {external}; the table loads and a call fails at runtime with \"Wrong number of arguments or invalid property assignment: '{name}'\"",
                            declaration.script
                        )
                    } else if params.key != declaration.params.key {
                        format!(
                            "'{name}' is declared here as {own} but {} declares {external}; the parameter passing direction differs (ByVal/ByRef)",
                            declaration.script
                        )
                    } else {
                        format!(
                            "'{name}' is declared here as {own} with the same signature as {} ({external}); the system definition replaces or shadows the table's routine",
                            declaration.script
                        )
                    };
                    push(
                        findings,
                        "script.core-vbs-collision",
                        Some(line),
                        None,
                        message,
                    );
                }
            }
            return;
        }
        if is_end_procedure(tokens) {
            procedure = None;
            dims.clear();
            colours.clear();
            return;
        }
        let const_scope = format!(
            "{}\0{}\0",
            class_stack.join("."),
            procedure.as_deref().unwrap_or("")
        );
        for name in const_names(tokens) {
            let key = format!("{const_scope}{}", name.to_ascii_lowercase());
            match consts.get(&key) {
                Some(first) => push(
                    findings,
                    "script.const-redefinition",
                    Some(line),
                    None,
                    format!(
                        "'{name}' is already declared with Const on line {first}; the later declaration is a duplicate in the same scope"
                    ),
                ),
                None => {
                    consts.insert(key, line);
                }
            }
        }
        if let Some(name) = option_assignment(tokens) {
            option_assignments.push((line, name.to_string()));
        }
        if assigns_gamename(tokens) || calls_vpm_init(tokens) {
            init_line = Some(init_line.map_or(line, |existing| existing.min(line)));
        }
        if vpmtimer_reference(tokens) {
            timer_refs.push((line, "PulseTimer".to_string(), "vpmTimer"));
        }
        if let Some(owner) = timer_property_reference(tokens) {
            timer_refs.push((line, owner.to_string(), "property"));
        }
        if let Some(name) = callback_registration(tokens) {
            callbacks.push((line, name));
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
    if let Some(table) = table {
        let mut reported_timers: BTreeSet<String> = BTreeSet::new();
        for (line, name, usage) in &timer_refs {
            let lower = name.to_ascii_lowercase();
            if table.table_name.as_deref() == Some(lower.as_str()) {
                continue;
            }
            if table.timer_names.contains(&lower) {
                continue;
            }
            if !reported_timers.insert(lower) {
                continue;
            }
            let label = bounded_label(name);
            let message = if name.eq_ignore_ascii_case("PulseTimer") {
                format!(
                    "vpmTimer is used on line {line} but the table has no Timer item named 'PulseTimer'; VPinMAME/core.vbs fails with \"This table has no timer named PulseTimer\""
                )
            } else {
                format!(
                    "'{label}' is used as a timer via {usage} on line {line}, but the table has no Timer item named '{label}'"
                )
            };
            push(
                findings,
                "script.timer-missing",
                Some(*line),
                Some(&label),
                message,
            );
        }
        for (line, full, owner, event) in &handler_candidates {
            let lower = owner.to_ascii_lowercase();
            if table.table_name.as_deref() == Some(lower.as_str()) {
                continue;
            }
            if table.all_names.contains(&lower) {
                continue;
            }
            let label = bounded_label(owner);
            push(
                findings,
                "script.handler-object-missing",
                Some(*line),
                Some(&label),
                format!(
                    "'{full}' handles {event} for '{label}', but the table has no game item or collection named '{label}'"
                ),
            );
        }
        for (kind, name) in &table.geometry {
            if !valid_identifier(name) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if script_words.contains(&lower) || handler_owners.contains(&lower) {
                continue;
            }
            let label = bounded_label(name);
            push(
                findings,
                "object.unreferenced-event-geometry",
                None,
                Some(&label),
                format!(
                    "{kind} '{label}' is stored in the table but never named in the script; its event is unwired"
                ),
            );
        }
    }
    if let Some(system) = system {
        for (line, name) in &callbacks {
            let lower = name.to_ascii_lowercase();
            if procedures.contains_key(&format!("\0{lower}")) {
                continue;
            }
            let Some(declarations) = system.get(&lower) else {
                continue;
            };
            let system_script = declarations
                .first()
                .map(|declaration| declaration.script)
                .unwrap_or("a system script");
            let label = bounded_label(name);
            push(
                findings,
                "script.solcallback-builtin-collision",
                Some(*line),
                Some(&label),
                format!(
                    "SolCallback registers handler '{label}', which is already a built-in procedure in {system_script}; the callback can be overridden or collide with the system routine"
                ),
            );
        }
    }
    if let Some(initialized) = init_line {
        for (line, name) in &option_assignments {
            if *line > initialized {
                push(
                    findings,
                    "script.vpm-option-order",
                    Some(*line),
                    None,
                    format!(
                        "'{name}' is assigned on line {line}, after controller initialization on line {initialized}; the VPM core scripts read this option during initialization"
                    ),
                );
            }
        }
    }
    Ok(())
}

/// Findings of the statement pass without table or system context.
#[allow(dead_code)]
fn lint_script(
    script: &str,
    plugin: Option<&BTreeSet<String>>,
    system: Option<&SystemDeclarations>,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    lint_script_with(script, plugin, system, None, findings)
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

fn read_bounded_text(path: &Path, limit: u64) -> std::result::Result<String, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|error| format!("cannot open: {error}"))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("is larger than the {limit}-byte limit"));
    }
    // Windows VBScript files are commonly Windows-1252/Latin-1; a lossy decode
    // keeps declarations ASCII-readable instead of failing the whole rule open.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Debug, Default)]
struct RootDeclarations {
    plugin: Option<BTreeSet<String>>,
    system: Option<SystemDeclarations>,
    plugin_reason: Option<String>,
    system_reason: Option<String>,
}

fn roots_unavailable(reason: String) -> RootDeclarations {
    RootDeclarations {
        plugin: None,
        system: None,
        plugin_reason: Some(reason.clone()),
        system_reason: Some(reason),
    }
}

fn scan_script_roots() -> Result<RootDeclarations> {
    let Some(value) = std::env::var_os(SCRIPT_ROOTS_ENV) else {
        return Ok(RootDeclarations::default());
    };
    let text = value.to_string_lossy();
    if text.len() > 16 * 1024 {
        return Ok(roots_unavailable(format!(
            "{SCRIPT_ROOTS_ENV} is larger than 16 KiB; the script-root namespace was not checked"
        )));
    }
    let Ok(roots) = serde_json::from_str::<BTreeMap<String, String>>(&text) else {
        return Ok(roots_unavailable(format!(
            "{SCRIPT_ROOTS_ENV} is not a JSON object of alias to absolute path; the script-root namespace was not checked"
        )));
    };
    if roots.len() > 16 {
        return Ok(roots_unavailable(format!(
            "{SCRIPT_ROOTS_ENV} names {} folders; at most 16 are supported; the script-root namespace was not checked",
            roots.len()
        )));
    }
    scan_script_roots_from(&roots)
}

fn scan_script_roots_from(roots: &BTreeMap<String, String>) -> Result<RootDeclarations> {
    if roots.len() > 16 {
        return Ok(roots_unavailable(format!(
            "{SCRIPT_ROOTS_ENV} names {} folders; at most 16 are supported; the script-root namespace was not checked",
            roots.len()
        )));
    }
    if roots.values().any(|path| !Path::new(path).is_absolute()) {
        return Ok(roots_unavailable(format!(
            "{SCRIPT_ROOTS_ENV} must map aliases to absolute directories; the script-root namespace was not checked"
        )));
    }
    let mut plugin = BTreeSet::new();
    let mut plugin_found = false;
    let mut plugin_problem: Option<String> = None;
    let mut system: SystemDeclarations = BTreeMap::new();
    let mut system_found = false;
    let mut system_problem: Option<String> = None;
    for root in roots.values() {
        let root = Path::new(root);
        let plugin_path = root.join("globalplugin.vbs");
        if plugin_path.is_file() {
            plugin_found = true;
            if plugin_problem.is_none() {
                match read_bounded_text(&plugin_path, MAX_PLUGIN) {
                    Ok(text) => {
                        let mut scanned = BTreeSet::new();
                        match scan_statements(&text, |_, tokens| {
                            if let Some((name, _)) = declaration(tokens) {
                                scanned.insert(name.to_ascii_lowercase());
                            }
                        }) {
                            Ok(_) => plugin.extend(scanned),
                            Err(error) => {
                                plugin_problem = Some(format!(
                                    "{} cannot be scanned: {error:#}",
                                    plugin_path.display()
                                ));
                            }
                        }
                    }
                    Err(error) => {
                        plugin_problem = Some(format!("{} {error}", plugin_path.display()));
                    }
                }
            }
        }
        for script in SYSTEM_SCRIPTS {
            let path = root.join(script);
            if !path.is_file() {
                continue;
            }
            system_found = true;
            if system_problem.is_none() {
                match read_bounded_text(&path, MAX_SYSTEM_SCRIPT) {
                    Ok(text) => {
                        let mut scanned: SystemDeclarations = BTreeMap::new();
                        match scan_statements(&text, |_, tokens| {
                            if let Some((name, kind, params)) = declaration_with_params(tokens) {
                                let entry = scanned.entry(name.to_ascii_lowercase()).or_default();
                                let declaration = SystemDeclaration {
                                    script,
                                    kind,
                                    params,
                                };
                                if !entry.contains(&declaration) {
                                    entry.push(declaration);
                                }
                            }
                        }) {
                            Ok(_) => {
                                for (name, declarations) in scanned {
                                    let entry = system.entry(name).or_default();
                                    for declaration in declarations {
                                        if !entry.contains(&declaration) {
                                            entry.push(declaration);
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                system_problem = Some(format!(
                                    "{} cannot be scanned: {error:#}",
                                    path.display()
                                ));
                            }
                        }
                    }
                    Err(error) => {
                        system_problem = Some(format!("{} {error}", path.display()));
                    }
                }
            }
        }
    }
    Ok(RootDeclarations {
        plugin: (plugin_found && plugin_problem.is_none()).then_some(plugin),
        plugin_reason: plugin_problem
            .map(|problem| format!("{problem}; the plugin namespace was not checked")),
        system: (system_found && system_problem.is_none()).then_some(system),
        system_reason: system_problem
            .map(|problem| format!("{problem}; the system-script namespace was not checked")),
    })
}

/// Lints the embedded script of a table with default options.
#[allow(dead_code)]
pub fn audit(table: &Path) -> Result<ScriptDialect> {
    audit_with(table, &LintOptions::default())
}

fn finding_key(finding: &Finding) -> String {
    format!(
        "{}\u{1f}{:?}\u{1f}{:?}\u{1f}{}",
        finding.rule, finding.line, finding.object, finding.message
    )
}

/// Applies exclusions, severity overrides and an optional baseline to findings.
pub fn apply_options(
    mut findings: Vec<Finding>,
    options: &LintOptions,
) -> Result<(Vec<Finding>, SeveritySummary, Option<BaselineSummary>)> {
    options.validate()?;
    let mut excluded_count = 0usize;
    let mut kept = Vec::with_capacity(findings.len());
    for mut finding in findings.drain(..) {
        if options.excluded.contains(&finding.rule)
            || options
                .severity_overrides
                .get(&finding.rule)
                .is_some_and(|level| level == "off")
        {
            excluded_count += 1;
            continue;
        }
        if let Some(level) = options.severity_overrides.get(&finding.rule)
            && level != "off"
        {
            finding.severity = level.clone();
        }
        kept.push(finding);
    }
    findings = kept;
    let baseline_summary = if let Some(baseline) = &options.baseline {
        let baseline_keys: BTreeSet<String> = baseline.iter().map(finding_key).collect();
        let current_keys: BTreeSet<String> = findings.iter().map(finding_key).collect();
        let mut new_findings = 0usize;
        let mut existing_findings = 0usize;
        for finding in &mut findings {
            let is_new = !baseline_keys.contains(&finding_key(finding));
            if is_new {
                new_findings += 1;
                finding.baseline_state = Some("new".into());
            } else {
                existing_findings += 1;
                finding.baseline_state = Some("existing".into());
            }
        }
        let resolved_findings = baseline_keys
            .iter()
            .filter(|key| !current_keys.contains(*key))
            .count();
        if options.new_only {
            findings.retain(|finding| finding.baseline_state.as_deref() == Some("new"));
        }
        Some(BaselineSummary {
            baseline_findings: baseline.len(),
            new_findings,
            existing_findings,
            resolved_findings,
            new_only: options.new_only,
        })
    } else {
        None
    };
    let mut summary = SeveritySummary {
        excluded: excluded_count,
        ..SeveritySummary::default()
    };
    for finding in &findings {
        summary.total += 1;
        match finding.severity.as_str() {
            "warning" => summary.warning += 1,
            "info" => summary.info += 1,
            _ => summary.other += 1,
        }
    }
    Ok((findings, summary, baseline_summary))
}

/// Parses a baseline file: either a previous lint report with a `findings`
/// array or a bare findings array. Bounded by the caller.
pub fn parse_baseline(bytes: &[u8]) -> Result<Vec<Finding>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).context("Baseline is not valid JSON")?;
    let array = match &value {
        serde_json::Value::Array(_) => &value,
        serde_json::Value::Object(object) => object
            .get("findings")
            .context("Baseline JSON object has no findings array")?,
        _ => bail!("Baseline must be a lint report object or a findings array"),
    };
    let values = array
        .as_array()
        .context("Baseline findings must be an array")?;
    if values.len() > 20_000 {
        bail!("Baseline exceeds the 20000-finding limit");
    }
    values
        .iter()
        .cloned()
        .map(|entry| {
            serde_json::from_value::<Finding>(entry).context("Baseline contains an invalid finding")
        })
        .collect()
}

/// Lints the embedded script of a table with explicit lint options.
pub fn audit_with(table: &Path, options: &LintOptions) -> Result<ScriptDialect> {
    options.validate()?;
    let (script, _warnings) = crate::gamedata_resilience::read_script(table)?;
    audit_script_with(table, &script, options)
}

/// Lints a supplied script text against the table's context without changing
/// the table. Replacement planning uses it to lint the proposed script.
pub fn audit_script_with(
    table: &Path,
    script: &str,
    options: &LintOptions,
) -> Result<ScriptDialect> {
    options.validate()?;
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let roots = scan_script_roots()?;
    let plugin = roots.plugin;
    let system = roots.system;
    // A short CODE length is read through a temporary repaired copy without
    // touching the source table; canonical tables use the original path.
    let readable = crate::gamedata_resilience::readable_table(table)?;
    let table_path = readable.path();
    let mut file = vpin::vpx::open(table_path).context("Cannot open VPX")?;
    let items = file.read_gameitems().context("Cannot read game items")?;
    let collections = file.read_collections().context("Cannot read collections")?;
    let (gamedata, _) =
        crate::gamedata_resilience::read_gamedata(table_path).context("Cannot read game data")?;
    let mut context = TableContext::default();
    if !gamedata.name.is_empty() {
        context.table_name = Some(gamedata.name.to_ascii_lowercase());
    }
    for collection in &collections {
        if !collection.name.is_empty() {
            context
                .all_names
                .insert(collection.name.to_ascii_lowercase());
        }
    }
    let mut names: Vec<String> = Vec::with_capacity(items.len());
    for item in &items {
        let name = item.name();
        if name.is_empty() {
            continue;
        }
        names.push(name.to_string());
        let lower = name.to_ascii_lowercase();
        context.all_names.insert(lower.clone());
        match item {
            vpin::vpx::gameitem::GameItemEnum::Timer(_) => {
                context.timer_names.insert(lower);
            }
            vpin::vpx::gameitem::GameItemEnum::Bumper(_) => {
                context.geometry.push(("Bumper", name.to_string()));
            }
            vpin::vpx::gameitem::GameItemEnum::Kicker(_) => {
                context.geometry.push(("Kicker", name.to_string()));
            }
            vpin::vpx::gameitem::GameItemEnum::HitTarget(_) => {
                context.geometry.push(("HitTarget", name.to_string()));
            }
            vpin::vpx::gameitem::GameItemEnum::Spinner(_) => {
                context.geometry.push(("Spinner", name.to_string()));
            }
            _ => {}
        }
    }
    let mut findings: Vec<Finding> = Vec::new();
    lint_script_with(
        script,
        plugin.as_ref(),
        system.as_ref(),
        Some(&context),
        &mut findings,
    )?;
    check_object_names(&names, &mut findings);
    let (findings, summary, baseline) = apply_options(findings, options)?;
    let mut rules_not_run = Vec::new();
    if plugin.is_none() {
        let reason = roots.plugin_reason.unwrap_or_else(|| {
            format!(
                "{SCRIPT_ROOTS_ENV} names no folder with a globalplugin.vbs; the plugin namespace was not checked"
            )
        });
        rules_not_run.push(NotRun {
            rule: "script.globalplugin-collision".to_string(),
            reason,
        });
    }
    if system.is_none() {
        let reason = roots.system_reason.unwrap_or_else(|| {
            format!(
                "{SCRIPT_ROOTS_ENV} names no folder with a core.vbs, spike2.vbs or VPMKeys.vbs; the system-script namespace was not checked"
            )
        });
        rules_not_run.push(NotRun {
            rule: "script.core-vbs-collision".to_string(),
            reason: reason.clone(),
        });
        rules_not_run.push(NotRun {
            rule: "script.solcallback-builtin-collision".to_string(),
            reason,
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
        summary,
        baseline,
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
    let table = match crate::cli_path::resolve_table_file(&options.table) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("VPX_SCRIPT_LINT_INVALID_INPUT: {error:#}");
            return 2;
        }
    };
    let baseline = match &options.baseline {
        Some(path) => match std::fs::read(path) {
            Ok(bytes) if bytes.len() <= 8 * 1024 * 1024 => match parse_baseline(&bytes) {
                Ok(findings) => Some(findings),
                Err(error) => {
                    eprintln!("VPX_SCRIPT_LINT_INVALID_INPUT: {error:#}");
                    return 2;
                }
            },
            Ok(_) => {
                eprintln!("VPX_SCRIPT_LINT_INVALID_INPUT: baseline exceeds the 8 MiB limit");
                return 2;
            }
            Err(error) => {
                eprintln!(
                    "VPX_SCRIPT_LINT_INVALID_INPUT: cannot read baseline {}: {error}",
                    path.display()
                );
                return 2;
            }
        },
        None => None,
    };
    let lint_options = LintOptions {
        excluded: options.excluded,
        severity_overrides: options.severity_overrides,
        baseline,
        new_only: options.new_only,
    };
    if let Err(error) = lint_options.validate() {
        eprintln!("VPX_SCRIPT_LINT_INVALID_INPUT: {error:#}");
        return 2;
    }
    let report = match audit_with(&table, &lint_options) {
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
    let has_new = report
        .baseline
        .as_ref()
        .map(|baseline| baseline.new_findings > 0)
        .unwrap_or(!report.findings.is_empty());
    if has_new { 3 } else { 0 }
}

struct Cli {
    table: std::path::PathBuf,
    json: Option<std::path::PathBuf>,
    excluded: BTreeSet<String>,
    severity_overrides: BTreeMap<String, String>,
    baseline: Option<std::path::PathBuf>,
    new_only: bool,
}

fn parse(args: Vec<std::ffi::OsString>) -> Result<Cli> {
    let mut args = args.into_iter();
    let mut table = None;
    let mut json = None;
    let mut excluded = BTreeSet::new();
    let mut severity_overrides = BTreeMap::new();
    let mut baseline = None;
    let mut new_only = false;
    let next = |args: &mut std::vec::IntoIter<std::ffi::OsString>, name: &str| -> Result<String> {
        args.next()
            .and_then(|value| value.into_string().ok())
            .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
    };
    while let Some(value) = args.next() {
        let text = value
            .into_string()
            .map_err(|_| anyhow::anyhow!("arguments must be Unicode"))?;
        match text.as_str() {
            "--json" => {
                if json
                    .replace(std::path::PathBuf::from(next(&mut args, "--json")?))
                    .is_some()
                {
                    bail!("--json may be supplied once");
                }
            }
            "--exclude" => {
                for entry in next(&mut args, "--exclude")?.split(',') {
                    let entry = entry.trim();
                    if entry.is_empty() {
                        bail!("--exclude needs a rule id");
                    }
                    excluded.insert(entry.to_string());
                }
            }
            "--severity" => {
                let value = next(&mut args, "--severity")?;
                let Some((rule_id, level)) = value.split_once('=') else {
                    bail!("--severity expects rule=warning|info|off");
                };
                let level = level.trim().to_ascii_lowercase();
                if !matches!(level.as_str(), "warning" | "info" | "off") {
                    bail!("--severity level must be warning, info or off");
                }
                severity_overrides.insert(rule_id.trim().to_string(), level);
            }
            "--baseline" => {
                if baseline
                    .replace(std::path::PathBuf::from(next(&mut args, "--baseline")?))
                    .is_some()
                {
                    bail!("--baseline may be supplied once");
                }
            }
            "--new-only" => new_only = true,
            other if other.starts_with("--") => bail!("unknown option {other}"),
            other => {
                if table.replace(std::path::PathBuf::from(other)).is_some() {
                    bail!("exactly one table path is accepted");
                }
            }
        }
    }
    let cli = Cli {
        table: table.ok_or_else(|| anyhow::anyhow!("a table path is required"))?,
        json,
        excluded,
        severity_overrides,
        baseline,
        new_only,
    };
    LintOptions {
        excluded: cli.excluded.clone(),
        severity_overrides: cli.severity_overrides.clone(),
        baseline: None,
        new_only: cli.new_only,
    }
    .validate()?;
    Ok(cli)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn findings(script: &str) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        lint_script(script, None, None, &mut findings)?;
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
    fn const_redefinition_is_scoped_and_ignores_dim() -> Result<()> {
        assert_eq!(
            rules("Const X = 1\r\nConst x = 2\r\n")?,
            ["script.const-redefinition"]
        );
        assert!(
            rules(
                "Class A\r\n  Const X = 1\r\nEnd Class\r\nClass B\r\n  Const X = 2\r\nEnd Class\r\nConst X = 3\r\n"
            )?
            .is_empty()
        );
        assert_eq!(
            rules(
                "Sub A()\r\n  Const X = 1\r\nEnd Sub\r\nSub B()\r\n  Const X = 2\r\nEnd Sub\r\n"
            )?,
            Vec::<String>::new()
        );
        Ok(())
    }

    #[test]
    fn vpm_options_after_gamename_are_reported() -> Result<()> {
        assert_eq!(
            rules(
                "Sub Init()\r\n  Controller.GameName = cGameName\r\n  UseLamps = True\r\nEnd Sub\r\n"
            )?,
            ["script.vpm-option-order"]
        );
        assert_eq!(
            rules(
                "Sub Init()\r\n  With Controller\r\n    .GameName = cGameName\r\n  End With\r\n  UseLamps = True\r\nEnd Sub\r\n"
            )?,
            ["script.vpm-option-order"]
        );
        assert!(
            rules("Const UseLamps = True\r\nSub Init()\r\n  Controller.GameName = cGameName\r\nEnd Sub\r\n")?
                .is_empty()
        );
        assert_eq!(
            rules("Sub Init()\r\n  vpmInit Me\r\n  UseSolenoids = 2\r\nEnd Sub\r\n")?,
            ["script.vpm-option-order"]
        );
        // Comparisons and unrelated bare GameName variables are not controller
        // initialization and must not reorder later option assignments.
        for script in [
            "Sub Init()\r\n  If Controller.GameName = cGameName Then\r\n  End If\r\n  UseLamps = True\r\nEnd Sub\r\n",
            "Sub Init()\r\n  If GameName = \"x\" Then\r\n  End If\r\n  UseLamps = True\r\nEnd Sub\r\n",
            "GameName = \"x\"\r\nUseLamps = True\r\n",
            "ElseIf Controller.GameName = cGameName Then\r\nUseLamps = True\r\n",
            "While Controller.GameName = cGameName\r\nUseLamps = True\r\nWend\r\n",
        ] {
            let found = rules(script)?;
            assert!(
                !found.iter().any(|rule| rule == "script.vpm-option-order"),
                "{script:?} produced {found:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn solcallback_comparisons_are_not_registrations() -> Result<()> {
        let system = system_map("core.vbs", "Sub SolLFlipper(ByVal state)\r\nEnd Sub\r\n");
        let script = "Sub Init()\r\n\
  SolCallback(1) = \"SolLFlipper\"\r\n\
  If SolCallback(2) = \"SolLFlipper\" Then\r\n\
  ElseIf SolCallback(3) = \"SolLFlipper\" Then\r\n\
  End If\r\n\
End Sub\r\n";
        let mut findings = Vec::new();
        lint_script(script, None, Some(&system), &mut findings)?;
        let collisions: Vec<&Finding> = findings
            .iter()
            .filter(|finding| finding.rule == "script.solcallback-builtin-collision")
            .collect();
        assert_eq!(collisions.len(), 1, "{findings:?}");
        assert_eq!(collisions[0].line, Some(2));
        assert_eq!(collisions[0].object.as_deref(), Some("SolLFlipper"));

        // A comparison alone is not a registration.
        let mut findings = Vec::new();
        lint_script(
            "Sub Init()\r\n  If SolCallback(1) = \"SolLFlipper\" Then\r\n  End If\r\nEnd Sub\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert!(
            !findings
                .iter()
                .any(|finding| finding.rule == "script.solcallback-builtin-collision"),
            "{findings:?}"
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
        lint_script(script, Some(&plugin), None, &mut findings)?;
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "script.globalplugin-collision");
        assert_eq!(findings[0].line, Some(1));
        Ok(())
    }

    fn system_map(script: &'static str, source: &str) -> SystemDeclarations {
        let mut map = SystemDeclarations::new();
        scan_statements(source, |_, tokens| {
            if let Some((name, kind, params)) = declaration_with_params(tokens) {
                let entry = map.entry(name.to_ascii_lowercase()).or_default();
                let declaration = SystemDeclaration {
                    script,
                    kind,
                    params,
                };
                if !entry.contains(&declaration) {
                    entry.push(declaration);
                }
            }
        })
        .expect("scan system script");
        map
    }

    #[test]
    fn core_vbs_collisions_report_signature_mismatch_and_same_signature() -> Result<()> {
        let system = system_map(
            "core.vbs",
            "Sub SolAutoPlunger(p, e)\r\nEnd Sub\r\nFunction Shared(a, b)\r\nEnd Function\r\n",
        );
        let script = "Sub SolAutoPlunger(Enabled)\r\nEnd Sub\r\nSub Own()\r\nEnd Sub\r\n";
        let mut findings = Vec::new();
        lint_script(script, None, Some(&system), &mut findings)?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "script.core-vbs-collision");
        assert_eq!(findings[0].line, Some(1));
        assert!(
            findings[0].message.contains("core.vbs"),
            "{}",
            findings[0].message
        );
        assert!(
            findings[0].message.contains("(p, e)"),
            "{}",
            findings[0].message
        );
        assert!(
            findings[0].message.contains("(Enabled)"),
            "{}",
            findings[0].message
        );
        assert!(
            findings[0].message.contains("Wrong number of arguments"),
            "{}",
            findings[0].message
        );

        // Same arity with different parameter names is a same-signature collision.
        let mut findings = Vec::new();
        lint_script(
            "Sub SolAutoPlunger(first, second)\r\nEnd Sub\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "script.core-vbs-collision");
        assert!(
            findings[0].message.contains("same signature"),
            "{}",
            findings[0].message
        );

        // Kind differences and parameter-count differences are signature mismatches.
        let mut findings = Vec::new();
        lint_script(
            "Sub Shared(a, b)\r\nEnd Sub\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].message.contains("Wrong number of arguments"));
        Ok(())
    }

    #[test]
    fn script_roots_collect_system_declarations_and_reject_missing_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("core.vbs"),
            "Sub SolAutoPlunger(p, e)\r\nEnd Sub\r\n",
        )?;
        std::fs::write(
            dir.path().join("spike2.vbs"),
            "Sub PadSpike2(x)\r\nEnd Sub\r\n",
        )?;
        std::fs::write(
            dir.path().join("VPMKeys.vbs"),
            "Sub KeyOnly(x, y)\r\nEnd Sub\r\n",
        )?;
        let roots = BTreeMap::from([("app".to_string(), dir.path().display().to_string())]);
        let scanned = scan_script_roots_from(&roots)?;
        let system = scanned.system.expect("system declarations");
        assert!(system.contains_key("solautoplunger"));
        assert!(system.contains_key("padspike2"));
        assert!(system.contains_key("keyonly"));
        assert!(scanned.plugin.is_none());

        let empty = tempfile::tempdir()?;
        let roots = BTreeMap::from([("app".to_string(), empty.path().display().to_string())]);
        let scanned = scan_script_roots_from(&roots)?;
        assert!(scanned.plugin.is_none());
        assert!(scanned.system.is_none());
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

    #[test]
    fn byref_default_and_property_accessors_compare_correctly() -> Result<()> {
        let system = system_map(
            "core.vbs",
            "Sub SolAutoPlunger(ByRef p, ByRef e)\r\nEnd Sub\r\nSub Direction(ByVal x)\r\nEnd Sub\r\nProperty Get Foo()\r\nEnd Property\r\nProperty Let Foo(v)\r\nEnd Property\r\n",
        );
        // An omitted direction defaults to ByRef: same signature, no arity error.
        let mut findings = Vec::new();
        lint_script(
            "Sub SolAutoPlunger(p, e)\r\nEnd Sub\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(
            findings[0].message.contains("same signature"),
            "{}",
            findings[0].message
        );

        // A direction-only difference is reported as such, not as wrong arity.
        let mut findings = Vec::new();
        lint_script(
            "Sub Direction(ByRef x)\r\nEnd Sub\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(
            findings[0].message.contains("passing direction differs"),
            "{}",
            findings[0].message
        );
        assert!(!findings[0].message.contains("Wrong number of arguments"));

        // Property Get and Property Let of the same name coexist; only the
        // matching accessor is compared against the table's Property Get.
        let mut findings = Vec::new();
        lint_script(
            "Property Get Foo()\r\nEnd Property\r\n",
            None,
            Some(&system),
            &mut findings,
        )?;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(
            findings[0].message.contains("same signature"),
            "{}",
            findings[0].message
        );
        Ok(())
    }

    #[test]
    fn more_than_sixteen_script_roots_are_reported_not_silently_skipped() -> Result<()> {
        let roots: BTreeMap<String, String> = (0..17)
            .map(|index| (format!("alias{index:02}"), format!("C:/roots/{index}")))
            .collect();
        let scanned = scan_script_roots_from(&roots)?;
        assert!(scanned.plugin.is_none());
        assert!(scanned.system.is_none());
        assert!(
            scanned
                .system_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("at most 16")),
            "{:?}",
            scanned.system_reason
        );
        Ok(())
    }
}
