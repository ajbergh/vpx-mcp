# Next-update roadmap

Source reports:
- `vpx-mcp-next-update-report.md` (2026-12-29) — NU-01–NU-14, implemented below.
- `Transformers LE/vpx-mcp_usage_report_whitewood.md` (2026-12-30) — white-wood build follow-ups WW-01–WW-14, added below; already-covered observations are recorded so they are not re-added.
- `Transformers LE/vpx-mcp_findings_whitewood_0.2.md` (2026-12-30) — white-wood 0.2 functional ramps/inserts pass WF-01–WF-11, added below; related WW/NU/AB observations are recorded so they are not re-added.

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

## White-wood 0.2 functional ramps/inserts follow-ups — 2026-12-30

Source: `Transformers LE/vpx-mcp_findings_whitewood_0.2.md` (field pass adding
functional collidable ramps, ramp opto switches and inserts to
`Transformers_MTMTE_LE_WhiteWood_0.2` with `vpx-mcp 0.3.0-beta.1` and the
WW-01 headless-capture fix). The findings are distinct gaps left after
WW-01–WW-14; related observations already covered by WW/NU/AB work are recorded
below and not re-added as new items.

| ID | Report | Size | Issue | Acceptance | Status |
| --- | --- | --- | --- | --- | --- |
| WF-01 | WF-01 | M | `capture` frames the full desktop/window at the user's display size (for example a 3440×1440 frame with a tiny letterboxed playfield, 898×376 after `--max-width`) instead of a usable playfield crop; no viewport, display-size, crop or startup-wait options. | Generated capture specs default to a playfield/portrait viewport or crop uniform black borders after decode; explicit `--view` (`desktop`, `cabinet` or `system`), `--width`/`--height`, `--crop` and `--startup-wait` are validated, forwarded to the spec/report and covered by stub-player/spec tests that assert useful playfield dimensions; capture reports geometry and docs describe the defaults. | Done |
| WF-02 | WF-02 | L | `assemble`/`verify` have no physics or spatial preflight: collidable ramps crossing bumpers, flippers, targets or walls; smooth wall spline overshoot; narrow gaps below `BallSize`; zero-thickness collinear lane walls; and trigger `hit_height` below elevated ramp balls all pass as `mac=valid` and only fail as stuck balls in VPX. | Add a bounded static geometry preflight surfaced through `assemble --dry-run` validation, `--assemble-validate`, `verify`/structured verify and reviewed MCP validation. Using the table's `BallSize` and stored geometry, report stable findings for ramp/wall collider interference (ramp polylines inflated by ramp width plus ball radius), wall/ramp endpoint `smooth`/spline deviation or self-intersection, free gaps below `BallSize`, duplicate/degenerate two-point or lane-collinear zero-thickness walls, and triggers whose `hit_height` is below a nearby ramp surface plus ball radius. Deterministic generated fixtures include each defect and clean false-positive controls; docs state this is static geometry analysis, not physics simulation. | Done |
| WF-03 | WF-03 | M | `verify`/`assemble` do not catch VBScript compile errors; a generated script with a duplicate local `Dim` assembled and only reported `Compile error on line …: Name redefined` in `vpinball.log` after launching VPX. | Add a bounded non-executing VBScript syntax/compile preflight covering at least duplicate local declarations (the existing `script.duplicate-declaration` rule must be surfaced here too), missing `End Sub`/`End Function`/`End If`/`End Select`/`End With`, malformed statements or block nesting and detectable `Option Explicit` undeclared names. Findings with rule ID, line and column appear in `verify --json`, assemble validation/dry-run reports, `vpx_verify_table`/audit and script-replace/edit summaries, with findings exit code 3 where applicable; tests cover valid scripts, duplicate `Dim`, missing block terminators, malformed statements and scripts that do not execute. | Done |
| WF-04 | WF-04 | L | No deterministic gameplay test surface: NVRAM credits/Start state is not reported or reset, testing needs hand-written self-drivers/ball placement/log scraping, and a zero-velocity stuck ball is only visible in handwritten logs. | Extend the opt-in WW-14 player-session/runtime contract with a deterministic NVRAM fixture (restore or seed a named snapshot before launch, or explicitly report credit/start state when unavailable), built-in observation summaries from self-driver `VPX_MCP_STATE` markers for switch, coil, lamp, ball and trough state, runtime errors and stuck-ball detection (`ball count > 0` with no ball movement for N ms). Reports and receipts carry bounded fixture/observation fields with path-safety and validation tests; static/stub parsing and lifecycle tests cover each summary, while real VPX-host execution remains blocked on the external host per AB-21. | Done |
| WF-05 | WF-05 | M | `capture` is attract-mode still only: no option to capture after N seconds or after scripted input, and no documentation of the generated spec location/format or progress events. | Add bounded timing controls (`--wait-seconds`/`--after-seconds`) so a capture can be taken after a requested delay, emitting structured progress events and reporting the effective timing/spec path; tests cover option validation, timeout behavior, request/spec planning and progress reporting. `--during-play` fails closed because embedded capture remains attract-mode only (runtime during-play capture is unsupported; use player-session for play-time captures). Viewport controls are covered by WF-01 and output-path controls by WF-11. | Done (runtime during-play capture unsupported and fail-closed) |
| WF-06 | WF-06 | M | No spatial/collider inspection query: `vpx_list_game_items`/`vpx_find_game_items` lack coordinate-distance queries, so finding a collider trapping a ball at `(637,1858)` required a separate JSON geometry scanner. | Add read-only spatial query support (for example `vpx_query_nearby_objects(path, x, y, radius)` and `vpx_report_collisions(path, ball_size)`) returning object type, name, distance, closest segment/vertex, stored collidability and height, with radius/coordinate validation and bounded output. Provide CLI parity or clearly documented equivalent surfaces, deterministic fixture tests for nearest colliders across walls/ramps/flippers/targets/bumpers/triggers, and reconcile tool counts/docs if new MCP tools are added. | Done |
| WF-07 | WF-07 | S | Running `cargo test --manifest-path vendor/vpxtool/Cargo.toml` creates untracked `vendor/vpxtool/target/` and `vendor/vpxtool/Cargo.lock`, polluting the worktree. | Ignore `vendor/vpxtool/target/` and `vendor/vpxtool/Cargo.lock` in `.gitignore` or include the vendored crate in the root workspace so it shares the root target directory and lockfile. Verify that running the vendored crate tests leaves `git status --short` clean and document the chosen layout. | Done |
| WF-08 | WF-08 | M | Gameplay `-Play`/player-session launches a visible VPX window that steals desktop focus; there is no hidden/offscreen background play mode, and key injection needs foreground focus. | Add a background gameplay mode for player-session/CLI (and MCP if a surface is added) that launches `-Play` hidden or offscreen with isolated preferences/ini and a self-driver instead of foreground key injection, collecting logs, runtime errors and optional frames. Validate on Windows whether hidden-window or offscreen SDL/BGFX play still advances physics and renders; if unsupported, fail closed with an actionable diagnostic and document the separate-desktop/session approach. Tests cover request validation, command construction and stub process lifecycle without assuming display-specific behavior. | Done |
| WF-09 | WF-09 | L | No isolated parallel worker pool: concurrent VPX runs share NVRAM, `vpinball.log`/preferences, window focus, audio and GPU resources. | Add an isolated worker-pool runner with bounded `--jobs N`, per-job work directory/table copy, per-job `-PrefPath`/ini, NVRAM snapshot restore or private PinMAME folder, unique logs, per-run timeouts and process cleanup, plus a combined report of exit codes, findings, traces and captures. Stub-worker tests exercise parallel execution, isolation paths, partial failures, cancellation and cleanup; docs state remaining shared GPU/audio constraints. | Done |
| WF-10 | WF-10 | L | No declarative ball-shot/physics assertion DSL: every functional-ramp test requires a hand-patched temporary script with timers, kickers, switch pulses, ball-position logging and manual log inspection. | Extend the runtime request schema with declarative bounded steps and assertions such as `ball_inject {x,y,vx,vy,vz}`, `switch_pulse {n,ms}`, `key_down`/`key_up`, `wait {ms}`, optional `capture`, `expect_switch {n,min_hits}`, `expect_coil {n}`, `expect_ball` (region, drained or not stuck) and `stuck_ball {ms}`. Return a bounded timeline/trace (ball positions, switch/coil/lamp transitions) plus pass/fail findings without editing the source table; validation and stub/static tests cover every step/assertion, failure paths and report/receipt serialization. | Done |
| WF-11 | WF-11 | M | `capture` always writes `<table dir>/media/table.<ext>` regardless of the `.vpx` filename, so two tables in one folder (such as WhiteWood 0.1 and 0.2) or a batch capture overwrite each other's image silently. | Add `--out <path>` and a table-specific default path/subfolder (for example `media/<vpx-stem>.<ext>`) while retaining an explicit legacy `media/table.<ext>` compatibility option; batch capture detects duplicate resolved output paths and refuses or warns instead of overwriting. Tests cover same-folder multi-table captures, explicit paths, legacy compatibility, batch duplicate refusal/warning and docs note the vpinfe compatibility trade-off. | Done |

### Progress log — white-wood 0.2 functional ramps/inserts follow-ups

- Roadmap created from `vpx-mcp_findings_whitewood_0.2.md` on 2026-12-30; all WF-01–WF-11 items are open and unclaimed.
- Implemented WF-01–WF-11 on `feat/whitewood-0-2-followups` in reviewed commits:
  - WF-01/WF-05/WF-11: `vendor/vpxtool/src/capture.rs`, `vendor/vpxtool/src/cli.rs`, `tests/capture_headless.rs`; portrait viewport defaults/crop (`--view`, `--width`, `--height`, `--crop`/`--no-crop`), `--wait-seconds`/`--after-seconds`/`--startup-wait`, fail-closed `--during-play` (attract-mode capture only; runtime during-play still unsupported), structured `VPXCAPTURE` progress/geometry events, table-specific `media/<vpx-stem>.<ext>` default, `--out`, `--legacy-media-name`, batch duplicate-output refusal.
  - WF-02/WF-03/WF-06: `src/geometry_preflight.rs`, `src/script_dialect.rs`, `src/structured_table.rs`, `src/assemble_validation.rs`, `src/spatial_query.rs`, `src/server.rs`, `src/main.rs`; static geometry preflight (ramp collider interference, endpoint smooth/spline/self-intersection, narrow gaps, degenerate/duplicate/collinear walls, trigger height below ramps) surfaced through `--assemble-validate`, `assemble --dry-run`, structured verify `geometry_preflight` and reviewed assemble-tree validation; VBScript compile/syntax preflight (20 rules) with line/column in lint/verify/dry-run/replace/edit; read-only MCP tools `vpx_query_nearby_objects`, `vpx_report_collisions` and CLI `--query-nearby-objects`/`--report-collisions` (tool count 161→163, 152 read-only).
  - WF-04/WF-08/WF-09/WF-10: `src/player_session.rs`, `src/player_log.rs`, `src/runtime_receipt.rs`, `src/runtime_pool.rs`, `tests/runtime_wf04.rs`, `tests/runtime_wf09.rs`, `tests/runtime_wf10.rs`; deterministic `nvram_fixture`, observation/stuck-ball summaries, `background` hidden/offscreen mode with isolated prefs/ini and self-driver, declarative ball/switch/expect/stuck/capture steps with bounded timeline/findings, and `--runtime-pool` isolated parallel workers.
  - WF-07: `.gitignore`, `internal/DEVELOPMENT.md`; vendor `target/` and `Cargo.lock` ignored and documented.
  - Docs: `docs/CLI_REFERENCE.md`, `docs/TOOL_REFERENCE.md`, `docs/CAPABILITIES.md`, `docs/SCRIPT_LINT.md`, `docs/HOW_TO.md`, count updates in README/GETTING_STARTED/TROUBLESHOOTING/FAQ/BETA_INSTALL/DEVELOPMENT, `CHANGELOG.md`.
- Post-review fixes: capture viewport limit 8192 with derived-dimension validation, live player progress, skip/error terminal events, timeout-frame salvage (`captured-after-hang`) and default timeout reconciliation; VBScript inline colon blocks/omitted arguments/external-loader suppression and qualified `Const BallSize`; Windows-path gameitem expansion in `validate_vpx`; runtime background hidden-mode fail-closed window hiding and hidden-aware lookup, declarative timer/kicker attachment, switch-pulse overflow release, `CreateBall` fallback and stale-position split, fail-closed NVRAM fixture preparation; script loader detection from tokens rather than comments/strings and whitespace-tolerant qualified `Const BallSize`; docs duplicate row removed, integration test counts corrected, and standalone vendor-crate verification recorded.
- Post-review OI-01–OI-41 fixes: capture target/parent-chain and symlink/dangling-link validation, atomic temp-sibling output replacement, process-tree timeout kill, canonical duplicate-output alias detection, and fail-closed `--during-play`; stricter geometry containment/Z-overlap and spatial CLI exit codes; structured root `verify`/`--verify-table` with `script_lint`/`geometry_preflight`, `--json`/`--verbose`/`-v`/`--help`/`--` handling and `0/3/4/2` exits; compile-preflight numeric literals/Long suffixes, contextual keywords, named `:=` args, BOM, Unicode character columns, ReDim/property-accessor duplicate rules, 200-finding cap with `findings_truncated` and real rule IDs in `rules_not_run`; assemble compile findings promoted to `error` (not bypassable by `allow_warnings`) with geometry rules/notes/truncation propagation; CLI plan `script_lint` accepted by `vpx_validate_change_plan`; runtime rolling 64-marker tail/truncation, confined capture step ids/outs, atomic NVRAM fixture restore with observed/unavailable credit-start evidence, background non-Windows fail-closed and Windows hidden-aware startup backed by `stop.max_seconds`, timestamped stuck-ball evidence, aligned scenario deadlines, validation-vs-execution exits, and bounded driver ball/switch (including release `false` and invariant decimals) markers; pool raw `jobs[].exe` launch contract, private `[Standalone] PinMAMEPath` PinMAME folder, placeholders/out-root-relative snapshots, `--help` schema, `2`/`4` exits and fail-closed `pinmame_dir` copy. **Note:** embedded `capture --during-play` is still unsupported and fails closed rather than reporting planned metadata (use player-session for play-time captures). Docs reconciled on `fix/oi-docs`: `docs/CLI_REFERENCE.md`, `docs/SCRIPT_LINT.md`, `docs/CAPABILITIES.md`, `docs/TOOL_REFERENCE.md`, `docs/HOW_TO.md`, `docs/VPMU_CONVERSION_WORKFLOW.md`, `CHANGELOG.md`, `internal/NEXT_UPDATE_ROADMAP.md`.
- Validation: `cargo check --quiet`; `cargo test --quiet` (all unit/integration suites green, including capture_headless 21, geometry_preflight 11, script_compile 10, assemble_validation 11, spatial_query 5, runtime_wf04 7, runtime_wf09 6, runtime_wf10 5); `python -m pytest tests -q` (88 passed, 54 subtests); `python scripts/tool_inventory.py --server target/debug/vpx-mcp.exe --repo .` (163 tools, 152 read-only, eleven write-capable, docs reconciled); `python scripts/check_markdown_links.py` (63 files, 561 links, 94 anchors); `python tests/smoke.py --server target/debug/vpx-mcp.exe` (all sections, 163-tool handshake); `cargo test --manifest-path vendor/vpxtool/Cargo.toml --quiet` (224 passed; standalone vendored crate builds with its own ignored target/Cargo.lock, fixed a stale offset assertion in `gamedata_resilience`), followed by `git status --short` clean (both generated paths ignored by `.gitignore`).

### Already covered or related — not re-added

- **Headless capture discovery and basic PNG output (WF-01/WF-11 context):**
  WW-01 already resolved non-interactive player/config discovery and generated
  spec execution; this report confirms it worked in real use. WF-01 adds
  framing/viewport controls and WF-11 adds collision-safe output paths.
- **Capture runtime geometry and options (WF-01/WF-05 context):**
  NU-05 and WW-14 provide player-session window capture geometry and
  format/scale options; WF-01/WF-05 target embedded `capture` defaults,
  framing/delay controls and play-time capture.
- **Script lint and structured verify (WF-03 context):**
  WW-11/WW-12 already surface a bounded `script_lint` summary in
  `vpx_verify_table` and script replacement and include
  `script.duplicate-declaration`; WF-03 adds compile/syntax validation
  (block balancing, malformed statements and detectable `Option Explicit`
  checks) through normal verify/assemble paths.
- **Runtime observation and self-driver hooks (WF-04/WF-10 context):**
  WW-14 added planned switch steps, `self_driver`/`self_driver_file`,
  `runtime_errors`, `VPX_MCP_STATE` observations, NVRAM before/after hashing
  and receipt validation. WF-04 adds deterministic NVRAM fixtures,
  ball/trough/stuck-ball observation and start-state reporting; WF-10 adds a
  declarative ball-shot/assertion DSL on top.
- **Structure validation (WF-02 context):** WW-08 validates extracted-tree
  schemas and object semantics; WF-02 adds static physics/spatial geometry
  checks.
- **`Server busy` under batched MCP reads (not re-filed):** the report saw
  this again on the older binary; WW-03 already added bounded 30-second
  slots and parallel-read coverage on current `main`. No new item is added
  unless a fresh field run reproduces it.
- **External runtime host (WF-08/WF-09/WF-10 context):** AB-21 remains
  blocked on a disposable Windows VPX host in `ROADMAP-STATUS.md`; these
  items specify the background runner, isolated worker pool and declarative
  test contract needed when that host is available, without duplicating the
  host requirement.
