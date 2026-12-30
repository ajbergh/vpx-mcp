# Deep Review Fixes Progress (`fix/deep-review-main`)

Base branch: `main` (`40b6317`)
Tracking branch: `fix/deep-review-main`

## Checklist

| # | Severity | Area | Status | Notes |
|---|---|---|---|---|
| 1 | High | `src/vpw_parts.rs`, `src/vpw_resources.rs` — path traversal / root confinement | Done | `vpw_parts::rooted` now rejects `\` and delegates to `asset_plan::resolve_file`; `vpw_resources::read_variant` rejects `\` and resolves via `asset_plan::resolve_file`. |
| 2 | High | `apply_batch.rs`, `apply_table.rs`, `apply_property.rs`, `apply_item.rs`, `apply_asset_create.rs`, `item_remove.rs`, `asset_remove.rs` — `open_stream` vs `create_stream` | Done | Replaced `open_stream(...)?.write_all(...)` with `create_stream(...)?.write_all(...)` across all 7 writers so streams are replaced/truncated cleanly. |
| 3 | High | `src/runtime_control.rs` — accepted `fail` ignored & duplicate checklist items allowed | Done | `validate()` rejects duplicate checklist items; `evaluate()` pushes `checklist_failure_observed` whenever any accepted observation has `state == "fail"`. Added unit test `duplicate_and_failed_checklist_entries_cannot_verify`. |
| 4 | High | `src/cinemagi.rs` — `lint_host` one-line `Sub`/`End Sub`, mid-line `: Rem`, modifiers | Done | Replaced `clean_line` with `split_statements` splitting on `:` outside strings/comments and stripping statement-leading `Rem`; handled `default`/`static` modifiers and per-statement `End Sub`/`End Function`. Added unit test `one_line_sub_and_midline_rem_are_handled`. |
| 5 | Medium | `src/photocraft.rs` — `run_recipe` input confinement | Done | Resolves `recipe.input` via `asset_plan::resolve_file` and verifies canonical `file.starts_with(&root) && file.is_file()`. |
| 6 | Medium | `src/photocraft.rs` — unbounded `fs::read` on oversized output & unbounded `wait()` on drop | Done | `inspect_output` returns early on empty/oversized files before `fs::read`; `StdioEngine::drop` bounds child wait to 2s with `try_wait`. |
| 7 | Medium | `src/blender_jobs.rs` — unbounded `fs::read` before `MAX_MESH_BYTES` check | Done | `inspect_output` checks `fs::metadata(mesh_path)` length and returns early before `fs::read` / `mesh_asset::load`. |
| 8 | Medium | `src/vpw_resources.rs` — `dependencies` scans comments/strings/substrings | Done | Rewrote `dependencies()` to tokenize via `script_analysis::scan_statements`. |
| 9 | Medium | `src/vpw_resources.rs` — `inspect` reads full `.vpx` into RAM for SHA-256 | Done | Switched to streaming `change_plan::fingerprint(path)`. |
| 10 | Medium | `src/layout_check.rs` — `polygons_overlap` checks only vertex `[0]` | Done | Checks all vertices of both polygons for containment. |
| 11 | Low | `src/cinemagi.rs` — `deep_colour_low_trim` fires on tinted bakes | Done | Guarded advisory on `lamp.bake == Bake::White`. Added unit test `deep_colour_advisory_skips_tinted_bakes`. |
| 12 | Low | `src/source_write.rs` — `SourceLock` stale-lock error clarity | Done | Updated error context to explain stale PID locks left by crashed/killed workers. |
| 13 | Low | `src/evidence.rs` — `Homography::apply` division by `w ≈ 0` | Done | `apply()` returns `[NaN, NaN]` when `!w.is_finite() || w.abs() < 1e-12`; `register()` requires finite residuals for `within_tolerance`; `scale_report()` reports `degenerate_correspondences` instead of propagating non-finite scale. |
| 14 | Low | `src/repair.rs` — `layout_check::analyse` error mapped to empty signature | Done | Tracks `analysis_ok` explicitly and treats `Some(Err(_))` as not improved. |

## Verification Log

- Branch: `fix/deep-review-main` created from `main` (`40b6317`).
- `cargo test --locked --quiet`: **327 passed; 0 failed; 6 ignored** (unit tests, +3 new tests) and all integration test suites passed.
