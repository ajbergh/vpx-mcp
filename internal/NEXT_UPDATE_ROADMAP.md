# Next-update roadmap

Source reports:
- `vpx-mcp-next-update-report.md` (2026-12-29) — NU-01–NU-14, implemented below.
- `Transformers LE/vpx-mcp_usage_report_whitewood.md` (2026-12-30) — white-wood build follow-ups WW-01–WW-14, added below; already-covered observations are recorded so they are not re-added.

This roadmap records every valid issue from those reports, its acceptance
criteria and the planned diagnostics. All items are implemented and tested
before the roadmap is marked complete; no item is closed by documentation alone
when a code change is required.

Sizes: **S** focused change with tests, **M** a module or CLI/API surface,
**L** a new contract.

| ID | Report | Size | Issue | Acceptance | Status |
| --- | --- | --- | --- | --- | --- |
| NU-01 | P0 #1 | M | Full-script read/export without truncation | A >512 KiB script is retrievable with explicit pages or one exact export; decoded byte count, line count, SHA-256, encoding and line endings are reported. | Done |
| NU-02 | P0 #2 | S | Player-session relative table paths and early-exit diagnostics | Relative table paths resolve by the shared table-path rule; missing tables fail validation before launch; early exits report resolved path, command line, working directory, exit code and stderr/stdout diagnostics. | Done |
| NU-03 | P0 #3 | S | Consecutive `wait_log` steps advance a persistent log cursor | Repeating the same pattern matches successive occurrences and reports matched line, offset and consumption. | Done |
| NU-04 | P0 #4 | S | Explicit `wait`/delay step | Fixed delays run without captures or fake key presses; scenario budgets and receipts stay consistent. | Done |
| NU-05 | P0 #5 | M | `capture` honors window/sidecar rectangles and reports geometry | Sidecar/window captures use the requested rect and report `basis`, `rect`, `width`, `height`, `bytes`, `sha256`; desktop fallback is explicit. Captures support image format/scale options. | Done |
| NU-06 | P0 #6 | S | Key-map import or documented default mapping | A copy-ready default key map and CLI import helper are documented; key step reports name, scancode and delivery. | Done |
| NU-07 | P1 #7 | S | Script replacement preflight and root errors | Doctor/capabilities state whether large-script replacement is ready and name missing env vars; disjoint-root errors name both paths and a remedy; tool description states the `VPX_ASSETS_ROOT` prerequisite. | Done |
| NU-08 | P1 #8 | M | Consistent relative table-path handling | One rule (absolute as-is; relative under `VPX_TABLES_ROOT` when set, otherwise CWD) is documented and used by CLI commands and embedded VPXTool table commands. | Done |
| NU-09 | P1 #9 | M | External controller profile and device-inventory workflow | Local profile files and normalized inventory files feed `vpx_plan_device_map`, `vpx_validate_device_map` and `--conversion-audit`; `rules_not_run` names the concrete input to provide; schemas/docs/examples describe custom profiles. | Done |
| NU-10 | P1 #10 | M | Class-aware script lint with exclusions, overrides and baseline | Class-scoped methods do not produce false global collision/duplicate warnings; exclusions/severity overrides, `--baseline` new-findings mode and severity summary counts exist and are tested. | Done |
| NU-11 | P2 #11 | S | `extractvbs` sidecar safety | Non-interactive default sidecar writes fail with a clear remedy unless `--allow-sidecar` or an explicit output path is given; sidecar writes keep a prominent warning. | Done |
| NU-12 | P2 #12 | S | Player-session schema and documentation corrections | Docs cover build type/minimum, keys map/defaults, path rule, `wait_log` cursor semantics, capture geometry and a wait-based boot pattern. | Done |
| NU-13 | P2 #13 | S | Object-index Z and selected raw properties | Rows carry Z where stored and selected raw properties (ball Z, kicker enabled/orientation, timer interval/enabled, visibility state details). | Done |
| NU-14 | P2 #14 | S | Script file-I/O diagnostics in player-session reports | Log I/O failures surface attempted path/error and a compact `script_file_io_failures` summary in session reports and player-log key lines. | Done |

## Validation plan

- Unit tests in the owning modules for each item.
- CLI integration tests for player-session path/wait/capture/key/wait-step,
  script-lint baseline/exclusions, relative-path consistency, external
  controller profile/inventory audit, and extractvbs safety.
- MCP integration tests for full-script paging/export and script-replace
  preflight diagnostics.
- `cargo fmt --all -- --check`, `cargo test --locked`, Python tests and
  `python scripts/tool_inventory.py` when the tool inventory changes.
- Docs updated in the same change: `docs/CLI_REFERENCE.md`,
  `docs/TOOL_REFERENCE.md`, `docs/SCRIPT_LINT.md`,
  `docs/VPMU_CONVERSION_WORKFLOW.md`, `docs/HOW_TO.md`, `CHANGELOG.md` and the
  task/profile/tool-count locations required by the repository checks.

## Progress log

- Roadmap created from the 2026-12-29 report.
- Implemented NU-01–NU-14 on `feat/next-update-p0-p2`:
  - NU-01: `src/native.rs`, `src/worker.rs`, `src/server.rs` (`vpx_get_script` paged chunk + metadata, `vpx_read_script_page` 1–2,000 lines, new `vpx_extract_script`); tests `native::tests::*`, `tests/next_update.rs::native_worker_pages_and_exports_a_script_over_512kib_exactly` (plus worker metadata/page/export checks).
  - NU-02–NU-06, NU-14: `src/player_session.rs`, `src/window_capture.rs`, `src/runtime_receipt.rs`, `src/player_log.rs`; tests in `tests/vpmu_conversion_p2.rs` (relative path validation, early-exit diagnostics, consecutive `wait_log` cursor, `wait` step, sidecar capture geometry/format/scale, keymap example, script I/O failure summary).
  - NU-07, NU-08: `src/cli_path.rs`, vendor `path_exists`, CLI call sites, `src/source_write.rs`, `src/doctor.rs`, `src/asset_plan.rs`, `src/apply_asset.rs`, `src/apply_plan.rs`; tests `tests/next_update.rs::relative_table_paths_use_one_rule_across_cli_and_embedded_commands`, `doctor_and_script_replace_preflight_report_assets_and_output_roots`.
  - NU-09: `src/controller_profiles.rs`, `src/conversion_audit.rs`, `src/device_map.rs`, `src/worker.rs`, `src/server.rs`, `examples/controller-profiles/custom-profile.example.json`; tests `tests/next_update.rs::external_controller_profiles_and_inventory_feed_audits`.
  - NU-10: `src/script_dialect.rs`, `src/server.rs`, `src/worker.rs`; tests `tests/script_lint.rs::class_scoped_methods_do_not_collide_with_globals_or_core_scripts`, `script_lint_baseline_exclusions_and_severity_overrides_support_ci_checks`.
  - NU-11: `vendor/vpxtool/src/cli.rs`; test `tests/vpmu_conversion_p0.rs::extractvbs_requires_explicit_output_or_allow_sidecar_non_interactively`.
  - NU-12: `docs/CLI_REFERENCE.md`, `docs/TOOL_REFERENCE.md`, `docs/SCRIPT_LINT.md`, `docs/VPMU_CONVERSION_WORKFLOW.md`, `docs/HOW_TO.md`, `docs/WHAT_CAN_I_DO.md`, `docs/CAPABILITIES.md`, `CHANGELOG.md`, count updates in README/install/FAQ/troubleshooting/getting-started.
  - NU-13: `src/object_index.rs`; test `object_index::tests::rows_include_z_and_selected_startup_properties`.
- Final reviewer regression pass fixed: pre-apply script-edit/replace lint summaries (non-prefix edits), receipt planned-event/injected-diagnostics/value semantics, CLI `--capabilities` table-root parity and assemble-tree availability surfaces, no-MAC round-trip classification, self-driver symlink sidecar guard, assemble-tree tree-before-validation binding, strict `VPX_MCP_STATE` marker boundaries, and updated MCP lint description for all sixteen rules.
- Validation: `cargo fmt --all`; `cargo test --locked` (455 unit tests + all integration suites green, 6 ignored); `cargo build --locked`; `python -m pytest tests -q` (88 passed, 54 subtests); `python scripts/tool_inventory.py --server target/debug/vpx-mcp.exe` (161 tools, 150 read-only, eleven write-capable; docs reconciled); `python scripts/check_markdown_links.py` (63 files, 561 links, 94 anchors); `python tests/smoke.py --server target/debug/vpx-mcp.exe` (all sections passed, 161-tool handshake).


## White-wood build follow-ups — 2026-12-30

Source: `Transformers LE/vpx-mcp_usage_report_whitewood.md` (built with
`vpx-mcp 0.3.0-beta.1`). The report confirms the embedded `extract`/`assemble`/
`verify` loop works well and surfaces gaps around bulk authoring, capture,
environment-aware tool availability, runtime observation and script/assemble
validation. Items already closed by NU-01–NU-14 or earlier FR work are not
re-added; see the coverage notes after the table.

| ID | Report | Size | Issue | Acceptance | Status |
| --- | --- | --- | --- | --- | --- |
| WW-01 | §3.1, §5.3 | M | Embedded `capture` fails in a plain/headless shell with `Failed find a config file. not a terminal` | Non-interactive `capture` resolves player/config inputs without prompting (explicit flags or `--doctor`-discovered player/config), can generate the `-CaptureAttract` spec itself, writes the requested PNG/JPEG, and reports the missing config/player path with a remedy when it cannot run. Tests cover config discovery and a generated stub/headless invocation. | Done |
| WW-02 | §3.2, §5.4, §5.9 | M | Project tools advertise capabilities that fail late when `VPX_PROJECTS_ROOT` is unset; agents lack one environment-aware "what can I call" report | `vpx_get_write_capabilities` (or a companion capability tool) reports configured/unset roots, effective write gates and available/blocked surfaces; unavailable project tools are hidden/annotated by profile or return an actionable preflight; docs contain one environment matrix including the ungated embedded CLI. Test covers a server started with no `VPX_*` roots. | Done |
| WW-03 | §3.3 | S | Parallel MCP reads fail immediately with `Server busy; retry after an active operation completes` | Independent read calls wait for a bounded slot instead of failing on the first `try_acquire`, or return a documented retryable busy result with bounded queueing; tool descriptions note concurrency limits. A parallel-read test on the generated fixture completes without a spurious busy failure. | Done |
| WW-04 | §3.5, §5.8 | S | Sidecar `.vbs` shadowing is still easy to miss on some embedded commands | Extend the shared `script_sidecar` warning/report to the remaining table commands that can be affected (`assemble`, `romname`, `script show` and any other table-open path), while keeping existing `verify`, `importvbs`, `--script-replace apply`, `--doctor` and `vpx_table_summary` coverage. Test asserts the warning and/or `sidecar_script` field on the newly covered commands. | Done |
| WW-05 | §3.6, §5.10 | S | Extracted `images.json`/`sounds.json` retain stale absolute Windows paths; users cannot tell whether `path` matters on `assemble` | Document explicitly that extracted `path` fields are metadata and `assemble` matches files by name, or normalize/validate them on extract/assemble; stale absolute paths either round-trip unchanged or produce a stated warning. Test covers an extracted tree with an absolute `path` metadata value. | Done |
| WW-06 | §3.7, §5.10 | S | `assemble` warnings do not consistently name the source file, offending key and fix/allowed-key hint | All gamedata/schema/unknown-key warnings include the source filename, key/value and a short fix hint (for example the allowed key list); tests assert file path and hint on an unknown `gamedata.json` key. | Done |
| WW-07 | §5.1 | L | No practical bulk authoring/assemble path through reviewed MCP surfaces; building ~250 objects required ungated tree editing + `assemble` | Add a first-class bulk extracted-tree assemble/build path (`assemble --dry-run --json` in the embedded CLI plus a reviewed MCP assemble/project-build tool or validated tree input) that returns structured diffs, audits and MAC verification and respects explicit write gates/backup policy; a generated multi-object tree assembles through it without per-object plans. | Done |
| WW-08 | §5.6 | M | `assemble`/import accepts structurally invalid or semantically dubious generated objects without a preflight report | Add JSON-schema-plus-semantics validation for extracted trees: object point minima (walls/slingshots/lights/triggers), valid edge/flag/polygon shapes, kicker/timer fields, unique names, unreferenced objects and handlers without objects. Expose it in `assemble --dry-run --json`/MCP validation and test malformed fixtures without launching VPX. | Done |
| WW-09 | §3.8, §5.10 | S | `vpx_verify_table` and `vpx_get_table_info` return raw command wrappers while neighboring tools return structured objects | Return structured `verify`/table-info fields (path, valid, MAC/basis, warnings, sidecar, table identity/metadata) or add typed result fields while keeping the raw command report available for compatibility. Tests cover both shapes and error statuses. | Done |
| WW-10 | §5.10 | S | `gameitems list` output is wide and hard to query programmatically for objects without handlers | Add a structured/filterable CLI form (for example `gameitems list --json` with `--type`/name filters, or a documentable structured command) and expose a scripted "objects with no event handlers" query; tests cover filtering and stable JSON. | Done |
| WW-11 | §5.5 | S | Script dialect lint is not surfaced automatically in normal verify/assemble/replacement paths | Run the bounded lexical script lint as part of `verify --json`/`assemble`/`--script-replace` reports (or surface a prominent summary with rule IDs and `--script-lint` pointer) without executing scripts. Test asserts a known `dialect.then-bare-else` fixture is reported through the normal path. | Done |
| WW-12 | §5.5 | M | Missing static checks for common VPMU/VPX runtime failures | Add lint/audit rules for: timer objects referenced by the script or `vpmTimer`/core.vbs with no matching timer (`PulseTimer` case), `SolCallback` handler names colliding with `core.vbs` built-ins, `Sub X_Hit`/`_UnHit`/`_Slingshot`/`_Spin` handlers with no matching object (and geometry events with no handler), `UseLamps`/`UseSolenoids`/`UseVPMModSol` after `Controller.GameName`, and `Const` redefinitions after VPMU injection. Fixtures cover each rule and clean false-positive controls; `--rules` lists them. | Done |
| WW-13 | §5.7 | M | Unchanged extract → assemble changes the `.vpx` byte size with no explanation or deterministic-write option | Characterize the size difference (metadata normalization/ordering/compression), report it in round-trip diagnostics, and offer `--verify-identical`/normalized-write behavior or an explicit deterministic-equivalence report; tests assert either exact identity in the normalized mode or documented stream-level differences. | Done |
| WW-14 | §5.2 | L | No runtime observation surface for switch injection, ball/trough/lamp state and script runtime errors during play (extends AB-21 and NU player-session work) | Extend the opt-in CLI/player-session and the pending AB-21 runner with a generated/attached self-driver or documented injection hooks for switch numbers, timed runs, ball/trough/lamp state and log/runtime-error summaries, plus CLI workflow examples. Stub/static tests cover planned/observed events; real gameplay acceptance remains blocked on the external VPX host. | Done |

### Progress log — white-wood build follow-ups

- Implemented WW-01 (`vendor/vpxtool/src/config.rs`, `vendor/vpxtool/src/capture.rs`,
  `vendor/vpxtool/src/cli.rs`; `tests/capture_headless.rs`): headless `capture` resolves
  the player/config without prompting (`--vpinball`/`--vpinball-ini`/`--tables-folder`,
  then `VPX_PLAYER_EXE`, existing `vpxtool.cfg`, then auto-discovery of
  `VPinballX_BGFX64.exe`/`VPinballX64.exe`/`VPinballX.exe` beside the table/current
  dir/vpx-mcp; missing inputs return the checked paths and a remedy). Capture now writes
  the `-CaptureAttract <spec.json>` still spec itself (hidden window, explicit playfield
  output, temp cleanup, `-Ini` only when the resolved ini exists) and encodes
  JPEG/PNG/WebP/QOI from the rendered frame. Unit tests cover discovery order, explicit
  overrides, missing-player remedy and spec generation; `tests/capture_headless.rs`
  covers a generated stub player with explicit `--vpinball` and `VPX_PLAYER_EXE`.
  Verified against the real `VPinballX_BGFX64.exe` headless (6 s, no config file,
  PNG written). Docs: `docs/CLI_REFERENCE.md`; `CHANGELOG.md`.
- Implemented WW-02–WW-06, WW-08, WW-12 and WW-14 in wave 1 (`9f8e9df`):
  - WW-02/03: `src/source_write.rs`, `src/capabilities.rs`, `src/doctor.rs`, `src/server.rs`, `src/backend.rs`, `src/worker.rs`; tests `tests/whitewood_server.rs`. Environment/root/overlap/write-gate/availability report, no-root server start, actionable project preflight, bounded 30s queueing.
  - WW-04/05/06: `vendor/vpxtool/src/cli.rs`, `src/expanded_warnings.rs` (new), `src/lib.rs`, `tests/whitewood_cli.rs`; sidecar warnings on remaining table commands, path metadata docs/round-trip test, enriched unknown-key warnings with bounded/cached reads.
  - WW-08: `src/assemble_validation.rs` (new), `src/main.rs`, `tests/assemble_validation.rs`; bounded extracted-tree structural/semantic validator with `--assemble-validate`.
  - WW-12: `src/script_dialect.rs`, `tests/script_lint.rs`, `docs/SCRIPT_LINT.md`; six new lint rules (16 total), class-aware, statement-LHS comparison guards, resilient GameData read.
  - WW-14: `src/player_session.rs`, `src/player_log.rs`, `src/runtime_receipt.rs`, `tests/vpmu_conversion_p2.rs`; self-driver working-copy sidecars, planned switch steps, runtime errors, `VPX_MCP_STATE` state observations and receipt validation.
- Implemented WW-07, WW-09, WW-10, WW-11 and WW-13 in wave 2:
  - WW-07: `vendor/vpxtool/src/cli.rs`, `src/main.rs`, `src/assemble_validation.rs`, `src/server.rs`, `tests/whitewood_assemble.rs`; `assemble --dry-run [--json]` and reviewed MCP `vpx_apply_assemble_tree` with staged MAC verification/publish; tool count 161/150/eleven write-capable.
  - WW-09/11: `src/structured_table.rs`, `src/worker.rs`, `src/server.rs`, `src/script_replace.rs`, `src/script_edit.rs`, `tests/whitewood_structured.rs`; structured verify/table-info MCP results, bounded `script_lint` summary and automatic lint warnings/applied summaries.
  - WW-10/13: `src/gameitems_report.rs`, `src/roundtrip.rs`, `src/main.rs`, `tests/whitewood_reports.rs`; `--list-game-items` structured/filterable JSON and `--verify-roundtrip`/`--verify-identical` deterministic normalization report.
- Reviewer regression pass fixed: receipt self-driver/injected-diagnostics contradiction, project-root overlap and asset-surface root consistency reporting, GameData-resilient lint reads, script-rule comparison false positives, switch scenario budget, explicit self-driver injection wording and sidecar preservation, disabled-trigger validation, expanded-warning allowed-key/cache bounds, remaining sidecar warning coverage/order, capture env-removal and ini wording; regression tests added in `tests/whitewood_review.rs`, `tests/vpmu_conversion_p2.rs`, `tests/assemble_validation.rs`, `tests/capture_headless.rs` and `tests/whitewood_cli.rs`.

### Already covered — not re-added

- **Write-gate and embedded-CLI wording (§3.4, §5.9):** FR-09 already lists all
  four write variables, their enforcing surface and that the embedded VPXTool
  passthrough is ungated in `--help`, `--capabilities --json` (including
  `embedded_vpxtool_ungated`) and `docs/CLI_REFERENCE.md`; the report binary
  predates that wording.
- **Sidecar shadowing on verify/import/replace/doctor/table summary (§3.5,
  §5.8):** FR-07 and NU-11 cover those paths plus `extractvbs` non-interactive
  refusal. Only the remaining embedded-command coverage is WW-04.
- **`extractvbs` sidecar default safety (§3.1/§5.8):** NU-11 refuses a
  non-interactive default sidecar write unless an explicit output path or
  `--allow-sidecar` is given.
- **Player-session docs, paths, wait steps, capture geometry, key map and early
  exit diagnostics (§5.2):** NU-02–NU-06, NU-12 and NU-14 implemented these;
  the still-missing runtime self-driver/state observation is WW-14 / AB-21.
- **`vpx_audit_script_dialect` availability and `then-bare-else` detection
  (§5.5):** the tool already caught the reported warning; automatic surfacing
  and new rules are WW-11/WW-12.
- **External runtime runner (AB-21):** already listed as blocked on a disposable
  Windows host in `ROADMAP-STATUS.md`; WW-14 adds the state-injection and
  self-driver contract details without duplicating the host requirement.
