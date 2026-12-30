//! Windows-dialect script lint for authoring and conversion work.
//!
//! The rules are facts about how the Windows VBScript host that Visual Pinball
//! runs differs from Wine's (which the Linux/macOS test engines use), and about
//! script shapes that fail silently in every host. Each rule is one row in
//! [`RULES`] with the source it was learned from; the source text itself is not
//! copied. Lexical only: nothing here evaluates the script or launches a player.
use crate::script_analysis::{
    Token, declaration, scan_statements, scan_statements_bounded, scan_statements_with_limits,
};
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
        id: "script.missing-end",
        severity: "warning",
        title: "missing `End Sub`, `End Function`, `End If`, `End Select` or `End With`",
        why: "VBScript rejects an unclosed block at compile time; Visual Pinball only reports the failure in vpinball.log after launch.",
        fix: "Add the matching `End Sub`, `End Function`, `End Property`, `End If`, `End Select`, `End With`, `End Class`, `Next`, `Loop` or `Wend` for the block opened on the reported line.",
        source: "White-wood 0.2 field report WF-03 (2026-12-30) and VBScript block syntax",
    },
    RuleSpec {
        id: "script.block-nesting",
        severity: "warning",
        title: "malformed or unexpected block terminator",
        why: "VBScript refuses mismatched or stray `Else`, `Case` and `End ...` statements at compile time; the table otherwise loads and fails only when launched.",
        fix: "Close the innermost open block with its matching terminator and keep `If`/`Select`/`With`/procedure blocks properly nested.",
        source: "White-wood 0.2 field report WF-03 (2026-12-30) and VBScript control-flow syntax",
    },
    RuleSpec {
        id: "script.malformed-statement",
        severity: "warning",
        title: "malformed VBScript statement",
        why: "Unbalanced parentheses, unterminated strings, missing `Then`, incomplete declarations or dangling assignments stop VBScript compilation before the table can run.",
        fix: "Repair the statement syntax named in the finding; this is a static lexical check and does not execute the script.",
        source: "White-wood 0.2 field report WF-03 (2026-12-30) and VBScript statement grammar",
    },
    RuleSpec {
        id: "script.option-explicit-undeclared",
        severity: "warning",
        title: "`Option Explicit` name used without a declaration",
        why: "With `Option Explicit`, VBScript rejects an undeclared variable at compile time. The check is case-insensitive, scopes class members to their class and treats table objects and VBScript built-ins as declared.",
        fix: "Declare the name with `Dim`, `Const`, `ReDim` or a procedure parameter in the same scope (or the class/global scope visible to it).",
        source: "White-wood 0.2 field report WF-03 (2026-12-30) and VBScript Option Explicit rules",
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
    /// One-based character column when the rule points at a token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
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

/// Pre-cap filter from lint options: excluded rules and severity `off` rules
/// do not consume the bounded finding budget.
#[derive(Debug, Clone)]
struct FindingFilter {
    excluded: BTreeSet<String>,
    off: BTreeSet<String>,
    finding_cap: usize,
}

impl FindingFilter {
    fn from_options(options: &LintOptions) -> Self {
        let baseline_extra = options
            .baseline
            .as_ref()
            .map_or(0, |baseline| baseline.len().min(20_000));
        Self {
            excluded: options.excluded.clone(),
            off: options
                .severity_overrides
                .iter()
                .filter_map(|(rule, level)| (level == "off").then_some(rule.clone()))
                .collect(),
            finding_cap: MAX_COMPILE_FINDINGS + baseline_extra,
        }
    }

    fn allows(&self, rule_id: &str) -> bool {
        !self.excluded.contains(rule_id) && !self.off.contains(rule_id)
    }
}

impl Default for FindingFilter {
    fn default() -> Self {
        Self {
            excluded: BTreeSet::new(),
            off: BTreeSet::new(),
            finding_cap: MAX_COMPILE_FINDINGS,
        }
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
    /// True when finding or analysis caps truncated the lint report.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub findings_truncated: bool,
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
    cap: usize,
) -> bool {
    push_at(findings, id, line, None, object, message, cap)
}

#[allow(clippy::too_many_arguments)]
fn push_at(
    findings: &mut Vec<Finding>,
    id: &str,
    line: Option<usize>,
    column: Option<usize>,
    object: Option<&str>,
    message: String,
    cap: usize,
) -> bool {
    let Some(spec) = rule(id) else {
        return true;
    };
    if findings.len() >= cap {
        return false;
    }
    findings.push(Finding {
        rule: spec.id.to_string(),
        severity: spec.severity.to_string(),
        line,
        column,
        object: object.map(str::to_string),
        message,
        fix: spec.fix.to_string(),
        source: spec.source.to_string(),
        baseline_state: None,
    });
    true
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

/// Maximum compile-preflight findings produced for one script.
const MAX_COMPILE_FINDINGS: usize = 200;
/// Maximum pending undeclared-name candidates kept for one procedure.
const MAX_PENDING_REFS: usize = 4096;

/// Bounded, non-executing VBScript syntax/compile preflight report.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CompilePreflight {
    pub schema_version: u32,
    /// True when the script contains `Option Explicit`.
    pub option_explicit: bool,
    pub findings: Vec<Finding>,
    pub summary: SeveritySummary,
    /// True when findings (or undeclared-name candidates) were capped and the
    /// report is incomplete. Omitted from JSON when false for compatibility.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub findings_truncated: bool,
}

/// Runs the bounded static compile preflight without table context.
/// Nothing is evaluated or executed; only the decoded text is tokenized.
#[allow(dead_code)]
pub fn compile_preflight(script: &str) -> Result<CompilePreflight> {
    compile_preflight_with_known(script, &BTreeSet::new())
}

/// Runs the compile preflight while treating `known_names` (for example table
/// object, collection and system-script names) as already available.
pub fn compile_preflight_with_known(
    script: &str,
    known_names: &BTreeSet<String>,
) -> Result<CompilePreflight> {
    compile_preflight_detailed(script, known_names, &FindingFilter::default())
        .map(|(preflight, _, _)| preflight)
}

/// Convenience wrapper returning only the compile-preflight findings.
#[allow(dead_code)]
pub fn compile_findings(script: &str) -> Result<Vec<Finding>> {
    Ok(compile_preflight(script)?.findings)
}

/// Convenience wrapper returning findings with contextual known names.
#[allow(dead_code)]
pub fn compile_findings_with_known(
    script: &str,
    known_names: &BTreeSet<String>,
) -> Result<Vec<Finding>> {
    Ok(compile_preflight_with_known(script, known_names)?.findings)
}

fn line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

/// One-based physical line and one-based character (not byte) column.
fn offset_position(source: &str, starts: &[usize], offset: usize) -> (usize, usize) {
    let line_index = match starts.binary_search(&offset) {
        Ok(index) => index,
        Err(index) => index.saturating_sub(1),
    };
    let line_start = starts.get(line_index).copied().unwrap_or(0);
    let mut end = offset.min(source.len());
    while end > line_start && !source.is_char_boundary(end) {
        end -= 1;
    }
    let column = source
        .get(line_start..end)
        .map(|prefix| prefix.chars().count() + 1)
        .unwrap_or_else(|| offset.saturating_sub(line_start) + 1);
    (line_index + 1, column)
}

fn token_position(
    source: &str,
    spans: &[(usize, usize)],
    starts: &[usize],
    index: usize,
) -> Option<(usize, usize)> {
    spans
        .get(index)
        .map(|(start, _)| offset_position(source, starts, *start))
}

/// An executable `ExecuteGlobal` statement can introduce arbitrary global
/// declarations, so Option Explicit checking is suppressed for the whole
/// script when one is present. `LoadVPM` and a bare `GetTextFile` call just
/// invoke known runtime helpers/read text and do not suppress the check.
fn is_external_loader_statement(tokens: &[Token<'_>]) -> bool {
    if tokens.is_empty()
        || declaration(tokens).is_some()
        || word_is(tokens.first(), "dim")
        || word_is(tokens.first(), "const")
        || word_is(tokens.first(), "redim")
        || word_is(tokens.first(), "option")
    {
        return false;
    }
    tokens.iter().enumerate().any(|(index, token)| {
        word_is(Some(token), "executeglobal")
            && !(index > 0 && matches!(tokens.get(index - 1), Some(Token::Symbol(b'.'))))
    })
}

/// First-pass declaration/option/index metadata kept bounded to names, not
/// per-procedure scopes or references, so large scripts do not retain all
/// procedure scopes until the end of the file.
struct Prepass {
    option_explicit: bool,
    external_declarations: bool,
    global_names: BTreeSet<String>,
    class_members: BTreeMap<String, BTreeSet<String>>,
    class_stack: Vec<String>,
    proc_depth: usize,
}

impl Prepass {
    fn scan(script: &str) -> Result<Self> {
        let mut prepass = Self {
            option_explicit: false,
            external_declarations: false,
            global_names: BTreeSet::new(),
            class_members: BTreeMap::new(),
            class_stack: Vec::new(),
            proc_depth: 0,
        };
        scan_statements_bounded(script, |_, tokens| prepass.visit(tokens), |_, _| {})?;
        Ok(prepass)
    }

    fn add_name(&mut self, name: &str) {
        let lower = name.to_ascii_lowercase();
        if let Some(class) = self.class_stack.last() {
            self.class_members
                .entry(class.clone())
                .or_default()
                .insert(lower);
        } else {
            self.global_names.insert(lower);
        }
    }

    fn visit(&mut self, tokens: &[Token<'_>]) {
        if tokens.is_empty() {
            return;
        }
        if word_is(tokens.first(), "option") {
            if word_is(tokens.get(1), "explicit") {
                self.option_explicit = true;
            }
            return;
        }
        if is_external_loader_statement(tokens) {
            self.external_declarations = true;
        }
        if word_is(tokens.first(), "end") {
            if ["sub", "function", "property"]
                .iter()
                .any(|kind| word_is(tokens.get(1), kind))
            {
                self.proc_depth = self.proc_depth.saturating_sub(1);
            } else if word_is(tokens.get(1), "class") {
                self.class_stack.pop();
            }
            return;
        }
        if word_is(tokens.first(), "class") {
            if let Some(name) = word(tokens.get(1)) {
                let lower = name.to_ascii_lowercase();
                if self.proc_depth == 0 {
                    if let Some(parent_class) = self.class_stack.last() {
                        self.class_members
                            .entry(parent_class.clone())
                            .or_default()
                            .insert(lower.clone());
                    } else {
                        self.global_names.insert(lower.clone());
                    }
                }
                self.class_members.entry(lower.clone()).or_default();
                self.class_stack.push(lower);
            }
            return;
        }
        if let Some((name, _)) = declaration(tokens) {
            if self.proc_depth == 0 {
                self.add_name(name);
            }
            self.proc_depth += 1;
            return;
        }
        if self.proc_depth != 0 {
            return;
        }
        if keyword_after_visibility(tokens, "const").is_some() {
            for name in const_names(tokens) {
                self.add_name(name);
            }
            return;
        }
        if let Some(index) = keyword_after_visibility(tokens, "dim") {
            for (name, _) in declaration_names_after(tokens, index + 1, false) {
                self.add_name(name);
            }
            return;
        }
        if let Some(index) = keyword_after_visibility(tokens, "redim") {
            for (name, _) in declaration_names_after(tokens, index + 1, true) {
                self.add_name(name);
            }
            return;
        }
        if ["public", "private"]
            .iter()
            .any(|keyword| word_is(tokens.first(), keyword))
        {
            for (name, _) in declaration_names_after(tokens, 1, false) {
                self.add_name(name);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclKind {
    Dim,
    Redim,
    Const,
    Parameter,
    Visibility,
}

impl DeclKind {
    fn label(self) -> &'static str {
        match self {
            Self::Dim => "Dim",
            Self::Redim => "ReDim",
            Self::Const => "Const",
            Self::Parameter => "a procedure parameter",
            Self::Visibility => "a Public/Private declaration",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DeclRecord {
    #[allow(dead_code)]
    line: usize,
    #[allow(dead_code)]
    column: usize,
    kind: DeclKind,
}

#[derive(Debug)]
struct DeclScope {
    parent: Option<usize>,
    names: BTreeSet<String>,
    decls: BTreeMap<String, DeclRecord>,
    refs: BTreeMap<String, NameRef>,
    is_procedure: bool,
    class_name: Option<String>,
}

#[derive(Debug)]
struct NameRef {
    #[allow(dead_code)]
    scope: usize,
    name: String,
    display: String,
    line: usize,
    column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Sub,
    Function,
    Property,
    If,
    Select,
    With,
    Do,
    ForLoop,
    WhileLoop,
    Class,
}

impl BlockKind {
    fn open_label(self) -> &'static str {
        match self {
            Self::Sub => "Sub",
            Self::Function => "Function",
            Self::Property => "Property",
            Self::If => "If",
            Self::Select => "Select Case",
            Self::With => "With",
            Self::Do => "Do",
            Self::ForLoop => "For",
            Self::WhileLoop => "While",
            Self::Class => "Class",
        }
    }

    fn end_label(self) -> &'static str {
        match self {
            Self::Sub => "End Sub",
            Self::Function => "End Function",
            Self::Property => "End Property",
            Self::If => "End If",
            Self::Select => "End Select",
            Self::With => "End With",
            Self::Do => "Loop",
            Self::ForLoop => "Next",
            Self::WhileLoop => "Wend",
            Self::Class => "End Class",
        }
    }

    fn is_procedure(self) -> bool {
        matches!(self, Self::Sub | Self::Function | Self::Property)
    }
}

#[derive(Debug)]
struct Block {
    kind: BlockKind,
    line: usize,
    column: usize,
    scope: Option<usize>,
    else_seen: bool,
    case_else_seen: bool,
}

impl Block {
    fn new(kind: BlockKind, line: usize, column: usize, scope: Option<usize>) -> Self {
        Self {
            kind,
            line,
            column,
            scope,
            else_seen: false,
            case_else_seen: false,
        }
    }
}

struct CompileState<'a> {
    source: &'a str,
    findings: Vec<Finding>,
    findings_truncated: bool,
    option_explicit: bool,
    known: BTreeSet<String>,
    global_names: BTreeSet<String>,
    class_members: BTreeMap<String, BTreeSet<String>>,
    scopes: Vec<DeclScope>,
    current_class: Option<usize>,
    current_proc: Option<usize>,
    blocks: Vec<Block>,
    pending_inline_if: bool,
    inline_if_line: Option<usize>,
    last_statement_line: Option<usize>,
    /// True when an executable `ExecuteGlobal` can inject unknown globals.
    external_declarations: bool,
    reported: BTreeSet<(String, String)>,
    last_position: Option<(usize, usize)>,
    filter: FindingFilter,
    excluded_count: usize,
}

impl<'a> CompileState<'a> {
    fn new(
        source: &'a str,
        known_names: &BTreeSet<String>,
        prepass: Prepass,
        filter: FindingFilter,
    ) -> Self {
        Self {
            source,
            findings: Vec::new(),
            findings_truncated: false,
            option_explicit: prepass.option_explicit,
            known: known_names
                .iter()
                .map(|name| name.to_ascii_lowercase())
                .chain(
                    [
                        "gametime",
                        "activeball",
                        "activeballs",
                        "leftflipperkey",
                        "rightflipperkey",
                        "plungerkey",
                        "startgamekey",
                        "lefttiltkey",
                        "righttiltkey",
                        "centertiltkey",
                        "mechanicaltilt",
                        "ballsize",
                        "ballmass",
                        "tablewidth",
                        "tableheight",
                        "getballs",
                        "dofcontactors",
                        "dofknocker",
                        "dof",
                        "loadvpm",
                        "gettextfile",
                        "vpminit",
                        "solcallback",
                        "solmodcallback",
                        "solmask",
                        "vpmtimer",
                        "uselamps",
                        "usesolenoids",
                        "usevpmmodsol",
                    ]
                    .into_iter()
                    .map(str::to_string),
                )
                .collect(),
            global_names: prepass.global_names,
            class_members: prepass.class_members,
            scopes: vec![DeclScope {
                parent: None,
                names: BTreeSet::new(),
                decls: BTreeMap::new(),
                refs: BTreeMap::new(),
                is_procedure: false,
                class_name: None,
            }],
            current_class: None,
            current_proc: None,
            blocks: Vec::new(),
            pending_inline_if: false,
            inline_if_line: None,
            last_statement_line: None,
            external_declarations: prepass.external_declarations,
            reported: BTreeSet::new(),
            last_position: None,
            filter,
            excluded_count: 0,
        }
    }

    fn pos(
        &self,
        spans: &[(usize, usize)],
        starts: &[usize],
        index: usize,
    ) -> Option<(usize, usize)> {
        token_position(self.source, spans, starts, index)
    }

    fn push(
        &mut self,
        id: &str,
        line: usize,
        column: Option<usize>,
        object: Option<&str>,
        message: String,
    ) {
        if !self.filter.allows(id) {
            self.excluded_count += 1;
            return;
        }
        if self.findings.len() >= self.filter.finding_cap {
            self.findings_truncated = true;
            return;
        }
        push_at(
            &mut self.findings,
            id,
            Some(line),
            column,
            object,
            message,
            self.filter.finding_cap,
        );
    }

    fn current_scope(&self) -> usize {
        self.current_proc.or(self.current_class).unwrap_or(0)
    }

    fn scope_label(&self, scope: usize) -> String {
        if scope == 0 {
            return "0".to_string();
        }
        if let Some(name) = self
            .scopes
            .get(scope)
            .and_then(|decl| decl.class_name.as_ref())
        {
            return format!("class:{name}");
        }
        format!("scope:{scope}")
    }

    fn sync_scopes(&mut self) {
        self.current_proc = self
            .blocks
            .iter()
            .rev()
            .find_map(|block| block.kind.is_procedure().then_some(block.scope).flatten());
        self.current_class = self.blocks.iter().rev().find_map(|block| {
            (block.kind == BlockKind::Class)
                .then_some(block.scope)
                .flatten()
        });
    }

    fn resolve_scope_refs(&mut self, scope: usize) {
        if !self.scopes.get(scope).is_some_and(|decl| decl.is_procedure) {
            return;
        }
        let mut refs: Vec<NameRef> = std::mem::take(&mut self.scopes[scope].refs)
            .into_values()
            .collect();
        if refs.is_empty() {
            return;
        }
        refs.sort_by_key(|reference| (reference.line, reference.column));
        for reference in refs {
            if self.is_resolved(scope, &reference.name) {
                continue;
            }
            self.push(
                "script.option-explicit-undeclared",
                reference.line,
                Some(reference.column),
                None,
                format!(
                    "'{}' is used on line {} but is not declared while Option Explicit is in effect; declare it with Dim, Const, ReDim or a procedure parameter",
                    bounded_label(&reference.display),
                    reference.line
                ),
            );
        }
    }

    fn leave_scope(&mut self, scope: Option<usize>) {
        let Some(scope) = scope else {
            return;
        };
        if self.scopes.get(scope).is_some_and(|decl| decl.is_procedure) {
            self.resolve_scope_refs(scope);
        }
        if scope < self.scopes.len() {
            self.scopes.truncate(scope);
        }
    }

    fn close_block(&mut self, kind: BlockKind, line: usize, column: usize) {
        if self.blocks.last().is_some_and(|block| block.kind == kind) {
            if let Some(block) = self.blocks.pop() {
                self.leave_scope(block.scope);
            }
            self.sync_scopes();
            return;
        }
        if let Some(index) = self.blocks.iter().rposition(|block| block.kind == kind) {
            let unclosed: Vec<Block> = self.blocks.drain(index + 1..).collect();
            for block in &unclosed {
                self.push(
                    "script.missing-end",
                    block.line,
                    Some(block.column),
                    None,
                    format!(
                        "{} block opened on line {} is missing {} before {} on line {}",
                        block.kind.open_label(),
                        block.line,
                        block.kind.end_label(),
                        kind.end_label(),
                        line
                    ),
                );
            }
            for block in unclosed.into_iter().rev() {
                self.leave_scope(block.scope);
            }
            if let Some(block) = self.blocks.pop() {
                self.leave_scope(block.scope);
            }
            self.sync_scopes();
            return;
        }
        let inner = self
            .blocks
            .last()
            .map(|block| {
                format!(
                    "{} opened on line {} is still open",
                    block.kind.open_label(),
                    block.line
                )
            })
            .unwrap_or_else(|| "no block is open".to_string());
        self.push(
            "script.block-nesting",
            line,
            Some(column),
            None,
            format!(
                "unexpected {} on line {}; {}",
                kind.end_label(),
                line,
                inner
            ),
        );
    }

    fn declare(&mut self, scope: usize, name: &str) {
        self.scopes[scope].names.insert(name.to_ascii_lowercase());
    }

    fn record_declaration(
        &mut self,
        scope: usize,
        name: &str,
        kind: DeclKind,
        line: usize,
        column: usize,
        report_duplicate: bool,
    ) {
        let lower = name.to_ascii_lowercase();
        self.scopes[scope].names.insert(lower.clone());
        if let Some(existing) = self.scopes[scope].decls.get(&lower).copied() {
            let suppressed = matches!(
                (kind, existing.kind),
                (DeclKind::Const, DeclKind::Const)
                    | (DeclKind::Redim, DeclKind::Dim | DeclKind::Redim)
            );
            if report_duplicate && !suppressed {
                let message = if kind == DeclKind::Dim && existing.kind == DeclKind::Dim {
                    format!(
                        "'{name}' is Dimmed more than once in this scope; the last definition wins silently"
                    )
                } else {
                    format!(
                        "'{name}' is already declared as {} in this scope; the later declaration is a duplicate",
                        existing.kind.label()
                    )
                };
                self.push(
                    "script.duplicate-declaration",
                    line,
                    Some(column),
                    None,
                    message,
                );
            }
            return;
        }
        self.scopes[scope]
            .decls
            .insert(lower, DeclRecord { line, column, kind });
    }

    fn add_ref(
        &mut self,
        scope: usize,
        display: &str,
        spans: &[(usize, usize)],
        starts: &[usize],
        index: usize,
    ) {
        if !self.option_explicit || self.external_declarations {
            return;
        }
        let lower = display.to_ascii_lowercase();
        if self.known.contains(&lower) || is_vb_reserved_word(&lower) {
            return;
        }
        if self.is_resolved(scope, &lower) {
            return;
        }
        let Some((line, column)) = self.pos(spans, starts, index) else {
            return;
        };
        if self.scopes.get(scope).is_some_and(|decl| decl.is_procedure) {
            let decl = &mut self.scopes[scope];
            if decl.refs.len() >= MAX_PENDING_REFS && !decl.refs.contains_key(&lower) {
                self.findings_truncated = true;
                return;
            }
            decl.refs.entry(lower.clone()).or_insert_with(|| NameRef {
                scope,
                name: lower,
                display: display.to_string(),
                line,
                column,
            });
            return;
        }
        let label = self.scope_label(scope);
        if self.reported.insert((label, lower)) {
            self.push(
                "script.option-explicit-undeclared",
                line,
                Some(column),
                None,
                format!(
                    "'{}' is used on line {} but is not declared while Option Explicit is in effect; declare it with Dim, Const, ReDim or a procedure parameter",
                    bounded_label(display),
                    line
                ),
            );
        }
    }

    fn visit<'t>(
        &mut self,
        statement_line: usize,
        raw: &[(Token<'t>, usize, usize)],
        starts: &[usize],
    ) {
        if raw.is_empty() {
            return;
        }
        let tokens: Vec<Token<'t>> = raw.iter().map(|(token, _, _)| token.clone()).collect();
        let spans: Vec<(usize, usize)> = raw.iter().map(|(_, start, end)| (*start, *end)).collect();
        let first_pos = self.pos(&spans, starts, 0).unwrap_or((statement_line, 1));
        self.last_position = Some(
            self.pos(&spans, starts, spans.len().saturating_sub(1))
                .unwrap_or(first_pos),
        );

        if word_is(tokens.first(), "option") {
            if word_is(tokens.get(1), "explicit") {
                self.option_explicit = true;
            }
            return;
        }

        self.check_malformed_tokens(&tokens, &spans, starts);

        if self.last_statement_line != Some(statement_line) {
            self.inline_if_line = None;
            self.pending_inline_if = false;
        }
        self.last_statement_line = Some(statement_line);
        let was_pending_inline_if =
            self.pending_inline_if || self.inline_if_line == Some(statement_line);
        self.pending_inline_if = false;

        if word_is(tokens.first(), "end") {
            let second = word(tokens.get(1)).map(str::to_ascii_lowercase);
            match second.as_deref() {
                Some("sub") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::Sub, line, column);
                    return;
                }
                Some("function") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::Function, line, column);
                    return;
                }
                Some("property") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::Property, line, column);
                    return;
                }
                Some("if") => {
                    if self.inline_if_line == Some(statement_line) || self.pending_inline_if {
                        self.inline_if_line = None;
                        self.pending_inline_if = false;
                        return;
                    }
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::If, line, column);
                    return;
                }
                Some("select") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::Select, line, column);
                    return;
                }
                Some("with") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::With, line, column);
                    return;
                }
                Some("class") => {
                    let (line, column) = first_pos;
                    self.close_block(BlockKind::Class, line, column);
                    self.sync_scopes();
                    return;
                }
                None => return,
                Some(other) => {
                    let (line, column) = self.pos(&spans, starts, 1).unwrap_or(first_pos);
                    self.push(
                        "script.malformed-statement",
                        line,
                        Some(column),
                        None,
                        format!("unsupported `End {other}` statement"),
                    );
                    return;
                }
            }
        }

        if word_is(tokens.first(), "class") {
            let (line, column) = first_pos;
            let mut class_name = None;
            if let Some(name) = word(tokens.get(1)) {
                if self.current_proc.is_some() {
                    self.push(
                        "script.block-nesting",
                        line,
                        Some(column),
                        None,
                        format!("Class '{name}' is declared inside a procedure"),
                    );
                }
                let owner = self.current_scope();
                self.declare(owner, name);
                class_name = Some(name.to_ascii_lowercase());
            } else {
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    "Class declaration is missing a class name".to_string(),
                );
            }
            let class_scope = self.scopes.len();
            self.scopes.push(DeclScope {
                parent: None,
                names: BTreeSet::new(),
                decls: BTreeMap::new(),
                refs: BTreeMap::new(),
                is_procedure: false,
                class_name,
            });
            self.current_class = Some(class_scope);
            self.blocks.push(Block::new(
                BlockKind::Class,
                line,
                column,
                Some(class_scope),
            ));
            return;
        }

        if let Some((name, kind)) = declaration(&tokens) {
            self.handle_procedure(name, kind, &tokens, &spans, starts, statement_line);
            return;
        }
        if let Some(keyword_index) = procedure_keyword_index(&tokens) {
            let (line, column) = self.pos(&spans, starts, keyword_index).unwrap_or(first_pos);
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                "malformed procedure declaration; expected Sub/Function/Property with a name"
                    .to_string(),
            );
            return;
        }

        if let Some(keyword_index) = keyword_after_visibility(&tokens, "const") {
            let names = const_names_indexed(&tokens);
            if names.is_empty() {
                let (line, column) = self.pos(&spans, starts, keyword_index).unwrap_or(first_pos);
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    "Const requires at least one name".to_string(),
                );
            } else {
                let scope = self.current_scope();
                for (name, index) in names {
                    let (line, column) = self.pos(&spans, starts, index).unwrap_or(first_pos);
                    self.record_declaration(scope, name, DeclKind::Const, line, column, true);
                }
            }
            return;
        }
        if let Some(keyword_index) = keyword_after_visibility(&tokens, "dim") {
            self.handle_dim(&tokens, keyword_index, &spans, starts, first_pos);
            return;
        }
        if let Some(keyword_index) = keyword_after_visibility(&tokens, "redim") {
            self.handle_redim(&tokens, keyword_index, &spans, starts, first_pos);
            return;
        }
        if self.current_proc.is_none()
            && ["public", "private"]
                .iter()
                .any(|keyword| word_is(tokens.first(), keyword))
        {
            let names = declaration_names_after(&tokens, 1, false);
            if names.is_empty() {
                let (line, column) = first_pos;
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    "Public/Private declaration requires a name".to_string(),
                );
            } else {
                let scope = self.current_scope();
                for (name, index) in names {
                    let (line, column) = self.pos(&spans, starts, index).unwrap_or(first_pos);
                    self.record_declaration(scope, name, DeclKind::Visibility, line, column, true);
                }
            }
            return;
        }

        let first_word = word(tokens.first()).map(str::to_ascii_lowercase);
        match first_word.as_deref() {
            Some("if") => self.handle_if(&tokens, &spans, starts, first_pos),
            Some("elseif") => self.handle_elseif(&tokens, &spans, starts, first_pos),
            Some("else") => self.handle_else(was_pending_inline_if, first_pos),
            Some("select") => self.handle_select(&tokens, &spans, starts, first_pos),
            Some("case") => self.handle_case(&tokens, first_pos),
            Some("with") => self.handle_with(&tokens, first_pos),
            Some("for") => self.handle_for(&tokens, first_pos),
            Some("while") => self.handle_while(&tokens, first_pos),
            Some("do") => {
                let (line, column) = first_pos;
                self.blocks
                    .push(Block::new(BlockKind::Do, line, column, None));
            }
            Some("loop") => self.close_block(BlockKind::Do, first_pos.0, first_pos.1),
            Some("next") => self.close_block(BlockKind::ForLoop, first_pos.0, first_pos.1),
            Some("wend") => self.close_block(BlockKind::WhileLoop, first_pos.0, first_pos.1),
            _ => {}
        }

        let scope = self.current_scope();
        self.collect_refs(&tokens, &spans, starts, scope);
    }

    fn handle_procedure<'t>(
        &mut self,
        name: &'t str,
        kind: &'static str,
        tokens: &[Token<'t>],
        spans: &[(usize, usize)],
        starts: &[usize],
        statement_line: usize,
    ) {
        let first_pos = self.pos(spans, starts, 0).unwrap_or((statement_line, 1));
        let name_index = procedure_name_index(tokens).unwrap_or(0);
        let (line, column) = self.pos(spans, starts, name_index).unwrap_or(first_pos);
        if self.current_proc.is_some() {
            self.push(
                "script.block-nesting",
                line,
                Some(column),
                None,
                format!("procedure '{name}' is declared inside another procedure"),
            );
        }
        if let Some(next) = tokens.get(name_index + 1)
            && !matches!(next, Token::Symbol(b'('))
        {
            let (next_line, next_column) =
                self.pos(spans, starts, name_index + 1).unwrap_or(first_pos);
            self.push(
                "script.malformed-statement",
                next_line,
                Some(next_column),
                None,
                format!(
                    "unexpected token after procedure name '{name}'; expected '(' or end of line"
                ),
            );
        }

        let block_kind = match kind {
            "function" => BlockKind::Function,
            "property_get" | "property_let" | "property_set" => BlockKind::Property,
            _ => BlockKind::Sub,
        };
        let owner = self
            .current_class
            .filter(|_| self.current_proc.is_none())
            .unwrap_or(0);
        self.declare(owner, name);

        let proc_scope = self.scopes.len();
        self.scopes.push(DeclScope {
            parent: self.current_class,
            names: BTreeSet::new(),
            decls: BTreeMap::new(),
            refs: BTreeMap::new(),
            is_procedure: true,
            class_name: None,
        });
        self.current_proc = Some(proc_scope);
        for (parameter, index) in parameter_names(tokens, name_index) {
            let (line, column) = self.pos(spans, starts, index).unwrap_or(first_pos);
            self.record_declaration(
                proc_scope,
                &parameter,
                DeclKind::Parameter,
                line,
                column,
                true,
            );
        }
        if kind == "function" || kind == "property_get" {
            self.declare(proc_scope, name);
        }
        let (line, column) = first_pos;
        self.blocks
            .push(Block::new(block_kind, line, column, Some(proc_scope)));
    }

    fn handle_dim(
        &mut self,
        tokens: &[Token<'_>],
        keyword_index: usize,
        spans: &[(usize, usize)],
        starts: &[usize],
        first_pos: (usize, usize),
    ) {
        let names = declaration_names_after(tokens, keyword_index + 1, false);
        if names.is_empty() {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "Dim requires at least one variable name".to_string(),
            );
            return;
        }
        let scope = self.current_scope();
        for (name, index) in names {
            let (line, column) = self.pos(spans, starts, index).unwrap_or(first_pos);
            self.record_declaration(scope, name, DeclKind::Dim, line, column, true);
        }
    }

    fn handle_redim(
        &mut self,
        tokens: &[Token<'_>],
        keyword_index: usize,
        spans: &[(usize, usize)],
        starts: &[usize],
        first_pos: (usize, usize),
    ) {
        let names = declaration_names_after(tokens, keyword_index + 1, true);
        if names.is_empty() {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "ReDim requires at least one array name".to_string(),
            );
            return;
        }
        let scope = self.current_scope();
        let mut seen_in_statement = BTreeSet::new();
        for (name, index) in names {
            let (line, column) = self.pos(spans, starts, index).unwrap_or(first_pos);
            if !seen_in_statement.insert(name.to_ascii_lowercase()) {
                self.push(
                    "script.duplicate-declaration",
                    line,
                    Some(column),
                    None,
                    format!("'{name}' is ReDimmed more than once in the same statement"),
                );
                continue;
            }
            self.record_declaration(scope, name, DeclKind::Redim, line, column, true);
        }
    }

    fn handle_if(
        &mut self,
        tokens: &[Token<'_>],
        spans: &[(usize, usize)],
        starts: &[usize],
        first_pos: (usize, usize),
    ) {
        let Some(then_index) = tokens.iter().position(|token| word_is(Some(token), "then")) else {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`If` statement is missing `Then'".to_string(),
            );
            return;
        };
        if then_index == 1 {
            let (line, column) = self.pos(spans, starts, then_index).unwrap_or(first_pos);
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                "`If` statement has no condition before `Then'".to_string(),
            );
        }
        if then_index + 1 == tokens.len() {
            self.blocks
                .push(Block::new(BlockKind::If, first_pos.0, first_pos.1, None));
        } else {
            let has_else = tokens[then_index + 1..]
                .iter()
                .any(|token| word_is(Some(token), "else"));
            self.inline_if_line = Some(first_pos.0);
            if !has_else {
                self.pending_inline_if = true;
            }
        }
    }

    fn handle_elseif(
        &mut self,
        tokens: &[Token<'_>],
        spans: &[(usize, usize)],
        starts: &[usize],
        first_pos: (usize, usize),
    ) {
        if let Some(block) = self.blocks.last()
            && block.kind == BlockKind::If
        {
            if block.else_seen {
                self.push(
                    "script.block-nesting",
                    first_pos.0,
                    Some(first_pos.1),
                    None,
                    "unexpected `ElseIf` after `Else` in the same `If` block".to_string(),
                );
            }
        } else {
            self.push(
                "script.block-nesting",
                first_pos.0,
                Some(first_pos.1),
                None,
                "unexpected `ElseIf` without a matching block `If`".to_string(),
            );
        }
        let Some(then_index) = tokens.iter().position(|token| word_is(Some(token), "then")) else {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`ElseIf` is missing `Then'".to_string(),
            );
            return;
        };
        if then_index == 1 {
            let (line, column) = self.pos(spans, starts, then_index).unwrap_or(first_pos);
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                "`ElseIf` has no condition before `Then'".to_string(),
            );
        }
    }

    fn handle_else(&mut self, was_pending_inline_if: bool, first_pos: (usize, usize)) {
        if was_pending_inline_if || self.inline_if_line == Some(first_pos.0) {
            // Keep inline_if_line set so `If ... Then x : Else y : End If`
            // still recognizes the matching End If on the same physical line.
            return;
        }
        if let Some(block) = self.blocks.last_mut()
            && block.kind == BlockKind::If
        {
            if block.else_seen {
                self.push(
                    "script.block-nesting",
                    first_pos.0,
                    Some(first_pos.1),
                    None,
                    "duplicate `Else` in the same `If` block".to_string(),
                );
            } else {
                block.else_seen = true;
            }
            return;
        }
        self.push(
            "script.block-nesting",
            first_pos.0,
            Some(first_pos.1),
            None,
            "unexpected `Else` without a matching block `If`".to_string(),
        );
    }

    fn handle_select(
        &mut self,
        tokens: &[Token<'_>],
        spans: &[(usize, usize)],
        starts: &[usize],
        first_pos: (usize, usize),
    ) {
        if !word_is(tokens.get(1), "case") {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`Select` must be followed by `Case`".to_string(),
            );
        } else if tokens.len() < 3 {
            let (line, column) = self.pos(spans, starts, 1).unwrap_or(first_pos);
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                "`Select Case` requires an expression".to_string(),
            );
        }
        self.blocks.push(Block::new(
            BlockKind::Select,
            first_pos.0,
            first_pos.1,
            None,
        ));
    }

    fn handle_case(&mut self, tokens: &[Token<'_>], first_pos: (usize, usize)) {
        if let Some(block) = self.blocks.last_mut()
            && block.kind == BlockKind::Select
        {
            if block.case_else_seen {
                self.push(
                    "script.block-nesting",
                    first_pos.0,
                    Some(first_pos.1),
                    None,
                    "unexpected `Case` after `Case Else` in the same `Select Case` block"
                        .to_string(),
                );
            } else if word_is(tokens.get(1), "else") {
                block.case_else_seen = true;
            }
        } else {
            self.push(
                "script.block-nesting",
                first_pos.0,
                Some(first_pos.1),
                None,
                "unexpected `Case` outside a `Select Case` block".to_string(),
            );
        }
        if tokens.len() == 1 {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`Case` requires a value or `Else`".to_string(),
            );
        }
    }

    fn handle_with(&mut self, tokens: &[Token<'_>], first_pos: (usize, usize)) {
        if tokens.len() < 2 {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`With` requires an object expression".to_string(),
            );
        }
        self.blocks
            .push(Block::new(BlockKind::With, first_pos.0, first_pos.1, None));
    }

    fn handle_for(&mut self, tokens: &[Token<'_>], first_pos: (usize, usize)) {
        let each = word_is(tokens.get(1), "each");
        let malformed = if each {
            let in_index = tokens
                .iter()
                .enumerate()
                .skip(2)
                .find(|(_, token)| word_is(Some(token), "in"))
                .map(|(index, _)| index);
            in_index.is_none_or(|index| index <= 2 || index + 1 >= tokens.len())
        } else {
            let equals = tokens
                .iter()
                .position(|token| matches!(token, Token::Symbol(b'=')));
            let to_index = tokens
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, token)| word_is(Some(token), "to"))
                .map(|(index, _)| index);
            match (equals, to_index) {
                (Some(equals), Some(to)) => {
                    !(equals > 1 && to > equals + 1 && to + 1 < tokens.len())
                }
                _ => true,
            }
        };
        if malformed {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                if each {
                    "malformed `For Each` loop; expected `For Each name In collection'".to_string()
                } else {
                    "malformed `For` loop; expected `For name = start To end'".to_string()
                },
            );
        }
        self.blocks.push(Block::new(
            BlockKind::ForLoop,
            first_pos.0,
            first_pos.1,
            None,
        ));
    }

    fn handle_while(&mut self, tokens: &[Token<'_>], first_pos: (usize, usize)) {
        if tokens.len() < 2 {
            self.push(
                "script.malformed-statement",
                first_pos.0,
                Some(first_pos.1),
                None,
                "`While` requires a condition".to_string(),
            );
        }
        self.blocks.push(Block::new(
            BlockKind::WhileLoop,
            first_pos.0,
            first_pos.1,
            None,
        ));
    }

    fn check_malformed_tokens(
        &mut self,
        tokens: &[Token<'_>],
        spans: &[(usize, usize)],
        starts: &[usize],
    ) {
        for (index, token) in tokens.iter().enumerate() {
            if matches!(token, Token::Unterminated) {
                let (line, column) = self.pos(spans, starts, index).unwrap_or((1, 1));
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    "unterminated string literal".to_string(),
                );
            }
        }

        for (index, token) in tokens.iter().enumerate() {
            if matches!(token, Token::Symbol(b':')) {
                let valid = index > 0 && is_named_arg_label(tokens, index - 1);
                if !valid {
                    let at = index.saturating_sub(1);
                    let (line, column) = self.pos(spans, starts, at).unwrap_or((1, 1));
                    self.push(
                        "script.malformed-statement",
                        line,
                        Some(column),
                        None,
                        "unexpected ':=' outside a named argument".to_string(),
                    );
                }
            }
        }

        for (index, token) in tokens.iter().enumerate().skip(1) {
            if let Token::Symbol(symbol) = token
                && !is_valid_vb_symbol(*symbol)
            {
                let (line, column) = self.pos(spans, starts, index).unwrap_or((1, 1));
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    format!("unexpected symbol '{}' in statement", char::from(*symbol)),
                );
            }
        }

        let mut open_parens: Vec<usize> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                Token::Symbol(b'(') => open_parens.push(index),
                Token::Symbol(b')') => {
                    if open_parens.pop().is_none() {
                        let (line, column) = self.pos(spans, starts, index).unwrap_or((1, 1));
                        self.push(
                            "script.malformed-statement",
                            line,
                            Some(column),
                            None,
                            "unexpected ')' with no matching '('".to_string(),
                        );
                    }
                }
                _ => {}
            }
        }
        if let Some(index) = open_parens.pop() {
            let (line, column) = self.pos(spans, starts, index).unwrap_or((1, 1));
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                "unclosed '(' is missing a matching ')'".to_string(),
            );
        }

        if let Some(Token::Symbol(symbol)) = tokens.first()
            && *symbol != b'.'
        {
            let (line, column) = self.pos(spans, starts, 0).unwrap_or((1, 1));
            self.push(
                "script.malformed-statement",
                line,
                Some(column),
                None,
                format!(
                    "statement begins with unexpected symbol '{}'",
                    char::from(*symbol)
                ),
            );
        }

        let mut index = 0usize;
        while index < tokens.len() {
            if matches!(tokens[index], Token::Symbol(b'=')) {
                if matches!(tokens.get(index + 1), Some(Token::Symbol(b'='))) {
                    let (line, column) = self.pos(spans, starts, index + 1).unwrap_or((1, 1));
                    self.push(
                        "script.malformed-statement",
                        line,
                        Some(column),
                        None,
                        "unexpected '=' after '='".to_string(),
                    );
                    index += 2;
                    continue;
                }
                if index + 1 == tokens.len() {
                    let (line, column) = self.pos(spans, starts, index).unwrap_or((1, 1));
                    self.push(
                        "script.malformed-statement",
                        line,
                        Some(column),
                        None,
                        "assignment '=' is missing a value".to_string(),
                    );
                }
            }
            index += 1;
        }

        if let Some(last_index) = tokens.len().checked_sub(1) {
            let trailing = match &tokens[last_index] {
                Token::Symbol(symbol) => matches!(
                    symbol,
                    b'+' | b'-' | b'*' | b'/' | b'\\' | b'^' | b'&' | b'<' | b'>' | b','
                ),
                Token::Word(word) => ["and", "or", "xor", "mod", "not"]
                    .iter()
                    .any(|keyword| word.eq_ignore_ascii_case(keyword)),
                _ => false,
            };
            if trailing {
                let (line, column) = self.pos(spans, starts, last_index).unwrap_or((1, 1));
                self.push(
                    "script.malformed-statement",
                    line,
                    Some(column),
                    None,
                    "statement ends with an operator or comma".to_string(),
                );
            }
        }
    }

    fn collect_refs(
        &mut self,
        tokens: &[Token<'_>],
        spans: &[(usize, usize)],
        starts: &[usize],
        scope: usize,
    ) {
        let context_skips = file_io_context_skips(tokens);
        for (index, token) in tokens.iter().enumerate() {
            let Token::Word(raw) = token else {
                continue;
            };
            // Named-argument labels (`Prompt:="x"`) are not variable uses.
            if is_named_arg_label(tokens, index) {
                continue;
            }
            let lower = raw.to_ascii_lowercase();
            if is_vb_reserved_word(&lower) {
                continue;
            }
            if context_skips.contains(&index) {
                continue;
            }
            // Member names after `.` are properties/methods of the receiver;
            // the receiver base itself is still checked.
            if index > 0 && matches!(tokens.get(index - 1), Some(Token::Symbol(b'.'))) {
                continue;
            }
            // Labels after GoTo/GoSub are not variables.
            if index > 0
                && (word_is(tokens.get(index - 1), "goto")
                    || word_is(tokens.get(index - 1), "gosub"))
            {
                continue;
            }
            // A bare statement-level call (`PulseSw 3`, `PlaySound "x"`) is
            // treated as a runtime procedure call, not an undeclared variable
            // reference. Calls with parentheses, dotted receiver bases and
            // assignment targets are still checked.
            if index == 0 && !matches!(tokens.get(1), Some(Token::Symbol(b'.' | b'(' | b'='))) {
                continue;
            }
            self.add_ref(scope, raw, spans, starts, index);
        }
    }

    fn finish(&mut self) {
        let blocks = std::mem::take(&mut self.blocks);
        for block in blocks {
            self.push(
                "script.missing-end",
                block.line,
                Some(block.column),
                None,
                format!(
                    "{} block opened on line {} is missing {}",
                    block.kind.open_label(),
                    block.line,
                    block.kind.end_label()
                ),
            );
        }
        if !self.option_explicit || self.external_declarations {
            return;
        }
        let mut proc_scopes: Vec<usize> = self
            .scopes
            .iter()
            .enumerate()
            .filter_map(|(index, decl)| (index > 0 && decl.is_procedure).then_some(index))
            .collect();
        proc_scopes.sort_unstable_by(|a, b| b.cmp(a));
        for scope in proc_scopes {
            self.resolve_scope_refs(scope);
        }
    }

    fn is_resolved(&self, scope: usize, name: &str) -> bool {
        if self.global_names.contains(name) || self.scopes[0].names.contains(name) {
            return true;
        }
        let Some(decl) = self.scopes.get(scope) else {
            return false;
        };
        if decl.names.contains(name) {
            return true;
        }
        if let Some(class) = &decl.class_name
            && self
                .class_members
                .get(class)
                .is_some_and(|members| members.contains(name))
        {
            return true;
        }
        if let Some(parent) = decl.parent
            && let Some(parent_scope) = self.scopes.get(parent)
        {
            if parent_scope.names.contains(name) {
                return true;
            }
            if let Some(class) = &parent_scope.class_name
                && self
                    .class_members
                    .get(class)
                    .is_some_and(|members| members.contains(name))
            {
                return true;
            }
        }
        false
    }
}

fn compile_preflight_detailed(
    script: &str,
    known_names: &BTreeSet<String>,
    filter: &FindingFilter,
) -> Result<(CompilePreflight, bool, usize)> {
    let script = script.strip_prefix('\u{feff}').unwrap_or(script);
    let prepass = Prepass::scan(script)?;
    let starts = line_starts(script);
    let mut state = CompileState::new(script, known_names, prepass, filter.clone());
    let mut oversized: Vec<(usize, usize)> = Vec::new();
    let mut oversized_overflow = false;
    let complete = scan_statements_with_limits(
        script,
        |line, raw| {
            state.visit(line, raw, &starts);
        },
        |line, offset| {
            if oversized.len() < MAX_COMPILE_FINDINGS {
                oversized.push((line, offset));
            } else {
                oversized_overflow = true;
            }
        },
    )?;
    if !complete {
        let (line, column) = state.last_position.unwrap_or((1, 1));
        state.push(
            "script.malformed-statement",
            line,
            Some(column),
            None,
            "line continuation '_' at the end of the script is not followed by a statement"
                .to_string(),
        );
    }
    let token_limit_skipped = !oversized.is_empty() || oversized_overflow;
    for (_, offset) in oversized {
        let (line, column) = offset_position(script, &starts, offset);
        state.push(
            "script.malformed-statement",
            line,
            Some(column),
            None,
            "statement exceeds the 4096-token analysis limit and was skipped; split it into smaller statements"
                .to_string(),
        );
    }
    if oversized_overflow {
        state.findings_truncated = true;
    }
    state.finish();
    let option_explicit = state.option_explicit;
    let findings = state.findings;
    let findings_truncated = state.findings_truncated || token_limit_skipped;
    let excluded_count = state.excluded_count;
    let mut summary = SeveritySummary::default();
    for finding in &findings {
        summary.total += 1;
        match finding.severity.as_str() {
            "warning" => summary.warning += 1,
            "info" => summary.info += 1,
            _ => summary.other += 1,
        }
    }
    Ok((
        CompilePreflight {
            schema_version: 1,
            option_explicit,
            findings,
            summary,
            findings_truncated,
        },
        token_limit_skipped,
        excluded_count,
    ))
}

/// Characters VBScript accepts as statement symbols. Semicolon and other
/// foreign BASIC punctuation are rejected by the parser rules.
fn is_valid_vb_symbol(symbol: u8) -> bool {
    matches!(
        symbol,
        b'+' | b'-'
            | b'*'
            | b'/'
            | b'\\'
            | b'^'
            | b'&'
            | b'='
            | b'<'
            | b'>'
            | b'('
            | b')'
            | b','
            | b'.'
            | b':'
            | b'#'
            | b'!'
    )
}

/// Starts of statements within one physical logical line: index 0 plus
/// positions after inline `Then`/`Else` branch markers.
fn statement_segment_starts(tokens: &[Token<'_>]) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (index, token) in tokens.iter().enumerate() {
        if (word_is(Some(token), "then") || word_is(Some(token), "else"))
            && index + 1 < tokens.len()
        {
            starts.push(index + 1);
        }
    }
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Token indices that are contextual file-I/O keywords in actual clause
/// positions, so clause words do not hide ordinary variable references such as
/// `Line Input #1, line` or `Open read For Input As #1`.
fn file_io_context_skips(tokens: &[Token<'_>]) -> BTreeSet<usize> {
    let mut skip = BTreeSet::new();
    let starts = statement_segment_starts(tokens);
    for (position, start) in starts.iter().copied().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(tokens.len());
        let Some(head) = word(tokens.get(start)) else {
            continue;
        };
        let lower = head.to_ascii_lowercase();
        if matches!(
            tokens.get(start + 1),
            Some(Token::Symbol(b'(' | b'=' | b'.'))
        ) {
            // `open(1)=2` / `line=1` are variable/array references, not file I/O.
            continue;
        }
        match lower.as_str() {
            "line" => {
                if word_is(tokens.get(start + 1), "input") {
                    skip.insert(start);
                    skip.insert(start + 1);
                }
            }
            "open" => {
                skip.insert(start);
                let mut seen_for = false;
                let mut index = start + 1;
                while index < end {
                    if word_is(tokens.get(index), "for") {
                        skip.insert(index);
                        seen_for = true;
                        index += 1;
                        if index < end
                            && ["input", "output", "append", "random", "binary"]
                                .iter()
                                .any(|mode| word_is(tokens.get(index), mode))
                        {
                            skip.insert(index);
                            index += 1;
                        }
                        continue;
                    }
                    if seen_for && word_is(tokens.get(index), "access") {
                        skip.insert(index);
                        index += 1;
                        while index < end
                            && ["read", "write"]
                                .iter()
                                .any(|access| word_is(tokens.get(index), access))
                        {
                            skip.insert(index);
                            index += 1;
                        }
                        continue;
                    }
                    if seen_for && word_is(tokens.get(index), "lock") {
                        skip.insert(index);
                        index += 1;
                        while index < end
                            && ["read", "write"]
                                .iter()
                                .any(|access| word_is(tokens.get(index), access))
                        {
                            skip.insert(index);
                            index += 1;
                        }
                        continue;
                    }
                    if seen_for && word_is(tokens.get(index), "shared") {
                        skip.insert(index);
                        index += 1;
                        continue;
                    }
                    if seen_for && word_is(tokens.get(index), "as") {
                        skip.insert(index);
                        // Only an optional `Len = expression` follows; stop
                        // clause skipping so handle/Len variables are checked.
                        break;
                    }
                    index += 1;
                }
            }
            "input" | "print" | "write" | "close" | "lock" | "unlock" | "seek" | "get" | "put"
            | "name" | "kill" | "filecopy" | "mkdir" | "rmdir" | "setattr" | "reset" | "width"
            | "chdir" | "chdrive" => {
                skip.insert(start);
            }
            _ => {}
        }
    }
    skip
}

/// Named-argument label followed by `:=` in a call/argument-list context.
fn is_named_arg_label(tokens: &[Token<'_>], index: usize) -> bool {
    if !matches!(tokens.get(index), Some(Token::Word(_)))
        || !matches!(tokens.get(index + 1), Some(Token::Symbol(b':')))
        || !matches!(tokens.get(index + 2), Some(Token::Symbol(b'=')))
        || index == 0
    {
        return false;
    }
    match tokens.get(index - 1) {
        Some(Token::Symbol(b'(' | b',')) => true,
        Some(Token::Word(previous)) => {
            if index >= 2 && matches!(tokens.get(index - 2), Some(Token::Symbol(b'.'))) {
                return true;
            }
            !matches!(
                previous.to_ascii_lowercase().as_str(),
                "set"
                    | "let"
                    | "dim"
                    | "redim"
                    | "const"
                    | "public"
                    | "private"
                    | "static"
                    | "default"
                    | "global"
                    | "if"
                    | "then"
                    | "else"
                    | "elseif"
                    | "for"
                    | "each"
                    | "in"
                    | "while"
                    | "until"
                    | "select"
                    | "case"
                    | "with"
                    | "sub"
                    | "function"
                    | "property"
                    | "end"
                    | "exit"
                    | "call"
                    | "new"
                    | "option"
                    | "do"
                    | "loop"
                    | "next"
                    | "wend"
                    | "erase"
                    | "on"
            )
        }
        _ => false,
    }
}

fn procedure_keyword_index(tokens: &[Token<'_>]) -> Option<usize> {
    let mut index = 0usize;
    while ["public", "private", "default", "static", "global"]
        .iter()
        .any(|modifier| word_is(tokens.get(index), modifier))
    {
        index += 1;
    }
    ["sub", "function", "property"]
        .iter()
        .any(|keyword| word_is(tokens.get(index), keyword))
        .then_some(index)
}

fn keyword_after_visibility(tokens: &[Token<'_>], keyword: &str) -> Option<usize> {
    let mut index = 0usize;
    while ["public", "private", "global", "static", "default"]
        .iter()
        .any(|modifier| word_is(tokens.get(index), modifier))
    {
        index += 1;
    }
    word_is(tokens.get(index), keyword).then_some(index)
}

fn procedure_name_index(tokens: &[Token<'_>]) -> Option<usize> {
    let mut index = 0usize;
    while ["public", "private", "default", "static", "global"]
        .iter()
        .any(|modifier| word_is(tokens.get(index), modifier))
    {
        index += 1;
    }
    if word_is(tokens.get(index), "sub") || word_is(tokens.get(index), "function") {
        return (matches!(tokens.get(index + 1), Some(Token::Word(_)))).then_some(index + 1);
    }
    if word_is(tokens.get(index), "property") {
        index += 1;
        if ["get", "let", "set"]
            .iter()
            .any(|accessor| word_is(tokens.get(index), accessor))
        {
            index += 1;
        }
        return (matches!(tokens.get(index), Some(Token::Word(_)))).then_some(index);
    }
    None
}

fn parameter_names(tokens: &[Token<'_>], name_index: usize) -> Vec<(String, usize)> {
    let Some(Token::Symbol(b'(')) = tokens.get(name_index + 1) else {
        return Vec::new();
    };
    let mut depth = 0usize;
    let mut segments: Vec<Vec<(usize, &Token<'_>)>> = vec![Vec::new()];
    for (index, token) in tokens.iter().enumerate().skip(name_index + 1) {
        match token {
            Token::Symbol(b'(') => {
                depth += 1;
                if depth > 1 {
                    segments
                        .last_mut()
                        .expect("parameter list")
                        .push((index, token));
                }
            }
            Token::Symbol(b')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
                segments
                    .last_mut()
                    .expect("parameter list")
                    .push((index, token));
            }
            Token::Symbol(b',') if depth == 1 => segments.push(Vec::new()),
            _ => segments
                .last_mut()
                .expect("parameter list")
                .push((index, token)),
        }
    }
    let mut names = Vec::new();
    for segment in segments {
        for (index, token) in segment {
            if let Token::Word(word) = token {
                if ["byval", "byref", "optional", "paramarray"]
                    .iter()
                    .any(|modifier| word.eq_ignore_ascii_case(modifier))
                {
                    continue;
                }
                names.push((word.to_string(), index));
                break;
            }
        }
    }
    names
}

fn declaration_names_after<'a>(
    tokens: &[Token<'a>],
    start: usize,
    skip_preserve: bool,
) -> Vec<(&'a str, usize)> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => depth = depth.saturating_sub(1),
            Token::Word(word) if depth == 0 => {
                if skip_preserve && word.eq_ignore_ascii_case("preserve") && names.is_empty() {
                    continue;
                }
                names.push((*word, index));
            }
            _ => {}
        }
    }
    names
}

fn is_vb_reserved_word(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "option"
            | "explicit"
            | "sub"
            | "function"
            | "property"
            | "get"
            | "let"
            | "set"
            | "public"
            | "private"
            | "default"
            | "static"
            | "global"
            | "dim"
            | "redim"
            | "preserve"
            | "const"
            | "if"
            | "then"
            | "else"
            | "elseif"
            | "end"
            | "select"
            | "case"
            | "with"
            | "for"
            | "each"
            | "in"
            | "to"
            | "step"
            | "next"
            | "while"
            | "wend"
            | "do"
            | "loop"
            | "until"
            | "exit"
            | "on"
            | "error"
            | "resume"
            | "goto"
            | "gosub"
            | "call"
            | "new"
            | "class"
            | "me"
            | "byval"
            | "byref"
            | "optional"
            | "paramarray"
            | "and"
            | "or"
            | "xor"
            | "not"
            | "mod"
            | "eqv"
            | "imp"
            | "is"
            | "like"
            | "true"
            | "false"
            | "nothing"
            | "empty"
            | "null"
            | "stop"
            | "err"
            | "controller"
            | "vpmtimer"
            | "table"
            | "wscript"
            | "scriptengine"
            | "abs"
            | "array"
            | "asc"
            | "ascw"
            | "atn"
            | "cbool"
            | "cbyte"
            | "ccur"
            | "cdate"
            | "cdbl"
            | "chr"
            | "chrw"
            | "cint"
            | "clng"
            | "cos"
            | "createobject"
            | "csng"
            | "cstr"
            | "date"
            | "dateadd"
            | "datediff"
            | "datepart"
            | "dateserial"
            | "datevalue"
            | "day"
            | "eval"
            | "execute"
            | "executeglobal"
            | "filter"
            | "fix"
            | "formatcurrency"
            | "formatdatetime"
            | "formatnumber"
            | "formatpercent"
            | "getlocale"
            | "getobject"
            | "getref"
            | "hex"
            | "hour"
            | "inputbox"
            | "instr"
            | "instrrev"
            | "int"
            | "isarray"
            | "isdate"
            | "isempty"
            | "isnull"
            | "isnumeric"
            | "isobject"
            | "join"
            | "lbound"
            | "lcase"
            | "left"
            | "len"
            | "loadpicture"
            | "log"
            | "ltrim"
            | "mid"
            | "minute"
            | "month"
            | "monthname"
            | "msgbox"
            | "now"
            | "oct"
            | "randomize"
            | "replace"
            | "rgb"
            | "right"
            | "rnd"
            | "round"
            | "rtrim"
            | "scriptenginebuildversion"
            | "scriptenginemajorversion"
            | "scriptengineminorversion"
            | "second"
            | "setlocale"
            | "sgn"
            | "shell"
            | "sin"
            | "space"
            | "split"
            | "sqr"
            | "strcomp"
            | "strconv"
            | "string"
            | "strreverse"
            | "tan"
            | "time"
            | "timer"
            | "timeserial"
            | "timevalue"
            | "trim"
            | "typename"
            | "ubound"
            | "ucase"
            | "vartype"
            | "weekday"
            | "weekdayname"
            | "year"
            | "cverr"
            | "escape"
            | "unescape"
            | "erase"
            | "exp"
    ) || is_vb_constant(&lower)
}

/// True only for real VBScript `vb*` constants; other identifiers such as
/// `vball` or `vbCounter` remain normal names that Option Explicit checks.
fn is_vb_constant(lower: &str) -> bool {
    matches!(
        lower,
        "vbcrlf"
            | "vbcr"
            | "vblf"
            | "vbnewline"
            | "vbtab"
            | "vbback"
            | "vbformfeed"
            | "vbverticaltab"
            | "vbnullchar"
            | "vbnullstring"
            | "vbobjecterror"
            | "vbempty"
            | "vbnull"
            | "vbinteger"
            | "vblong"
            | "vbsingle"
            | "vbdouble"
            | "vbcurrency"
            | "vbdate"
            | "vbstring"
            | "vbobject"
            | "vberror"
            | "vbboolean"
            | "vbvariant"
            | "vbdataobject"
            | "vbdecimal"
            | "vbbyte"
            | "vbarray"
            | "vbuppercase"
            | "vblowercase"
            | "vbpropercase"
            | "vbunicode"
            | "vbfromunicode"
            | "vbwide"
            | "vbnarrow"
            | "vbkatakana"
            | "vbhiragana"
            | "vbbinarycompare"
            | "vbtextcompare"
            | "vbdatabasecompare"
            | "vbokonly"
            | "vbokcancel"
            | "vbabortretryignore"
            | "vbyesnocancel"
            | "vbyesno"
            | "vbretrycancel"
            | "vbcritical"
            | "vbquestion"
            | "vbexclamation"
            | "vbinformation"
            | "vbdefaultbutton1"
            | "vbdefaultbutton2"
            | "vbdefaultbutton3"
            | "vbdefaultbutton4"
            | "vbapplicationmodal"
            | "vbsystemmodal"
            | "vbok"
            | "vbcancel"
            | "vbabort"
            | "vbretry"
            | "vbignore"
            | "vbyes"
            | "vbno"
            | "vbmsgboxhelpbutton"
            | "vbmsgboxsetforeground"
            | "vbmsgboxright"
            | "vbmsgboxrtlreading"
            | "vbinfo"
            | "vbnormal"
            | "vbnormalfocus"
            | "vbhide"
            | "vbminimized"
            | "vbmaximized"
            | "vbminimizedfocus"
            | "vbmaximizedfocus"
            | "vbnormalnofocus"
            | "vbminimizednofocus"
            | "vbsunday"
            | "vbmonday"
            | "vbtuesday"
            | "vbwednesday"
            | "vbthursday"
            | "vbfriday"
            | "vbsaturday"
            | "vbusesystemdayofweek"
            | "vbusesystem"
            | "vbfirstjan1"
            | "vbfirstfourdays"
            | "vbfirstfullweek"
            | "vbgeneraldate"
            | "vblongdate"
            | "vbshortdate"
            | "vblongtime"
            | "vbshorttime"
    )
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

/// Names introduced by a `Const` statement (`Const a = 1, b = 2`) with token indices.
fn const_names_indexed<'a>(tokens: &[Token<'a>]) -> Vec<(&'a str, usize)> {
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
    for (index, token) in tokens.iter().enumerate().skip(start + 1) {
        match token {
            Token::Symbol(b'(') => depth += 1,
            Token::Symbol(b')') => depth = depth.saturating_sub(1),
            Token::Symbol(b',') if depth == 0 => expect_name = true,
            Token::Word(word) if depth == 0 && expect_name => {
                names.push((*word, index));
                expect_name = false;
            }
            _ => {}
        }
    }
    names
}

/// Names introduced by a `Const` statement (`Const a = 1, b = 2`).
fn const_names<'a>(tokens: &[Token<'a>]) -> Vec<&'a str> {
    const_names_indexed(tokens)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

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

/// Extra bounded-analysis state reported by the statement pass.
#[derive(Debug, Default, Clone, Copy)]
struct LintPass {
    findings_truncated: bool,
    token_limit_skipped: bool,
    statement_token_limit_skipped: bool,
    excluded_count: usize,
}

/// Findings of the statement pass: the script rules of [`RULES`].
#[allow(clippy::too_many_arguments)]
fn lint_script_with(
    script: &str,
    plugin: Option<&BTreeSet<String>>,
    system: Option<&SystemDeclarations>,
    table: Option<&TableContext>,
    filter: &FindingFilter,
    findings: &mut Vec<Finding>,
) -> Result<LintPass> {
    let script = script.strip_prefix('\u{feff}').unwrap_or(script);
    let mut statement_truncated = false;
    let mut statement_oversized = false;
    let mut excluded_count = 0usize;
    macro_rules! push_statement {
        ($findings:expr, $id:expr, $line:expr, $object:expr, $message:expr $(,)?) => {{
            if filter.allows($id) {
                statement_truncated |=
                    !push($findings, $id, $line, $object, $message, filter.finding_cap);
            } else {
                excluded_count += 1;
            }
        }};
    }
    let mut procedures: BTreeMap<String, BTreeMap<&'static str, usize>> = BTreeMap::new();
    let mut class_stack: Vec<String> = Vec::new();
    let mut procedure: Option<String> = None;
    let mut colours: BTreeSet<String> = BTreeSet::new();
    let mut consts: BTreeMap<String, usize> = BTreeMap::new();
    let mut timer_refs: Vec<(usize, String, &'static str)> = Vec::new();
    let mut callbacks: Vec<(usize, String)> = Vec::new();
    let mut handler_candidates: Vec<(usize, String, String, String)> = Vec::new();
    let mut handler_owners: BTreeSet<String> = BTreeSet::new();
    let mut option_assignments: Vec<(usize, String)> = Vec::new();
    let mut init_line: Option<usize> = None;
    let mut script_words: BTreeSet<String> = BTreeSet::new();
    scan_statements_bounded(
        script,
        |line, tokens| {
            for token in tokens {
                if let Token::Word(word) = token {
                    script_words.insert(word.to_ascii_lowercase());
                }
            }
            // Class blocks scope their members: class methods are not global
            // procedures and do not share the table/system namespace.
            if word_is(tokens.first(), "end") && word_is(tokens.get(1), "class") {
                class_stack.pop();
                colours.clear();
                return;
            }
            if word_is(tokens.first(), "class") {
                let name = word(tokens.get(1)).unwrap_or("class").to_ascii_lowercase();
                class_stack.push(name);
                colours.clear();
                return;
            }
            if let Some((name, kind)) = declaration(tokens) {
                let params = declaration_params(tokens);
                let lower = name.to_ascii_lowercase();
                let scope = class_stack.join(".");
                let key = format!("{scope}\0{lower}");
                // Property Get/Let/Set accessors legitimately share one name;
                // any Sub/Function or repeated accessor kind collides.
                let coexists = kind.starts_with("property_")
                    && procedures.get(&key).is_some_and(|kinds| {
                        !kinds.is_empty()
                            && kinds.keys().all(|existing| {
                                existing.starts_with("property_") && *existing != kind
                            })
                    });
                let duplicate_line = if coexists {
                    None
                } else {
                    procedures
                        .get(&key)
                        .and_then(|kinds| kinds.values().copied().min())
                };
                match duplicate_line {
                    Some(first) => push_statement!(
                        findings,
                        "script.duplicate-procedure",
                        Some(line),
                        None,
                        format!(
                            "'{name}' is already declared on line {first}; the later definition silently replaces the first"
                        ),
                    ),
                    None => {
                        procedures.entry(key).or_default().insert(kind, line);
                    }
                }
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
                    push_statement!(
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
                    push_statement!(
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
                    && let Some(declarations) =
                        system.and_then(|declarations| declarations.get(&lower))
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
                        push_statement!(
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
                    Some(first) => push_statement!(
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
                // Duplicate declarations are checked with line/column in the
                // bounded compile preflight below.
                return;
            }
            if vpmtimer_add(tokens) {
                push_statement!(
                    findings,
                    "script.vpmtimer-add",
                    Some(line),
                    None,
                    "vpmTimer.Add is broken; use a VPX timer or a queue/tick timer".to_string(),
                );
            }
            if let Some((value, expected)) = flasher_filter(tokens) {
                push_statement!(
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
                push_statement!(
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
                push_statement!(
                    findings,
                    "dialect.getmaterial-color-arith",
                    Some(line),
                    None,
                    format!(
                        "'{word}' holds a GetMaterial colour output (unsigned 32-bit VT_UI4 on Windows); using it in an expression fails with \"Variable uses an Automation type not supported in VBScript\""
                    ),
                );
            }
        },
        |_, _| {
            statement_oversized = true;
        },
    )?;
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
            push_statement!(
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
            push_statement!(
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
            push_statement!(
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
            push_statement!(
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
                push_statement!(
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
    let mut compile_known: BTreeSet<String> = BTreeSet::new();
    if let Some(table) = table {
        compile_known.extend(table.all_names.iter().cloned());
        if let Some(name) = &table.table_name {
            compile_known.insert(name.clone());
        }
    }
    if let Some(system) = system {
        compile_known.extend(system.keys().cloned());
    }
    if let Some(plugin) = plugin {
        compile_known.extend(plugin.iter().cloned());
    }
    let (compile, compile_token_limit_skipped, compile_excluded) =
        compile_preflight_detailed(script, &compile_known, filter)?;
    excluded_count += compile_excluded;
    let token_limit_skipped = compile_token_limit_skipped || statement_oversized;
    let remaining = filter.finding_cap.saturating_sub(findings.len());
    let compile_truncated = compile.findings_truncated || compile.findings.len() > remaining;
    let findings_truncated = statement_truncated || compile_truncated || token_limit_skipped;
    findings.extend(compile.findings.into_iter().take(remaining));
    Ok(LintPass {
        findings_truncated,
        token_limit_skipped,
        statement_token_limit_skipped: statement_oversized,
        excluded_count,
    })
}

/// Findings of the statement pass without table or system context.
#[allow(dead_code)]
fn lint_script(
    script: &str,
    plugin: Option<&BTreeSet<String>>,
    system: Option<&SystemDeclarations>,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    let filter = FindingFilter::default();
    let _ = lint_script_with(script, plugin, system, None, &filter, findings)?;
    Ok(())
}

/// Object names that break the script identifiers VPX generates for them.
#[allow(dead_code)]
fn check_object_names(names: &[String], findings: &mut Vec<Finding>) -> bool {
    let filter = FindingFilter::default();
    let mut excluded = 0usize;
    check_object_names_filtered(names, findings, &filter, &mut excluded)
}

fn check_object_names_filtered(
    names: &[String],
    findings: &mut Vec<Finding>,
    filter: &FindingFilter,
    excluded_count: &mut usize,
) -> bool {
    let mut dropped = false;
    for name in names {
        if name.is_empty() {
            continue;
        }
        let mut emit = |message: String| {
            if filter.allows("object.name-identifier") {
                dropped |= !push(
                    findings,
                    "object.name-identifier",
                    None,
                    Some(name),
                    message,
                    filter.finding_cap,
                );
            } else {
                *excluded_count += 1;
            }
        };
        if name.chars().count() > OBJECT_NAME_LIMIT {
            emit(format!(
                "object name is {} characters; VPX silently truncates names past {OBJECT_NAME_LIMIT}",
                name.chars().count()
            ));
        }
        if name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            emit(format!(
                "object name starts with a digit; a VBScript identifier cannot ({name})"
            ));
        }
        if let Some(character) = name
            .chars()
            .find(|c| !(c.is_ascii_alphanumeric() || *c == '_' || *c == ' '))
        {
            emit(format!(
                "object name contains '{character}', which breaks the VBScript arrays VPX generates for its objects"
            ));
        }
    }
    dropped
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
    let filter = FindingFilter::from_options(options);
    let mut findings: Vec<Finding> = Vec::new();
    let mut pass = lint_script_with(
        script,
        roots.plugin.as_ref(),
        roots.system.as_ref(),
        Some(&context),
        &filter,
        &mut findings,
    )?;
    let mut object_excluded = 0usize;
    if check_object_names_filtered(&names, &mut findings, &filter, &mut object_excluded) {
        pass.findings_truncated = true;
    }
    pass.excluded_count += object_excluded;
    finish_dialect(script, findings, options, &roots, pass)
}

/// Lints extracted script text with no VPX table. `known_names` are table
/// object/collection names assumed available to the script (case-insensitive);
/// they resolve handler and Option Explicit names without requiring a table
/// file. Timer names are not assumed from `known_names` because timer-missing
/// distinguishes stored Timer items; use
/// [`audit_script_text_with_known_and_timers`] when timer names are known.
/// Configured script roots are still consulted exactly as in
/// [`audit_script_with`], and the script is bounded by the same 8 MiB analysis
/// limit and compile-preflight caps.
#[allow(dead_code)]
pub fn audit_script_text_with_known(
    script: &str,
    known_names: &BTreeSet<String>,
    options: &LintOptions,
) -> Result<ScriptDialect> {
    audit_script_text_with_context(script, known_names, &BTreeSet::new(), options)
}

/// Like [`audit_script_text_with_known`], with explicit stored Timer item
/// names for `script.timer-missing`.
#[allow(dead_code)]
pub fn audit_script_text_with_known_and_timers(
    script: &str,
    known_names: &BTreeSet<String>,
    timer_names: &BTreeSet<String>,
    options: &LintOptions,
) -> Result<ScriptDialect> {
    audit_script_text_with_context(script, known_names, timer_names, options)
}

fn audit_script_text_with_context(
    script: &str,
    known_names: &BTreeSet<String>,
    timer_names: &BTreeSet<String>,
    options: &LintOptions,
) -> Result<ScriptDialect> {
    options.validate()?;
    if script.len() > MAX_SCRIPT {
        bail!("Decoded script exceeds 8 MiB analysis limit");
    }
    let roots = scan_script_roots()?;
    let mut context = TableContext::default();
    for name in known_names {
        if name.is_empty() {
            continue;
        }
        context.all_names.insert(name.to_ascii_lowercase());
    }
    for name in timer_names {
        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        context.all_names.insert(lower.clone());
        context.timer_names.insert(lower);
    }
    let filter = FindingFilter::from_options(options);
    let mut findings: Vec<Finding> = Vec::new();
    let pass = lint_script_with(
        script,
        roots.plugin.as_ref(),
        roots.system.as_ref(),
        Some(&context),
        &filter,
        &mut findings,
    )?;
    finish_dialect(script, findings, options, &roots, pass)
}

fn finish_dialect(
    script: &str,
    findings: Vec<Finding>,
    options: &LintOptions,
    roots: &RootDeclarations,
    mut pass: LintPass,
) -> Result<ScriptDialect> {
    let (mut findings, mut summary, baseline) = apply_options(findings, options)?;
    if findings.len() > MAX_COMPILE_FINDINGS {
        pass.findings_truncated = true;
        if baseline.is_some() {
            let mut new_findings = Vec::new();
            let mut old_findings = Vec::new();
            for finding in findings {
                if finding.baseline_state.as_deref() == Some("new") {
                    new_findings.push(finding);
                } else {
                    old_findings.push(finding);
                }
            }
            let mut limited = Vec::with_capacity(MAX_COMPILE_FINDINGS);
            limited.extend(new_findings.into_iter().take(MAX_COMPILE_FINDINGS));
            if limited.len() < MAX_COMPILE_FINDINGS {
                limited.extend(
                    old_findings
                        .into_iter()
                        .take(MAX_COMPILE_FINDINGS - limited.len()),
                );
            }
            findings = limited;
        } else {
            findings.truncate(MAX_COMPILE_FINDINGS);
        }
        let excluded = summary.excluded;
        summary = SeveritySummary {
            excluded,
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
    }
    summary.excluded += pass.excluded_count;
    let mut rules_not_run = Vec::new();
    if roots.plugin.is_none() {
        let reason = roots.plugin_reason.clone().unwrap_or_else(|| {
            format!(
                "{SCRIPT_ROOTS_ENV} names no folder with a globalplugin.vbs; the plugin namespace was not checked"
            )
        });
        rules_not_run.push(NotRun {
            rule: "script.globalplugin-collision".to_string(),
            reason,
        });
    }
    if roots.system.is_none() {
        let reason = roots.system_reason.clone().unwrap_or_else(|| {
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
    if pass.token_limit_skipped {
        let reason = if pass.statement_token_limit_skipped {
            "one or more statements exceeded the 4096-token analysis limit and were skipped; this rule may have missed findings in skipped statements"
        } else {
            "one or more statements exceeded the 4096-token analysis limit and were skipped; this rule may have missed compile findings in skipped statements"
        };
        for rule in RULES {
            if !rules_not_run.iter().any(|not_run| not_run.rule == rule.id) {
                rules_not_run.push(NotRun {
                    rule: rule.id.to_string(),
                    reason: reason.to_string(),
                });
            }
        }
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
        findings_truncated: pass.findings_truncated,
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
        let script = "Option Explicit\r\nDim x, y, mat, ba, gl, cc, Flasher1\r\n\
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
        assert_eq!(
            rules("Sub Foo()\r\nEnd Sub\r\nFunction Foo()\r\nEnd Function\r\n")?,
            ["script.duplicate-procedure"]
        );
        assert_eq!(
            rules("Property Get Foo()\r\nEnd Property\r\nSub Foo()\r\nEnd Sub\r\n")?,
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
    fn solcallback_collision_skips_script_declared_property() -> Result<()> {
        let system = system_map(
            "core.vbs",
            "Property Get SharedHandler()\r\nEnd Property\r\n",
        );
        let script = concat!(
            "Property Get SharedHandler()\r\nEnd Property\r\n",
            "Sub Init()\r\n",
            "  SolCallback(1) = \"SharedHandler\"\r\n",
            "End Sub\r\n",
        );
        let mut findings = Vec::new();
        lint_script(script, None, Some(&system), &mut findings)?;
        assert!(
            !findings
                .iter()
                .any(|finding| finding.rule == "script.solcallback-builtin-collision"),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.rule == "script.core-vbs-collision"),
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
    fn audit_script_text_with_known_runs_full_dialect_without_table() -> Result<()> {
        let mut known = BTreeSet::new();
        known.insert("Timer1".to_string());
        let script = concat!(
            "Option Explicit\r\n",
            "Sub Timer1_Timer()\r\n",
            "  Dim local\r\n",
            "  local = 1\r\n",
            "  missing = 2\r\n",
            "End Sub\r\n",
            "Sub Ghost_Hit()\r\n",
            "End Sub\r\n",
        );
        let report = audit_script_text_with_known(script, &known, &LintOptions::default())?;
        assert!(!report.findings_truncated);
        assert!(
            report.findings.iter().any(|finding| {
                finding.rule == "script.option-explicit-undeclared"
                    && finding.message.contains("missing")
            }),
            "{:?}",
            report.findings
        );
        // Known object names do not imply stored Timer items.
        assert!(
            report.findings.iter().any(|finding| {
                finding.rule == "script.timer-missing" && finding.message.contains("Timer1")
            }),
            "{:?}",
            report.findings
        );
        assert!(
            !report.findings.iter().any(|finding| {
                finding.rule == "script.handler-object-missing"
                    && finding.message.contains("Timer1")
            }),
            "{:?}",
            report.findings
        );
        assert!(
            report.findings.iter().any(|finding| {
                finding.rule == "script.handler-object-missing" && finding.message.contains("Ghost")
            }),
            "{:?}",
            report.findings
        );

        let timers = BTreeSet::from(["Timer1".to_string()]);
        let report = audit_script_text_with_known_and_timers(
            script,
            &known,
            &timers,
            &LintOptions::default(),
        )?;
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule == "script.timer-missing"),
            "{:?}",
            report.findings
        );

        let known_object = BTreeSet::from(["Flasher1".to_string()]);
        let interval_script = concat!(
            "Option Explicit\r\n",
            "Sub Init()\r\n",
            "  Flasher1.Interval = 100\r\n",
            "End Sub\r\n",
        );
        let report =
            audit_script_text_with_known(interval_script, &known_object, &LintOptions::default())?;
        assert!(
            report.findings.iter().any(|finding| {
                finding.rule == "script.timer-missing"
                    && finding.object.as_deref() == Some("Flasher1")
            }),
            "{:?}",
            report.findings
        );
        let report = audit_script_text_with_known_and_timers(
            interval_script,
            &known_object,
            &known_object,
            &LintOptions::default(),
        )?;
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule == "script.timer-missing"),
            "{:?}",
            report.findings
        );

        let timers_only = BTreeSet::from(["Timer1".to_string()]);
        let timer_script = concat!(
            "Option Explicit\r\n",
            "Sub Init()\r\n",
            "  Timer1.Interval = 100\r\n",
            "  Timer1.Enabled = True\r\n",
            "End Sub\r\n",
        );
        let report = audit_script_text_with_known_and_timers(
            timer_script,
            &BTreeSet::new(),
            &timers_only,
            &LintOptions::default(),
        )?;
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule == "script.option-explicit-undeclared"),
            "{:?}",
            report.findings
        );
        assert!(
            !report
                .findings
                .iter()
                .any(|finding| finding.rule == "script.timer-missing"),
            "{:?}",
            report.findings
        );
        Ok(())
    }

    #[test]
    fn excluded_findings_do_not_consume_the_finding_cap() -> Result<()> {
        let mut script = String::from("Const Shared = 1\r\n");
        for _ in 0..250 {
            script.push_str("Const Shared = 2\r\n");
        }
        script.push_str("Flasher1.filter = \"additive\"\r\n");
        let options = LintOptions {
            excluded: BTreeSet::from(["script.const-redefinition".to_string()]),
            ..Default::default()
        };
        let report = audit_script_text_with_known(&script, &BTreeSet::new(), &options)?;
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].rule, "script.flasher-filter-case");
        assert!(!report.findings_truncated);
        assert_eq!(report.summary.excluded, 250);
        Ok(())
    }

    #[test]
    fn baseline_new_only_keeps_new_findings_past_cap() -> Result<()> {
        let mut script = String::from("Const Shared = 1\r\n");
        for _ in 0..200 {
            script.push_str("Const Shared = 2\r\n");
        }
        script.push_str("Flasher1.filter = \"additive\"\r\n");
        let first =
            audit_script_text_with_known(&script, &BTreeSet::new(), &LintOptions::default())?;
        let baseline: Vec<Finding> = first
            .findings
            .into_iter()
            .filter(|finding| finding.rule == "script.const-redefinition")
            .collect();
        assert_eq!(baseline.len(), 200);
        let options = LintOptions {
            baseline: Some(baseline),
            new_only: true,
            ..Default::default()
        };
        let report = audit_script_text_with_known(&script, &BTreeSet::new(), &options)?;
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].rule, "script.flasher-filter-case");
        let baseline_summary = report.baseline.expect("baseline summary");
        assert_eq!(baseline_summary.existing_findings, 200);
        assert_eq!(baseline_summary.new_findings, 1);
        Ok(())
    }

    #[test]
    fn compile_preflight_marks_truncated_when_statement_limit_skips() -> Result<()> {
        let mut expression = String::from("x = 1");
        for _ in 0..3000 {
            expression.push_str(" + 1");
        }
        let script = format!("Sub Main()\r\n  {expression}\r\nEnd Sub\r\n");
        let preflight = compile_preflight_with_known(&script, &BTreeSet::new())?;
        assert!(preflight.findings_truncated);
        assert!(
            preflight.findings.iter().any(|finding| {
                finding.rule == "script.malformed-statement"
                    && finding.message.contains("4096-token")
            }),
            "{:?}",
            preflight.findings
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
