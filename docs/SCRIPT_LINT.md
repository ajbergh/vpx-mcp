# Windows-dialect script lint

`vpx_audit_script_dialect` (MCP) and `--script-lint <table.vpx>` (CLI) lint the
embedded VBScript for two kinds of trap:

* forms the **Windows VBScript host** that Visual Pinball runs rejects, while
  Wine's host — which the Linux and macOS test engines use — accepts them, so
  they pass every non-Windows run; and
* script shapes that fail **silently in every host**.

It is bounded, static and read-only: nothing evaluates or executes the script,
opens a player or writes a file. Every finding carries the physical one-based
`line` (and one-based character, not byte, `column` where a token position is
known, including compile-preflight findings), a `message`, the `fix` and the
`source` the rule was learned from. A UTF-8 BOM before `Option Explicit` is
ignored for preflight detection.

The WF-03 compile preflight adds duplicate local declarations plus missing block
terminators, malformed statements/block nesting and detectable `Option Explicit`
undeclared names. The preflight recognises numeric literals (`&H`, `&O`,
scientific notation and the trailing `&` Long suffix), `Option Base`/`Option
Compare`, file-I/O statements and contextual keywords without treating them as
undeclared names, and treats `name:=value` named arguments as legal rather than
statement separators. The rule table has twenty rules.

Compile-preflight findings are capped at 200 per script; when that cap, the
pending-reference cap or a skipped >4096-token statement truncates analysis,
`findings_truncated` is set. `rules_not_run` lists real rule IDs only for
skipped >4096-token statements (the rules that may have missed findings) and
for missing or unreadable `VPX_SCRIPT_ROOTS` system scripts; the finding and
pending-reference caps set `findings_truncated` without adding `rules_not_run`
entries.

```powershell
vpx-mcp --script-lint Development.vpx --json lint.json   # exit 0 clean, 3 findings
vpx-mcp --script-lint --rules                            # the rule table with citations
vpx-mcp --script-lint Development.vpx --exclude object.name-identifier
vpx-mcp --script-lint Development.vpx --severity script.vpmtimer-add=info
vpx-mcp --script-lint Development.vpx --baseline lint.json --new-only
```

MCP: `vpx_audit_script_dialect { "path": "Development.vpx", "exclude": [],
"severity_overrides": {}, "baseline": "baseline.json", "new_only": false }`
returns the same document (`schema_version`, `script_lines`, `script_sha256`,
`findings`, `summary`, optional `baseline`, `rules_run`, `rules_not_run`).
`baseline` in MCP is relative to `VPX_ASSETS_ROOT`.

**Class-aware members.** Declarations inside `Class … End Class` are scoped to
that class: a method such as `Class_Initialize` or a helper with the same name
in two classes is not reported as a duplicate or as a global `core.vbs` /
`globalplugin.vbs` collision. Duplicate methods inside one class, and global
collisions for top-level declarations, are still reported.

**CI options.** `--exclude <rule>` (repeatable/comma-separated) suppresses a
rule and increments `summary.excluded`; `--severity <rule>=warning|info|off`
overrides a finding's severity (or excludes it with `off`). `summary` counts
`warning`, `info`, `other`, `total` and `excluded`. `--baseline <file>` accepts
a previous lint report (its `findings` array) or a bare findings array: current
findings get `baseline_state: "new"|"existing"`, `baseline` reports
`baseline_findings`, `new_findings`, `existing_findings` and `resolved_findings`,
and the CLI exits `3` only when new findings exist. `--new-only` filters
`findings` to the new ones. `script.globalplugin-collision` reports itself in
`rules_not_run` when `VPX_SCRIPT_ROOTS` names no folder with a `globalplugin.vbs`;
`script.core-vbs-collision` and `script.solcallback-builtin-collision` report
themselves there when no configured folder has `core.vbs`, `spike2.vbs` or
`VPMKeys.vbs`.

## Rules

| Rule id | Severity | Finds | Source the rule was learned from |
| --- | --- | --- | --- |
| `dialect.then-bare-else` | warning | One-line `If c Then <bare call> Else …` where the `Then` branch is a bare (optionally dotted) identifier other than `Exit`/`End`. The Windows host stops at compile time with a syntax error at the `Else`. `Then X : Else Y`, assignments and calls with arguments are legal and are not flagged. | `pinball-preservation-toolkit` `tools/vbs_lint.py` (`then-bare-else`, 2026-10-14) |
| `dialect.getmaterial-color-arith` | warning | Any expression on a `GetMaterial` colour output (arguments 9–11): on Windows the value is an unsigned 32-bit `VT_UI4` and the expression fails with *"Variable uses an Automation type not supported in VBScript"*. Passing it straight back to `UpdateMaterial`, or `Dim`ming it, is fine; the variables are scoped to the procedure. | `pinball-preservation-toolkit` `tools/vbs_lint.py` (`getmaterial-color-arith`, 2026-10-18) |
| `dialect.reserved-parameter` | warning | A `Sub`/`Function` parameter named `on`. `On` is reserved (`On Error`), so the Windows host fails at load with *"Expected '('"*. | `pinball-preservation-toolkit` `gotchas/vpx-runtime.md` |
| `script.duplicate-procedure` | warning | Two `Sub`/`Function`/`Property` declarations with the same name (case-insensitive) in the same scope, or a repeated Property accessor kind; `Property Get`/`Let`/`Set` accessors with different kinds coexist. Class-scoped members are checked per class, so the same method name in different classes is not a duplicate. VPX does not always raise an error; the later definition silently wins, so an event handler such as `Foo_Collide` stops running. | `vpw-wiki` `docs/guides/vbscript-patterns.md` (Duplicate Sub Names) |
| `script.duplicate-declaration` | warning | The same name declared twice in one scope (procedure, class or module) across `Dim`, parameters, visibility declarations, `Const` and `ReDim`; includes duplicate names in one `ReDim a, a` statement. Legal dynamic-array `ReDim` after `Dim` (and later resizes) is accepted. The last definition wins; VPX 10.8.1 reports it as a table validation warning. | `vpw-wiki` `docs/guides/vbscript-patterns.md`, `docs/guides/troubleshooting.md` |
| `script.vpmtimer-add` | warning | A `vpmTimer.Add` call. The helper is broken; in quantity, a mistyped callback name fails at runtime as an opaque VBSE_OLE error with no line number. | `vpw-wiki` `docs/guides/vbscript-patterns.md` |
| `script.flasher-filter-case` | warning | `<flasher>.filter = "<value>"` whose value matches `Additive`, `Multiply`, `Overlay` or `Screen` case-insensitively but not exactly. Flasher filter strings are case-sensitive. | `vpw-wiki` `docs/guides/vbscript-patterns.md` |
| `script.globalplugin-collision` | warning | A top-level (non-class) declaration that also exists in a `globalplugin.vbs` under `VPX_SCRIPT_ROOTS`. VPX loads the plugin into the table script's namespace, so the plugin's definition silently overrides the table's. | `vpw-wiki` `docs/guides/vbscript-patterns.md` |
| `script.core-vbs-collision` | warning | A top-level (non-class) declaration that also exists in `core.vbs`, `spike2.vbs` or `VPMKeys.vbs` under `VPX_SCRIPT_ROOTS`; class members do not share the global namespace and are not flagged. VPX loads these scripts into the table namespace. A differing parameter signature (for example the table's `Sub SolAutoPlunger(Enabled)` against `core.vbs`'s `(p, e)`) loads and then fails at the call site with *"Wrong number of arguments or invalid property assignment"*; a same-signature collision is reported too because the system definition can still replace the table's routine. Parameter names are ignored for the signature comparison; parameter count and optional/array shape are compared, an omitted direction defaults to ByRef, and a ByVal/ByRef-only difference is reported separately from an arity mismatch. `Property Get`/`Let`/`Set` accessors of one name coexist and are compared only with the same accessor kind. Configured scripts are decoded lossily for Windows-1252 bytes; unreadable, oversized or invalid script-root configurations leave the rule in `rules_not_run` with the reason. | VPX 10.9 `scripts/core.vbs` (`SolAutoPlunger(p, e)`) and the 2026-12-27 `tfmt_100h` conversion field report |
| `script.timer-missing` | warning | A timer referenced by the script when no stored Timer game item has that name (case-insensitive): a top-level `Sub X_Timer` handler, an explicit `X.Interval` reference, or any `vpmTimer` use (which expects `PulseTimer`; the finding names the runtime failure *"This table has no timer named PulseTimer"*). The table's own `<Table>_Timer` is not treated as an object timer. Names are bounded in messages. | `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) and `vpxcompat` `missing-pulse-timer` (CI-12) |
| `script.solcallback-builtin-collision` | warning | A handler registered by `SolCallback(n) = "Name"` (or `SolModCallback`/`SolMask`) that is also a built-in procedure in the configured `core.vbs`, `spike2.vbs` or `VPMKeys.vbs`. If the script itself declares that routine globally, only `script.core-vbs-collision` reports the declaration; the callback rule skips the duplicate. Needs `VPX_SCRIPT_ROOTS` system scripts, otherwise it is listed in `rules_not_run`. | `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) and VPX 10.9 `scripts/core.vbs` built-ins |
| `script.handler-object-missing` | warning | A top-level `Sub X_Hit`, `X_UnHit`, `X_Slingshot` or `X_Spin` handler whose object `X` does not exist as a stored game item or collection (case-insensitive). The table's own name is ignored. | `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) and VPX 10.9 scripting event names |
| `object.unreferenced-event-geometry` | info | A stored `Bumper`, `Kicker`, `HitTarget` or `Spinner` whose identifier-safe name appears nowhere as a word in the script and has no `_Hit`/`_UnHit`/`_Spin` handler, so its event is unwired. Scope is deliberately limited to these event-bearing types and whole-word script references; triggers (commonly wired by number or collections) are excluded, and objects used only through collections or dynamic lookup may still be reported as info. | `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) and VPX 10.9 scripting part events |
| `script.vpm-option-order` | warning | An assignment (or `Const`) to `UseLamps`, `UseSolenoids` or `UseVPMModSol` after `Controller.GameName` initialization or `vpmInit` in the script; the VPM core scripts read those options during initialization, so a late assignment takes no effect. | VPX 10.9 `docs/scripting.md` (VPM core scripts header) and `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) |
| `script.const-redefinition` | warning | A second `Const` of the same name (case-insensitive) in the same scope, typically after script injection or conversion appends duplicate header constants. Class and procedure scopes are checked separately, and duplicate `Dim`s remain under `script.duplicate-declaration`. | `Transformers LE/vpx-mcp_usage_report_whitewood.md` §5.5 (2026-12-30) |
| `script.missing-end` | warning | An open `Sub`, `Function`, `Property`, `If`, `Select Case`, `With`, `Do`, `For`, `While` or `Class` block has no matching `End ...` terminator before the end of the script. | White-wood 0.2 field report WF-03 (2026-12-30) and VBScript block syntax |
| `script.block-nesting` | warning | Mismatched or stray `Else`, `Case` or `End ...` terminators, or blocks closed in the wrong order. Single-line colon-separated blocks (`If ... Then ... : End If`, plus `Public Sub ... : ... : End Sub`) are accepted as legal VBScript. | White-wood 0.2 field report WF-03 (2026-12-30) and VBScript control-flow syntax |
| `script.malformed-statement` | warning | Unbalanced parentheses, unterminated strings, missing `Then`, incomplete declarations, dangling assignments, unexpected `:=` outside a named argument or invalid mid-statement symbols that stop VBScript compilation. Omitted comma-separated arguments such as `Err.Raise 8732 ,, "message"` and named arguments with `:=` are legal and not flagged. | White-wood 0.2 field report WF-03 (2026-12-30) and VBScript statement grammar |
| `script.option-explicit-undeclared` | warning | With `Option Explicit`, a name used without `Dim`/`Const`/`ReDim`/parameter or a visible class/module declaration (case-insensitive; table objects, collections, common VPX/VPM globals and VBScript built-ins are treated as declared). Only an executable `ExecuteGlobal` statement suppresses the whole-script check, because it can inject arbitrary global declarations; `LoadVPM` and `GetTextFile` calls alone do not suppress it. | White-wood 0.2 field report WF-03 (2026-12-30) and VBScript Option Explicit rules |
| `object.name-identifier` | warning | A table object whose name is longer than 31 characters (VPX truncates silently), starts with a digit (not a VBScript identifier), or contains a character outside letters, digits, underscore and space (quotes and slashes break the VBScript arrays VPX generates). Spaces are deliberately not flagged. | `vpw-wiki` `docs/guides/best-practices.md`, `docs/guides/vbscript-patterns.md` |

## What it does not do

* **No execution or host compile check.** The syntax/compile preflight is a
  bounded static VBScript check (duplicate declarations, block balancing,
  malformed statements and detectable `Option Explicit` names); it does not run
  `cscript`, Wine or Visual Pinball and cannot prove arbitrary VBScript compiles
  on every host. The Windows parse behaviour of the two `dialect.*` rules comes
  from the incidents recorded in their sources. For structural script diagnostics
  use `vpx_audit_structured`; for structure/MAC/geometry use `vpx_verify_table`.
* **No DOF checks.** `DOFOn` versus `DOFPulse` safety depends on the DOF
  configuration, which is not part of the table.
* **No semantic analysis.** Expressions are not evaluated and includes are not
  followed; `vpx_analyze_script_dependencies` covers COM and include hints.
  Object-binding rules (`script.timer-missing`, `script.handler-object-missing`,
  `object.unreferenced-event-geometry`) compare the lexical script against the
  table's stored game items and collections; dynamically created objects and
  object names assembled at runtime are not resolved. Timer usage is limited to
  `_Timer` handlers, `.Interval` references and `vpmTimer`; geometry absence is
  an info finding only for Bumper, Kicker, HitTarget and Spinner objects whose
  names never appear in the script.

## Provenance and licence

The rules restate facts from two community sources, pinned by commit:

* **`vpw-wiki`** (`https://github.com/dcbenji/vpw-wiki` @ `038f6fe`, 2026-04-13)
  declares **no licence**, so its prose is not copied or closely paraphrased —
  only the facts are restated, with the page named on each rule.
* **`pinball-preservation-toolkit`**
  (`https://github.com/dcbenji/pinball-preservation-toolkit` @ `f05b88b`,
  2026-12-26) is **GPL-3.0**; the two `vbs_lint.py` rules are re-implemented
  here from their described behaviour, and no code or text was copied.

If either project records a licence, note it here and in the rule rows.

## Adding a rule

Add one row to `RULES` in `src/script_dialect.rs` (id, severity, title, why,
fix, source) and one check in `lint_script` or `check_object_names`. Keep a rule
narrow enough that every finding is worth fixing, and cite the source it was
learned from. The module tests assert that ids are unique and that every row
carries a fix and a source.
