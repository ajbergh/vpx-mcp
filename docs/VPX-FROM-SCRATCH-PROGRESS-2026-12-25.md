# From-scratch roadmap progress · 25 December 2026

Companion record for [VPX-FROM-SCRATCH-2026-12-24.md](VPX-FROM-SCRATCH-2026-12-24.md)
and [its Codex prompts](VPX-FROM-SCRATCH-2026-12-24-CODEX.md). This report lists what
actually merged, the evidence that backs it, and exactly what is still missing. It
does not claim runtime or gameplay certification anywhere.

## Merged implementation PRs

| Phase | PR | Squash commit | State |
|---|---|---|---|
| 01 · Capability baseline | [#45](https://github.com/ajbergh/vpx-mcp/pull/45) | `c4526c9` | Accepted |
| 02 · Known-good runtime control | [#46](https://github.com/ajbergh/vpx-mcp/pull/46) | `193196e` | Accepted for the static gate; runtime evidence pending |
| 03 · VPW starter and blank compiler | [#47](https://github.com/ajbergh/vpx-mcp/pull/47) | `a6600ed` | Accepted; real VPW staging pending |
| 04 · Playable strip with nFozzy and Fleep | [#49](https://github.com/ajbergh/vpx-mcp/pull/49) | `18b5415` | Accepted for generation; runtime pending |
| 06 · Evidence intake | [#48](https://github.com/ajbergh/vpx-mcp/pull/48) | `e89d56e` | Accepted; catalog ranking deferred to 09 |
| 07 · Layout and clearance | [#50](https://github.com/ajbergh/vpx-mcp/pull/50) | `9af8a51` | Accepted for the static geometry gate |
| 05 · Runtime receipts | [#51](https://github.com/ajbergh/vpx-mcp/pull/51) | see main | Accepted for the importer; no real session recorded |

## What each phase added

- **01** `--vpin-differential` compares VPin 0.42.0 with the embedded VPXTool
  0.40.6 / VPin 0.43.1 expansion of one table field by field. On a generated 1080
  fixture (gate, kicker, wall with drag points, material, collection, inert sound,
  two-line script) it reports `identical`, zero field mismatches, identical script
  digests and `mac_valid: true`. `--vpw-resources-doctor` inventories local VPW
  resources read-only and classifies `basic`, `reference`, `incompatible` and
  `unknown` by content markers as well as filename. `scripts/tool_inventory.py`
  reconciles the published counts with the live `tools/list`: 144 tools, 134
  read-only, 10 write-capable (README and CAPABILITIES were corrected from 137).
  `vpx_table_summary` now exposes `format_version_number` and
  `format_version_supported`.
- **02** `--runtime-control` binds a retrieved candidate and the manual checklist
  for RC-05/06/09/17/19 to exact digests: mismatched downloads, unlisted checksums
  and recorded failing digests are `rejected`; automation and author observations
  never satisfy a manual item; a recorded boot failure is preserved as a
  regression.
- **03** `--design-compile` compiles `design/machine.json`
  (`schemas/design-machine-v1.schema.json`) into a fresh run directory with a
  1072 or 1080 bootstrap, an ownership manifest, no-clobber publication and a
  valid MAC after reopening. `vpw-basic` (default) and `vpw-modules` stage the
  local variant privately or report the missing resource with the setup link;
  they never fall back to `blank`. Ownership conflicts, changed designs and
  non-empty destinations stop regeneration.
- **04** Typed strip devices (flippers, plunger, one-way gate, trigger, release
  and drain kickers, one scoring target, rubber, walls), slope and glass heights,
  named collections and a standalone script that separates the ball lifecycle,
  scoring and input handlers. The compiler audits duplicate handlers, unknown
  object handlers, stale demonstration names and missing handlers. A staged donor
  script stays in front as the physics and sound module host.
- **05** `--runtime-receipt` compares a scenario (input and observation steps with
  deadlines, candidate, effective script, player profile) with a receipt and
  reports `stale_candidate`, `stale_script`, `crash_observed`, `timeout`,
  `missing_observation` and `observation_after_deadline`. `diagnostic_replay`
  records an injected session separately and never certifies the candidate.
- **06** `--evidence-check` validates source records and one planar registration:
  homography fit, per-landmark residuals against the 2 VPU tolerance, scale
  against the 1-1/16 inch ball (about 47.06 VPU per inch), swapped-landmark
  detection (held-out residual and leave-one-out refit), ambiguous switches and a
  measurement request for every critical unknown.
- **07** `--layout-check` builds collision shapes with elevation ranges, measures
  the surface-to-surface gap against the 50 VPU ball, reports narrow lanes,
  overlaps, crossings at separate elevations, reversed gates, invalid pivots and a
  disconnected shot path, and writes an SVG overlay with a ball-scale grid and
  highlighted offenders.

## Test evidence observed locally (Windows)

- `cargo fmt --all -- --check` clean for every phase.
- `cargo test --locked`: 279 unit tests plus the integration suites
  (`baseline` 3, `vpw_doctor` 3, `runtime_control` 5, `design_compile` 10,
  `evidence_intake` 6, `layout_check` 4, `runtime_receipt` 4, `differential` 1,
  `compatibility_scan` 2) passed; 8 long-running tests remain `#[ignore]`d as
  before.
- `python -m unittest discover -s tests -p 'test_*.py'` passed.
- Phase 01 additionally ran the release smoke suites locally: `tests/smoke.py`
  (144 tools), `tests/table_release_smoke.py` and `tests/editor_import_smoke.py`.
  Later phases rely on CI for the release build and smoke rehearsal.
- Every implementation PR ran the full CI workflow (actionlint, Python unit tests,
  fmt, check, test, release build, tool inventory, protocol smoke, companion
  pipelines, table review, editor import, dry-run release, compatibility
  comparison) and was squash-merged only after it reported success.
- Measured throughput printed by the tests: a 400-item strip compiles within the
  60 s bound and a 250 KiB synthetic script is audited within the 5 s bound; the
  exact millisecond values are printed by `cargo test -- --nocapture`.

## Precise blockers

- **Licensed VPW Example & Resource Table package**: absent. `vpw-basic` and
  `vpw-modules` are validated only against synthetic fixtures; the real nFozzy
  physics and Fleep mechanical sound modules were never inspected, wired or
  exercised. `--vpw-resources-doctor` reports the missing package and the setup
  link.
- **Player launch**: no VPinball build was launched. Two installations exist on
  the workstation (`D:\visual pinball\VPinballX64.exe`,
  `D:\VPinballX-10.9.0\VPinballX_BGFX64.exe`) but their build number is
  unverified against the Lab checklist target (10.9 build 7328), and no approved
  disposable worker session was used. No boot, launch, flipper, drain or
  second-ball observation exists.
- **VPX Editor MCP** (`jsm174/vpx-editor`): not installed, so no editor-session
  attempt against a disposable copy was possible.
- **Downloaded Engineering Lab candidate**: the local `vpx-example-table` checkout
  contains release metadata only (`table-release.json`, notes template), so there
  was no packaged candidate to retrieve and validate.
- **Independent human tester**: none, so RC-19 manual playtest sign-off and the
  Lab checklist remain pending. Automation never fills that gap.
- **External art and media tools**: Blender, PhotoCraft, OpenCV, Docling, FFmpeg
  and the pinball-parts library were not used; only their numeric output would be
  normalized, and no such tool is claimed to be installed.

## Not implemented yet (phases 08 to 12)

- **08 · Controller adapter**: hardware schema, private PinMAME probe, standalone
  mock and first VPM template are not written. Depends on the driver and runtime
  evidence above.
- **09 · VPW component reuse and Blender**: catalog index, alias resolution,
  component ranking by manufacturer/platform/era/BOM aliases/geometry, part
  placement, plastic extrusion, wire sweep and the mesh validator are not written.
  The catalog ranking deferred from phase 06 belongs here.
- **10 · Automated repair**: the coordinator with versioned stage inputs,
  allowlist of editable fields, three-repair budget and rollback is not written.
- **11 · Art and optimization**: PhotoCraft recipes, materials, POV, optional
  lightmap export, texture budgets and the listening checklist are not written.
- **12 · Blind pilot and release**: no second unseen input pack was run, and no
  release report or rollback rehearsal exists.

These phases are pending rather than proven impossible: their static parts can be
implemented against generated fixtures, but their acceptance evidence (player
sessions, licensed resources, independent review) is unavailable here.
