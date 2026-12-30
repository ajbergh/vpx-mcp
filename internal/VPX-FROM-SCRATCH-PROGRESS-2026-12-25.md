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
| 03 · VPW starter and blank compiler | [#47](https://github.com/ajbergh/vpx-mcp/pull/47) | `a6600ed` | Accepted; real VPW staging validated |
| 04 · Playable strip with nFozzy and Fleep | [#49](https://github.com/ajbergh/vpx-mcp/pull/49) | `18b5415` | Accepted for generation; runtime pending |
| 06 · Evidence intake | [#48](https://github.com/ajbergh/vpx-mcp/pull/48) | `e89d56e` | Accepted; catalog ranking delivered in 09 |
| 07 · Layout and clearance | [#50](https://github.com/ajbergh/vpx-mcp/pull/50) | `9af8a51` | Accepted for the static geometry gate |
| 05 · Runtime receipts | [#51](https://github.com/ajbergh/vpx-mcp/pull/51) | `2829ebf` | Accepted for the importer; no real session recorded |
| Defect review of 01–07 | [#54](https://github.com/ajbergh/vpx-mcp/pull/54) | `fe47bf8` | Fixed clearance distance, strip roles/globals/audit scope, receipt missing inputs |
| 04 follow-up · donor lifecycle hook | [#55](https://github.com/ajbergh/vpx-mcp/pull/55) | `fd275d1` | Real VPW Basic strip compiles; no player run |
| 09 · VPW component reuse (non-Blender) | [#56](https://github.com/ajbergh/vpx-mcp/pull/56) | `681486e` | Accepted for the catalog/validation/placement gate |
| 08 · Controller adapter (static gate) | [#57](https://github.com/ajbergh/vpx-mcp/pull/57) | `2cb73d0` | Accepted for manifest checks and mock trace; probe/player pending |
| 10 · Automated repair (static gate) | [#58](https://github.com/ajbergh/vpx-mcp/pull/58) | `00f4b64` | Accepted for the design-field coordinator; runtime repair pending |
| Player support policy | [#60](https://github.com/ajbergh/vpx-mcp/pull/60) | `ff21390` | 10.9 build 7328 minimum, newer builds accepted; `controller.vbs` resolved from the player scripts folder |
| 05 evidence record | [#61](https://github.com/ajbergh/vpx-mcp/pull/61) | `19a3276` | First real player session recorded with its limits; key codes, focus and strip defects documented |
| 04 runtime fixes | [#62](https://github.com/ajbergh/vpx-mcp/pull/62) | `eaed62a` | Nominal plunger strength, release kicker off after its kick, ball release must sit above the plunger |
| 09 Blender jobs | [#64](https://github.com/ajbergh/vpx-mcp/pull/64) | `cec9818` | Typed background Blender jobs (`plastic_extrusion`, `wire_sweep`) with asset receipts; `sandraschi/blender-mcp` pinned and verified |
| 09 Blender proxy and UV checks | [#65](https://github.com/ajbergh/vpx-mcp/pull/65) | `854e852` | `neutral_proxy` job kind, UV seam and degenerate-texture checks in the receipt |
| 11 PhotoCraft recipes | [#66](https://github.com/ajbergh/vpx-mcp/pull/66) | `55e894e` | `--photocraft-recipe` drives `photocraft-cli mcp --headless` for headless playfield and reference photo editing |
| 11 CinemaGI lighting plans | [#68](https://github.com/ajbergh/vpx-mcp/pull/68) | `11bb08e` | `--cinemagi-plan` generates the deterministic `GcBindAll` block and audits a baked-light plan and its host script against the CinemaGI runtime |
| Visual Pinball 10.9 reference | [#70](https://github.com/ajbergh/vpx-mcp/pull/70) | `7912237` | `docs/vpinball/` knowledge base from the upstream docs at a pinned commit, served by the read-only `vpx_read_vpinball_reference` tool (145 tools) |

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
- **04 runtime findings** the first real sessions showed that the generated strip
  is loadable but not playable: `speed_pull`/`speed_fire` were written as `0.5`
  instead of vpinball's `5.0`/`80.0`, the release kicker recaptured the ball after
  the kick, and the example design released the ball below the plunger.
  [#62](https://github.com/ajbergh/vpx-mcp/pull/62) fixes all three (nominal
  plunger strengths, kicker switched off after the kick, and a design whose ball
  release is not above the plunger is refused). Still open: the shooter lane has
  no exit into the playfield, and a nominal plunge lifts the ball about 735 VPU
  while the example lane exit is 1288 VPU above the plunger. See "What the probes
  after the receipt established" above.
- **04 follow-up** (after the defect review) the strip no longer redefines the
  table lifecycle when the staged donor owns it: it emits `StripInit`,
  `StripKeyDown` and `StripKeyUp` and inserts one forwarding call (with the
  donor's own parameter name) after the donor's `Sub` line in the new candidate
  only. Globals are `Strip`-prefixed, `Option Explicit` is emitted once, and the
  audit is block-scoped (procedure bodies, `Public`/`Private`/`Static`, `Class`
  blocks, comments): only global names can collide, duplicate declarations are
  reported across donor and generated code, and unknown-object handlers and stale
  demonstration names are only inspected in the generated part.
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
  highlighted offenders. The distance now uses the closest points of both shapes
  (not only endpoints), so a stub next to the middle of a long wall is measured at
  its true gap.
- **08 (static gate)** `--controller-adapter` validates a hardware manifest and
  reports `missing_rom`, `missing_platform`, `missing_include`,
  `duplicate_switch_number`/`_event`, `duplicate_coil_number`,
  `duplicate_lamp_number`, out-of-range numbers, `inverted_opto`, `jammed_trough`,
  `trough_binding_mismatch`, `unknown_binding_target`, `disabled_coil_referenced`,
  `duplicate_callback`, `unbound_switch`/`unbound_input` and
  `missing_drain_binding`, and replays declared mock inputs into a trace flagged
  `synthetic`. `--runtime-receipt` now rejects any receipt whose `source` is not
  `player` with `synthetic_source`, so a mock trace can never reach
  `replay_verified`.
- **09 (non-Blender slice)** `--vpw-parts` resolves placements from a pinned
  catalog: alias lookup with VPW preference and `ambiguous_alias`, original
  digest check (`hash_mismatch`), mesh bounds and triangle validation through the
  mesh asset loader, dependency and attribution checks, `deduplicated` shared
  digests, one collision owner per `surface`; it opens no table, so collision and
  hardware manifests stay unchanged.
- **09 (Blender slice)** `--blender-jobs` turns a typed job (`plastic_extrusion`,
  `wire_sweep` or a `neutral_proxy` box, authored in VPX coordinates) into one
  deterministic Blender script, runs it headless with a timeout and reports an
  asset receipt after the mesh asset loader has accepted the output (8 MiB
  ceiling, triangle budget, `expect.size`/`expect.origin`, signed-volume winding,
  UV seam and degenerate-texture counts, attribution and licence).
  `mirror: true` mirrors x and the winding check keeps the mesh outward; the
  output is byte-stable across runs (`53cfa31e…`).
- **10 (static gate)** `--repair-plan` repairs allowlisted numeric device fields
  from the layout check (narrow lane, overlap, reversed gate, invalid pivot) with a
  three-repair budget, a signature-improvement check, rollback on no improvement,
  repeated-signature and unrepairable stops, a protected-field comparison and a
  non-overwriting destination.
- **11 (PhotoCraft slice)** `--photocraft-recipe` runs a typed recipe of
  PhotoCraft engine commands headless through `photocraft-cli mcp --headless`
  (MCP on stdio) with the master below a read root and the derived image in a
  fresh write root, checks every command against the engine's catalogue with the
  document open, and reports a receipt (engine version, recipe and master
  digests, document history, derived digest and size, `input_unchanged`).
- **11 (CinemaGI lightmap slice)** `--cinemagi-plan` turns a typed lighting plan
  into the deterministic `Sub GcBindAll()` block that the table-independent
  `CinemaGI.vbs` runtime pastes, checks the plan against the runtime's limits and
  silent failure modes, audits the binds against the manual's lamp table with
  answerable exceptions, and lints the host script for the rules that only fail
  in VPX (`ChangedLamps` read once, `GcInit` once, `GcFrame`, `GcInput`,
  `GcApply`, the three host definitions). The method and its values are recorded
  in [CINEMAGI.md](../docs/CINEMAGI.md).

## Test evidence observed locally (Windows)

- `cargo fmt --all -- --check` clean for every phase.
- `cargo test --locked` at the last closeout: 284 unit tests plus the integration
  suites (`baseline` 3, `vpw_doctor` 5, `runtime_control` 5, `design_compile` 14,
  `evidence_intake` 6, `layout_check` 4, `runtime_receipt` 5, `vpw_parts` 5,
  `controller_adapter` 5, `repair` 7, `differential` 1, `compatibility_scan` 2)
  passed; 6 long-running tests remain `#[ignore]`d as before. The `runtime_receipt`
  and `vpw_doctor` counts include the build-policy and player-scripts cases added
  in [#60](https://github.com/ajbergh/vpx-mcp/pull/60) (verified locally:
  `a_newer_10_9_build_is_accepted_and_an_older_one_is_rejected`,
  `controller_vbs_is_resolved_from_the_player_scripts_folder`).
- `python -m unittest discover -s tests -p 'test_*.py'` passed (65 tests).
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

## Real local VPW package (found after the first closeout)

The licensed VPW Example & Resource Table package is installed at
`D:\VPinballX-10.9.0\Tables\Example_Tables` and was read with
`VPX_VPW_RESOURCES_ROOT` pointing at it. Sources were hashed before and after;
all three digests are unchanged, so nothing modified the originals.

| Table | Digest | Variant | Format | Script |
|---|---|---|---|---|
| Basic Example Table VPW 1.7.1.vpx | `8e6019ea…f9ea` | `basic` | 1080 | 88,413 bytes |
| Example Table VPW 1.7.vpx | `b208a900…6829` | `reference` | 1080 | 238,044 bytes |
| ROM Example Table VPW 1.7.vpx | `48d93fba…c047` | `reference` | 1080 | 189,516 bytes |

- All three carry both the `nFozzy` physics and the `Fleep` mechanical sound
  markers. Each declares `controller.vbs` (unresolved: it ships with VPinMAME)
  and the two non-ROM tables also declare `core.vbs`, which is a built-in.
- **Real bug found and fixed.** The first doctor run classified the Basic table
  as `reference` because its name also contains "Example", so a real `vpw-basic`
  build would have been wrongly blocked. The classifier now prefers an explicit
  Basic hint; unit and doctor fixtures cover the published naming.
- A real `vpw-basic` compile then staged a byte-identical private copy of the
  Basic table into the run directory (`staged_donor` digest `8e6019ea…`) and
  produced a new 20,480-byte 1080 bootstrap candidate with a valid MAC.
- A strip built on that donor is **refused** with
  `duplicate handlers between the donor script and the generated strip:
  ["Table1_Init", "Table1_KeyDown", "Table1_KeyUp"]`. That audit is correct: the
  real donor owns the table lifecycle.
- **Now resolved by the donor hook (#55).** With the strip emitting
  `StripInit`/`StripKeyDown`/`StripKeyUp` and the candidate carrying one
  forwarding call inside the donor's own `Table1_*` handlers, a real `vpw-basic`
  strip compiles: candidate 118,784 bytes, format 1080, `mac_verified: true`, 10
  reopened items, collections `Flippers`/`Switches`/`Mechanisms`,
  `lifecycle.mode: donor_hooked`, `hooked: [Table1_Init, Table1_KeyDown,
  Table1_KeyUp]`, script 90,226 bytes (88,413 donor bytes + the generated part)
  and a clean audit (no duplicate handlers or declarations, no unknown-object
  handlers, no missing handlers, no stale demonstration names). The produced
  script contains `Sub Table1_Init` → `StripInit`, `StripKeyDown keycode`,
  `StripKeyUp keycode`, `Sub StripInit()`, `Sub ReleaseBall()` and
  `StripScore = StripScore + 100`. All three package digests are unchanged.
  Three real-world defects were found and fixed on the way: procedure-local `Dim`
  treated as global, `Public`/`Private`/`Static` modifiers breaking scope
  tracking, and class-scoped method names repeated across `Class` blocks flagged
  as duplicate handlers.

## First real runtime receipt (26 December 2026)

The maintainer authorised a real Visual Pinball 10.9 launch on the workstation
and stated the support and dependency rules recorded in
`docs/COMPATIBILITY.md`: build 7328 is the **minimum** supported 10.9 build and
every newer 10.9 build is supported; `controller.vbs` always lives in the
`scripts` folder next to the player executable; a PinMAME game may be run; the
ROM set for `ROM Example Table VPW 1.7.vpx` is `gnr_300.zip`.

- **Version policy and player scripts landed in [#60](https://github.com/ajbergh/vpx-mcp/pull/60).**
  `MINIMUM_PLAYER_BUILD = 7328`; a scenario names the minimum it requires, a
  receipt may report any newer build, and the report exposes
  `minimum_player_build` / `scenario_player_build` / `receipt_player_build`.
  `VPX_PLAYER_EXE` makes `--vpw-resources-doctor` resolve `controller.vbs` from
  `<exe dir>/scripts` (`source: player_scripts`); on the real install that digest
  is `d3f8bc24…` and the package's unresolved dependency count drops to zero.
- **First real session.** A blank-profile strip candidate
  (`2b9a94ea…3d088b`, 24,576 bytes, 10 items, MAC verified, script 1,771 bytes
  `cf83652d…3657f1`) was compiled and played with
  `VPinballX_BGFX64.exe -Play <candidate>`. The player reports itself as
  `Visual Pinball v10.9.0 Beta (Rev. 7482 (60138bc76), windows BGFX 64bits)` —
  its file version resource says 10.9.0.7441, so the receipt records the build
  the player reports (7482), which is above the 7328 floor.
- **Result, read carefully.** `--runtime-receipt` returned `replay_verified` with
  no issues: launch input, window visible at 1,526 ms, no script-error dialog at
  8,427 ms, process still running at 13,053 ms. The scenario, receipt, replay
  request and importer report are committed under
  `examples/runtime/strip-boot-and-input/`. The README now records the limits of
  each step: the receipt's own screen capture showed the desktop rather than the
  player, so its `playfield_rendered` colour count measures the desktop, and the
  key presses were injected while the player was not the foreground window, with
  no script trace to prove delivery. A separate probe capture from the same
  session (12 s and 20 s after launch) does show the rendered playfield, both
  flippers, the target, the shooter wall and a ball resting near the bottom.
- **Not claimed.** No score, drain, trough, second-ball, physics or sound
  observation; no compatibility claim beyond this build and OS; the licensed VPW
  tables were hashed before and after (unchanged) and were not played in this
  session.

### What the probes after the receipt established

Scratch copies only; no licensed bytes involved. These findings are the reason
the receipt above is worded so narrowly.

- **The player does not take focus by itself.** `Start-Process` left the previous
  foreground application in front, `WScript.Shell.AppActivate` returned `True`
  without changing the foreground window, and `SetForegroundWindow` alone did
  nothing. An ALT tap followed by `SetForegroundWindow` brought
  `candidate.vpx - Visual Pinball` to the front; only then did screen captures
  show the playfield, and only then did injected keys reach the table.
- **10.9 key codes are `0x10000 | actionId`.** The script constants print
  `LeftFlipperKey = 65536`, `RightFlipperKey = 65537`, `PlungerKey = 65546`.
  Measured with a script trace: Left Shift (scan `0x2A`) delivers `65536`;
  Right Shift needs its explicit scan code `0x36` (without it the player
  delivered `65536` again instead of `65537`); **Enter (`0x0D`/`0x1C`) delivers
  `65546`**, because vpinball 10.9 maps the `LaunchBall` action to
  `SDL_SCANCODE_RETURN`; Space delivers `65549`, the centre-nudge action, and
  never matches `PlungerKey`.
- **The script host is observable.** `CreateObject("Scripting.FileSystemObject")`
  and `GetCustomParam(1)` (the value of the player's `-c1` argument) both work, so
  a candidate can emit a timed trace to a worker-chosen path and stay silent when
  `-c1` is absent. Ball positions and velocities are readable from script
  (`GetBalls()`), which is what the defects below were found with.
- **Strip defect 1 — plunger strength** (fixed in [#62](https://github.com/ajbergh/vpx-mcp/pull/62)). `src/strip.rs` wrote `speed_pull: 0.5`
  and `speed_fire: 0.5`. vpinball's defaults are `PullSpeed = 5.0` and
  `ReleaseSpeed = 80.0`, and the release speed is proportional to
  `speed_fire / 100`. With `0.5` the plunger barely moves the ball.
- **Strip defect 2 — the release kicker recaptures the ball** (fixed in [#62](https://github.com/ajbergh/vpx-mcp/pull/62)). A kicker captures
  every ball entering it (`legacy_mode`, the default). `KickerRelease.Kick 0, 25`
  lifts the ball about 110 VPU and it rolls straight back into the kicker, where
  it is held again and stays for the rest of the session.
- **Strip defect 3 — the release position** (fixed in [#62](https://github.com/ajbergh/vpx-mcp/pull/62)). The example design puts
  `kicker.release` at `(890, 1950)`, below the plunger (`890, 1780`) and 26 VPU
  from the bottom edge of the table: `CreateBall` plus `Kick 0, 25` leaves the
  ball resting against the bottom edge of the playfield at `(890, 1950)` where
  the plunger can never reach it. With the kicker moved above the plunger
  (`890, 1700`) and disabled after the kick, the ball rolls down and rests
  against the plunger tip at `(890, 1718)`.
- **Strip defect 4 — the lane has no exit.** With `ReleaseSpeed` raised to `400`
  as a scratch experiment the ball leaves the lane (it reached `y = 238`) and
  falls straight back down the lane: the lane wall ends at `y = 400`, the gate at
  `(860, 520)` sits inside the wall line where the ball never touches it, and
  nothing carries the ball left into the playfield. A plunge with the nominal
  strength reaches the lane exit but there is no path from the lane to the
  target or the drain.
- **Consequence.** The generated strip loads, renders and reacts to the flipper
  and plunger keys, but it is not yet a playable game cycle; defects 1-3 are
  generator fixes (landed in [#62](https://github.com/ajbergh/vpx-mcp/pull/62)),
  defect 4 is layout work in the example design. With the fixed generator and a
  scratch design (release at `y = 1700`, plunger `stroke 80`, `pull = 5`,
  `fire = 80`) the ball is released, rolls onto the plunger tip at
  `(890, 1688)`, and a plunge (Enter) lifts it to `y = 1022` — a rise of about
  735 VPU, less than the 1288 VPU to the lane exit at `y = 400` — before it rolls
  back down the lane. The example design therefore also needs a shorter lane or a
  tuned plunge, and the lane still has no path into the playfield.

## Blender background jobs (26 December 2026)

Phase 09's Blender slice is implemented as typed background jobs, and the
interactive tool the maintainer standardised on is installed and configured.

- **`--blender-jobs`** (`src/blender_jobs.rs`): a job is a typed request —
  `plastic_extrusion` (2D contour, thickness, optional `uv_scale`),
  `wire_sweep` (3D centreline, radius, sides) or `neutral_proxy` (a box that
  stands in for an optional visual) in VPX coordinates. The coordinator
  writes a deterministic `job.py` into a fresh run directory, runs
  `<blender> --background --factory-startup --python job.py -- mesh.obj` with a
  timeout, then validates the mesh with the repository's mesh asset loader and
  writes an asset receipt (stdout and `receipt.json`): Blender path and the
  version the script printed, script digest, mesh digest, triangles, vertices,
  VPX bounds, signed volume, winding, attribution, licence, catalog pin,
  `collision_unchanged: true`.
- **Checks**: 8 MiB ceiling, triangle budget, `expect.size` / `expect.origin`
  within 1 VPU, signed-volume winding (`outward` / `inverted` / `open`), texture
  coordinate hygiene (`uv.seam_edges`, `uv.degenerate_triangles`), attribution and
  licence presence, missing tool, timeout, failed script, missing output, mesh
  loader refusal, non-empty output directory. Exit codes `0` generated, `2`
  invalid input, `3` blocked, `4` output error.
- **Measured with Blender 5.3.1 (build 2026-12-08) headless** on the workstation:
  a 4-point 200 × 100 contour extruded 6 VPU → 24 vertices, 12 triangles, signed
  volume 120000 VPU³ (area × thickness exactly), bounds
  `100,200,0 … 300,300,6`; the same job with `mirror: true` → bounds
  `-300…-100`, still outward; a 3-point wire of radius 3 and 8 sides → 44
  triangles, 128 vertices; the same request three times → byte-identical
  `mesh.obj` (`53cfa31e…`). Blender's own face order is not stable between runs,
  so the exporter sorts triangles and numbers the positions from that order.
  A `neutral_proxy` of 40 × 30 × 20 VPU at `(120, 400, 10)` gives 12 triangles,
  12 UV seam edges and signed volume 24000 VPU³; the extruded trapezoid reports
  12 seam edges, the wire 24, all with no degenerate texture triangle.
- **Deterministic OBJ**: the exporter negates z and reverses winding because the
  mesh loader applies the VPin OBJ policy (reflect z, flip V, reverse winding),
  so the validated mesh lands back in the authored VPX space.
- **`sandraschi/blender-mcp`** (MIT) is installed as a pinned uv tool
  (`bc42b4b7…`): `blender-mcp-server` speaks MCP over stdio, lists 72 tools,
  `blender_status` reports Blender 5.3.1, and `blender_jobs submit` ran a
  factory-reset script headless and exported OBJ and GLB from the same machine.
  The PyPI name `blender-mcp` currently resolves to a different, addon-based
  project that announces itself as `mcp-for-blender`, so the git pin matters.
- **Not claimed**: no media asset is committed; nothing here touches a table, so
  collision and hardware manifests are unchanged by construction. Sculpt proxies,
  the pinned parts catalog with licences, generated assets wired into a build and
  lightmap/POV work (phase 11) remain open.

## PhotoCraft recipes (26 December 2026)

Phase 11's art slice: headless photo editing of playfield masters, artwork and
reference photographs through PhotoCraft's own MCP server.

- **Tool**: PhotoCraft 0.24.6 (`photocraft-cli 0.24.6 (3d66f4ef4, 2026-12-10)`)
  extracted from the official `photocraft-0.24.6-windows-x64-portable.zip`
  (verified against the release `SHA256SUMS.txt`) into
  `%USERPROFILE%\.local\bin\photocraft-cli.exe`. The macOS release ships a
  `photocraft-cli` archive; on Windows the CLI is inside the portable bundle.
- **`--photocraft-recipe`** (`src/photocraft.rs`): a recipe names one master below
  a read root, 1..32 PhotoCraft engine commands and one derived output file below
  a fresh write root. The coordinator starts `photocraft-cli mcp --headless` with
  those roots, speaks MCP over stdio and drives `doc_open` → `command_list` →
  `command_batch` → `doc_export` → `doc_inspect`, then decodes and hashes the
  derived image, checks `expect`, and hashes the master again.
- **Measured** with a 64 × 48 synthetic master: `image.imageSize {32, 24,
  resample: lanczos}` + `image.adjustments.levels {gamma: 1.05}` produced a
  32 × 24 PNG, 750 bytes, document history `["Open", "Image Size", "Levels"]`,
  `input_unchanged: true`. The engine lists 20 MCP tools and 961 engine commands
  in this build (`image.crop`, `image.perspectiveCrop`, `image.imageSize`,
  `image.adjustments.*`, `filter.noise.*`, `filter.sharpen.*`, …).
- **Finding**: PhotoCraft reports document-requiring commands as disabled until a
  document is open, so the catalogue check has to follow `doc_open`; checking it
  first blocks every real recipe with `command_disabled`.
- **Not claimed**: no photo, derived image or recipe output is committed; the
  media itself stays on the maintainer's machine. Sound assets, materials, POV,
  lightmaps, texture budgets, lamp/flasher comparisons and the listening
  checklist are still open.

## CinemaGI lighting plans (26 December 2026)

Phase 11's lightmap slice. The maintainer's Downloads folder held
`VLM-CinemaGI-Guide-r2z2.zip` (revision `r2z2`): a guide plus a bake kit for
lighting a VPX table with pre-rendered light that follows the real lamps — VLM
(`vpx_lightmapper`, Vincent Bousquet's Blender add-on) to import the table, one
Cycles render per lamp, LuxCore for light focused by moulded plastic, and
`CinemaGI.vbs`, a table-independent VBScript that plays the baked layers from the
live lamp levels. The folder holds no table, ROM, manual or video, and states no
licence for the guide text or its scripts (only the GPL notice of the VLM add-on
and its dependencies), so nothing from it is copied into the repository. The
method, its start values and its pitfalls are recorded in
[CINEMAGI.md](../docs/CINEMAGI.md).

- **`--cinemagi-plan --request <plan.json> [--host-script <table.vbs>] [--out
  <bind-all.vbs>]`** (`src/cinemagi.rs`): a plan is one table of facts — lamp
  binds (`key`, `name`, `kind`, `lamp_type`, `lamps`, `projector`, linear
  `color`, `trim`, `bake`, `flasher`, optional fades), part and mover-shell
  layers, air sheets, lenses, table lights, the manual's lamp table and
  `exceptions` that answer audit lines with a reason. The coordinator emits the
  deterministic `Sub GcBindAll()` block (binds in key order with their
  `GcIsFlasher` marks, then layers ordered by key and object; `\n` endings;
  sha256 in the report; fades defaulted from the lamp type: LED insert 20/55,
  LED flasher 8/40, LED GI 35/90, bulb 45/140) and checks the plan against the
  runtime script's own limits and silent failure modes: 256 binds, 64 part or
  shell layers per lamp, 4 air sheets and 4 lenses per lamp, 1001 table lights,
  one bind per key, three lamps for an RGB kind, one lamp for kinds 0 and 2, no
  double tint, the audit against the manual and unbound or shared layer keys.
- **Host-script lint** (`--host-script`, lexical evidence, not a VBScript
  parser): `Controller.ChangedLamps` read more than once, `GcInit` called zero
  or several times, `GcFrame` or `GcInput` never called, the three host
  procedures `CinemaGI.vbs` calls but does not supply (`GcLevel`, `GcBindAll`,
  `GcFollow`) missing, and option globals set in a procedure without `GcApply`.
  Comments, string literals, the pasted runtime's own definitions, its
  `GcApply` inside `GcInit` and its module-level `gcOpt = True` are ignored.
- **Measured** (no GPU, Blender or player involved):
  `examples/cinemagi/strip-lighting.json` with `examples/cinemagi/host-hooks.vbs`
  passes — four binds, one flasher mark, two part layers (one mover shell), one
  air sheet, one lens, two table lights, seven manual lamp numbers, one applied
  exception — and emits a 15-line block with sha256 `69257e61…`; reversing every
  array in the plan leaves the digest unchanged and two runs print byte-identical
  reports. Exit codes `0` pass, `2` invalid input, `3` blocked, `4` output
  error; `--out` only writes on pass and never replaces a file.
- **Not claimed**: no render, no Cycles or LuxCore job, no layer image, no lit
  player session. The bake, the insert outlines, the light levels and the video
  comparisons need the table's own media, an RTX card and a human eye; the
  guide's own example bake is not runnable as shipped.

## Visual Pinball 10.9 reference (26 December 2026)

The upstream `vpinball/vpinball` `docs/` folder holds the engine's own
documentation (flavours, file layout, command line, Live UI, frontend, views,
lights, stereo, VR, mobile, physics values, nudging/plunger/OPD input notes,
latency, the VPM core scripts, the script API reference, the VPZ pack format and
the changelogs). It was read at commit
`e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779` (25 December 2026; 40 entries — 21
markdown, 10 text, two PDFs, two `.vpx` calibration tables, four physics preset
files and the `img/` folder — about 7.2 MB) and turned into an embedded reference
that agents can query through the MCP server.

- **`docs/vpinball/`** — vpx-mcp's own knowledge base: `overview.md`,
  `physics.md`, `rendering.md`, `scripting.md`, `formats.md`, `changelog.md`
  (hand-written summaries citing their upstream sources) plus the generated
  `api.md` (script API surface: 21 sections, 553 properties with type and
  access, 75 method signatures) and `upstream.json` (the upstream `docs/`
  listing at the pin with names, kinds, sizes, git blob ids and URLs).
  `scripts/vpinball_docs.py --source <docs/> --write|--check` regenerates and
  checks the two generated files; `tests/test_vpinball_docs.py` covers the
  parser, the manifest, the write/check round trip and the pin consistency
  between `docs/vpinball/`, the script and `src/vpinball_docs.rs`.
- **Licence decision**: the upstream text is not copied. `docs/license.txt`
  keeps unmarked files under the old MAME-like licence (no commercial
  redistribution, complete source on modified redistributions) and marks newer
  sources GPLv3+; vpx-mcp is MIT and ships this reference in its binary, so the
  chapters are our own summaries of the facts with links to the upstream
  documents, and the generated files carry only factual data (names, types,
  parameter lists, sizes, blob ids).
- **`vpx_read_vpinball_reference`** (`src/vpinball_docs.rs`, read-only,
  `inspect` profile): reads a chapter by `chapter` and `start_line` (paging with
  `next_line`) or searches all chapters with `query` (every word on a line,
  ASCII case-insensitive; hits carry the nearest heading; `total_matches` and
  `truncated`). The response lists the chapters with line counts, names the
  pinned commit and its docs URL, and states that the text is our own summary.
  Chapters are embedded with `include_str!`: no table path, no file access at run
  time, no network. Tool inventory moves from 144 to 145 tools (135 read-only,
  ten write-capable); README, CAPABILITIES, TOOL_REFERENCE and HOW_TO were
  updated and `scripts/tool_inventory.py` reconciles the counts.
- **Measured** (debug build, stdio): 145 tools listed, the new tool annotated
  `readOnlyHint: true`, `openWorldHint: false`; reading `physics` reports 244
  lines, `query: "light radius"` returns three hits with headings (`Lights`,
  `May need attention…`, `Major features`), an unknown chapter is an invalid
  request.
- **Not claimed**: the reference is a summary, not the upstream documents and
  not a runtime; upstream marks many of its numbers as starting values, and
  anything table-specific still has to be checked with the table tools and the
  running player.

## Precise blockers

Verified on the workstation on 26 December 2026:

- **Player build is above the floor.** `D:\VPinballX-10.9.0\VPinballX_BGFX64.exe`
  reports `Visual Pinball v10.9.0 Beta (Rev. 7482 (60138bc76), windows BGFX 64bits)`
  with `-v` (its file version resource says 10.9.0.7441). Build 7328 is the
  minimum supported build, so 7482 is supported without a new profile; the receipt
  records 7482 and the report shows `minimum_player_build: 7328`.
- **Player launch is authorised and now done.** One real session exists
  (`examples/runtime/strip-boot-and-input`): a blank-profile strip candidate loaded,
  rendered, showed no script-error dialog, received flipper and plunger key input
  and stayed alive; `--runtime-receipt` returned `replay_verified`. Still missing:
  a score, drain, trough or second-ball observation, any physics or sound
  verification, any session on a licensed VPW table, and a worker inside CI.
- **PinMAME: authorised, not yet run.** `D:\VPinballX-10.9.0\PinMAME` has `cfg`,
  `nvram` and `roms`; the maintainer named `gnr_300.zip` as the ROM set for
  `ROM Example Table VPW 1.7.vpx`. The probe, a licensed ROM run and the
  controller-versus-player trace comparison have not been attempted yet.
- **VPX Editor MCP** (`jsm174/vpx-editor`): not installed, so no editor-session
  attempt against a disposable copy was possible.
- **Downloaded Engineering Lab candidate**: the local `vpx-example-table` checkout
  contains release metadata only (`table-release.json`, notes template), so there
  was no packaged candidate to retrieve and validate.
- **Independent human tester**: none, so RC-19 manual playtest sign-off and the
  Lab checklist remain pending. Automation never fills that gap.
- **Blender**: installed at `C:\Program Files\Blender Foundation\Blender 5.3`
  (5.3.1, build 2026-12-08) and `Blender 5.2`, with `uv`/`uvx` available at
  `C:\Users\ajbergh\.local\bin`. [sandraschi/blender-mcp](https://github.com/sandraschi/blender-mcp)
  is now installed as a pinned uv tool (`bc42b4b7…`) and verified over stdio, and
  the repository generates plastics and wire sweeps with `--blender-jobs`; see
  "Blender background jobs" above. PhotoCraft is installed as `photocraft-cli`
  0.24.6 and drives `--photocraft-recipe` (see "PhotoCraft recipes" above). The
  pinball-parts library, OpenCV, Docling and FFmpeg are still unused, and no
  media asset is committed.

## What remains per phase

- **05 · Runtime receipts**: importer, the `source: player` guard and the
  minimum-build policy are merged, and the first real receipt is recorded with its
  limits (`examples/runtime/strip-boot-and-input`). Outstanding: the example
  layout (a lane exit into the playfield and a lane short enough for a nominal
  plunge; [#62](https://github.com/ajbergh/vpx-mcp/pull/62) fixed the generator
  side) before a session can observe a ball cycle; then score, drain and
  second-ball observations (a candidate that exposes them, for example the
  donor-hooked VPW strip with `controller.vbs` from the player's scripts folder);
  and a worker that can run inside CI or a disposable VM.
- **08 · Controller adapter**: the static gate is merged (hardware manifest
  checks, synthetic mock trace, per-switch/coil/lamp numbering, inverted opto,
  jammed trough, duplicate callback, disabled coil, drain binding). Outstanding:
  the private PinMAME probe, a licensed ROM run (`gnr_300.zip` authorised for
  `ROM Example Table VPW 1.7.vpx`), the first VPM template and the
  generated-controller versus player trace comparison.
- **09 · VPW component reuse and Blender**: the non-Blender slice is merged
  (pinned catalog, aliases with VPW preference, digest preservation, mesh bounds
  and triangle validation, dependencies, attribution, deduplication, one collision
  owner per surface) and the Blender slice now generates plastics and wire sweeps
  with `--blender-jobs` (typed jobs, asset receipts, winding/envelope/credit
  checks) with `sandraschi/blender-mcp` installed for interactive previews.
  Outstanding: the catalog itself as a pinned input with licences, sculpt proxy
  jobs, and wiring generated assets into a table build (phase 11).
- **10 · Automated repair**: the design-field coordinator is merged (allowlist,
  three-repair budget, improvement check, rollback, protected fields,
  non-overwriting output). Outstanding: repair driven by runtime receipts or
  controller findings, which cannot exist before a real session.
- **11 · Art and optimization**: two slices are implemented: the PhotoCraft
  recipe (`--photocraft-recipe`, see "PhotoCraft recipes" above) and the CinemaGI
  lighting plan (`--cinemagi-plan`, see "CinemaGI lighting plans" above), which
  generates and audits the host-side binds and hooks for baked light.
  Outstanding: the bake itself (the Cycles and LuxCore renders, the layers and
  the insert moulds need the table's own media, Blender and an RTX card),
  permitted mechanical sound assets, materials, POV, texture budgets,
  lamp/flasher state comparisons, performance measurements and the listening
  checklist; these need authorised media and tools.
- **12 · Blind pilot and release**: not implemented. Needs a held-out input pack,
  an independent approval and a rollback rehearsal.

These phases are pending rather than proven impossible: their static parts are
implemented against generated fixtures, but their acceptance evidence (player
sessions, licensed resources, independent review) is unavailable here.
