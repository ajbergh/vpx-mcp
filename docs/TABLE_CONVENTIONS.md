# VPW table-convention audit

`vpx_audit_table_conventions` (MCP) and `--table-conventions <table.vpx>` (CLI)
check the table-level conventions that are easy to break and hard to see: how
timers are configured and layered, and whether flasher names still match the
script's solenoid registrations. It is read-only and static: it reads the
stored game items and the embedded script, never runs either, and writes
nothing except an optional `--json` report.

```powershell
vpx-mcp --table-conventions Development.vpx --json conventions.json   # exit 0 clean, 3 findings
vpx-mcp --table-conventions --rules                                   # the rule table with citations
```

MCP: `vpx_audit_table_conventions { "path": "Development.vpx" }` returns the
same document (`schema_version`, `table_sha256`, `timers`, `flashers`,
`findings`, `rules_run`, `rules_not_run`).

## Rules

| Rule id | Severity | Finds | Source the rule was learned from |
| --- | --- | --- | --- |
| `timer.interval-one` | warning | A timer whose interval is 1 ms. It fires every millisecond and is extremely wasteful; moving such timers to per-frame (interval −1) more than doubled the frame rate on a reported table. At most one fast timer per table is ever justified. | `vpw-wiki` `docs/guides/vbscript-patterns.md` (Timer Pitfalls); `pinball-preservation-toolkit` `gotchas/vpx-runtime.md` |
| `timer.sub-frame-period` | info | A timer period under 10 ms (2–9 ms): below a 60 Hz frame and below the 10 ms physics-timer standard. VPX 10.8.1's own validation warns about periods below the frame rate because they cause stutters; some are required for scripted physics, hence `info`. A 10 ms physics timer is **not** flagged. | `vpw-wiki` `docs/guides/troubleshooting.md` (VPX 10.8.1 validation warnings) |
| `layer.timer-outside-timer-layer` | warning | A timer on a named editor layer whose name does not contain `timer`. Timers kept on another layer (for example a lightmap layer) do not survive a re-bake of that layer. Numeric or unnamed layers are not judged; a table with no named layers reports the rule as not run. | `vpw-wiki` `docs/guides/best-practices.md` (Layer Organization Standards) |
| `naming.flasher-solenoid` | info | A flasher named `f1<sol#>` (solenoid 9 → `f109`) whose number has no `SolCallback(n)` in the script. Reports itself as not run when the table has no flashers or the script registers no `SolCallback`. | `vpw-wiki` `docs/guides/best-practices.md` (Flasher Naming Convention) |

## What it does not do

* **No runtime claim.** Stored intervals and layers say nothing about timer
  scheduling or frame rate; they are what the table stores.
* **No layer-scheme enforcement.** The community layer numbering (collidable,
  primitives, lights, VR) is a convention, not a defect list; only the timer
  layer is checked, because a timer on the wrong layer is silently lost.
* **No DOF, texture or mesh checks** — see [Script lint](SCRIPT_LINT.md) for the
  script rules, and the asset and mesh audits for their own domains.

## Provenance and licence

The rules restate facts from `dcbenji/vpw-wiki`
(`https://github.com/dcbenji/vpw-wiki` @ `038f6fe`, 2026-04-13, **no declared
licence** — facts restated, page cited, prose not copied) and
`dcbenji/pinball-preservation-toolkit`
(`https://github.com/dcbenji/pinball-preservation-toolkit` @ `f05b88b`,
2026-12-26, **GPL-3.0** — rule re-implemented, no code or text copied). See
[SCRIPT_LINT.md](SCRIPT_LINT.md#provenance-and-licence) for the shared note.

## Adding a rule

Add one row to `RULES` in `src/table_conventions.rs` (id, severity, title, why,
fix, source) and one check in `audit`. A rule belongs here when it can be
decided from the stored game items (and, at most, the embedded script) with an
exact fact behind it; anything needing a player run belongs to the opt-in
player commands instead.
