# Next-update roadmap

Source report: `vpx-mcp-next-update-report.md` (2026-12-29). This roadmap records
every valid issue from that report, its acceptance criteria and the planned
diagnostics. All items are implemented and tested before the roadmap is marked
complete; no item is closed by documentation alone when a code change is
required.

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
- Validation: `cargo fmt --all`; `cargo test --locked` (all binaries and integration suites green, 443 unit + 160+ integration tests with 6 ignored); `python -m pytest tests -q` (88 passed, 54 subtests); `cargo build --locked`; `python scripts/tool_inventory.py --server target/debug/vpx-mcp.exe` (160 tools, 150 read-only, ten write-capable; docs reconciled); `python scripts/check_markdown_links.py` (62 files, 561 links, 94 anchors); `python tests/smoke.py --server target/debug/vpx-mcp.exe` (all sections passed, 160-tool handshake).
