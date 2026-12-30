# Autonomous table build review — manual + whitewood draft

[Implementation roadmap](AUTONOMOUS_BUILD_ROADMAP.md)

This note reviews what is still needed for VPX MCP to take a detailed machine
manual (for example the Stern Transformers MTMTE LE manual PDF) and
autonomously produce a playable Visual Pinball X table, and records the first
whitewood draft produced from the current design compiler.

No runtime or gameplay claim is made anywhere here; every artifact is static.

**Status note:** this document is the historical gap analysis produced before
the autonomous-build roadmap work started. Some items it lists as missing
have since been delivered; see [ROADMAP-STATUS.md](ROADMAP-STATUS.md) for the
current delivered, partial and blocked ledger.

## 1. What the repository already does

| Area | Current capability |
| --- | --- |
| Design compiler | `--design-compile` compiles a versioned `design/machine.json` into a fresh run directory with ownership manifest, MAC verification, no-clobber publication and deterministic semantic snapshot. |
| Native device recipes | Flippers, plunger, one-way gate, trigger, release/drain kickers, standup target, rubbers, walls. **New in this change:** pop bumpers, spinners, flat/wire ramps and subways (a subway emits its lane ramp plus an invisible exit kicker). |
| Layout validation | `--layout-check` builds elevation-aware collision shapes, checks 50 VPU ball clearance, shot-path stages and writes an SVG overlay. **New in this change:** bumper, spinner, ramp and subway colliders. |
| Script generation | Deterministic, ROM-free VBScript strip separating ball lifecycle, scoring and input handlers with an audit for duplicate handlers/declarations, unknown objects and stale names. Bumpers (`_Hit`), spinners (`_Spin`) and subway exits (`_Hit` + `Kick`) are now wired. |
| Project workflow | Manifest validation, private extraction/assembly, round-trip and editor-save review, change sets, merges, CI receipts. |
| Catalog / parts | `--vpw-parts` resolves a pinned local catalog, validates mesh bounds/digests/dependencies and plans placements. Blender job recipes cover plastic extrusion, wire sweep and neutral proxy. |
| Evidence | `--evidence-check` validates landmark homography/scale claims and `--runtime-receipt` imports a separately captured player session. |

## 2. Gap list — manual to autonomous table

### 2.1 Manual / schematic ingestion (missing)
- No PDF ingestion path. The roadmap proposes Docling MCP/OCR plus visual
  checks, but no extractor emits structured switch-matrix, coil, lamp, shot and
  mechanism tables with page/crop/confidence.
- `design/evidence.json` has no schema or importer. Landmark homography is
  supported only as an explicitly supplied registration record.
- No reconciliation step between manual switch matrix, schematic and ROM
  diagnostics, and no "needs evidence" report for conflicting rows.
- No automatic playfield measurement: bare overhead photo -> bounds, flipper
  centers, drain and shooter landmarks still requires an external measurement
  workflow.

### 2.2 Specification and design planning (partial)
- `design/machine.json` covers table metadata, bounds, slope, glass heights and
  device instances. It does **not** yet model:
  - `design/hardware.json`: switches, coils, lamps, polarity, controller
    mapping, trough, diagnostics.
  - `design/layout.json`: named landmarks, shot graph with required shots,
    surfaces and elevation constraints.
  - `design/mechanisms/*.json`: per-device state machines, travel and
    dependencies.
  - `design/scenarios/*.json`: deterministic input/observation playtests.
- No planner turns extracted manual facts into device recipes. Every coordinate
  today is hand-authored.
- No high-level MCP tools for design compile/layout check; they are CLI-only
  today (the roadmap proposes design preflight/plan/compile/validate tools).

### 2.3 Object and mechanism coverage (expanded, still incomplete)
- Supported now: flippers, plunger, gate, triggers, kickers, standup target,
  rubbers, walls, **bumpers, spinners, flat/wire ramps, subways with exit
  kicker**.
- Still missing for a typical Stern layout:
  - slingshot flag/behavior on rubbers (currently flat walls only),
  - drop targets / target banks, rollover lanes, lane-change inserts,
  - lights, flashers, inserts, GI and solenoids (design-level; the existing
    item-edit tools can touch existing tables but the compiler cannot create
    them),
  - magnets, diverters, ball locks, trough/ball-serve mechanics, autoplunger,
    toys and moving mechanisms,
  - shooter-lane exit geometry / orbit returns expressed as connected lanes.
- `pinball-parts` is not wired into design compilation. `--vpw-parts` is a
  read-only placement planner that needs a locally indexed catalog and an
  `VPX_ASSETS_ROOT`; nothing turns a placement plan into native meshes in a
  compiled candidate. Whitewood graphics-free builds therefore stay procedural.

### 2.4 Script / rules generation (minimal)
- Generated script handles one ball lifecycle, one scoring target, bumper,
  spinner and subway hits. There is no:
  - controller integration (VPinMAME/Spike, `controller.vbs`, ROM selection,
    switch/coil/light event mapping) from `design/hardware.json`,
  - rules: modes, multiball, bonus, combos, hold/timer logic, ball locks,
  - nFozzy/Fleep module wiring beyond staging a donor script and hooking the
    lifecycle,
  - DOF/SSF, B2S/backglass, DMD, sound-event configuration generation.

### 2.5 Verification and repair loop (static only)
- No autonomous VPX execution worker. Player launch, screenshot capture, script
  error capture, input injection and FPS/resource metrics need an external
  runner; this server correctly keeps that boundary.
- `--repair-plan` only repairs numeric design fields from layout-check findings;
  it does not exercise the table or fix script/controller failures.
- Layout check is pairwise static geometry. It reports wall-to-device adjacency
  (e.g. a plunger next to its lane wall) as `narrow_lane`; a real lane-width
  metric is needed before it can be a pass/fail gate.
- No automated orchestration of extract -> plan -> compile -> layout -> runtime
  -> repair with bounded attempts.

### 2.6 Visual and asset pipeline (missing for final graphics)
- Manual images to playfield/plastics textures, part mesh export, UV and
  material assignment are separate Phase 09/11/PhotoCraft/Blender slices.
- No scene-level asset import into the design compiler; catalog placement plans
  do not write into the candidate.

## 3. First playable whitewood draft

The draft lives in `examples/design/transformers-mtmte-le.json` and compiles
with the new device recipes:

```sh
vpx-mcp --design-compile \
  --design examples/design/transformers-mtmte-le.json \
  --run-root examples/design/runs/transformers-mtmte-le/draft-1
```

Observed local output (Windows, 1080 format):

- `status: compiled`, no issues, MAC verified on reopen.
- 25 native items: 2 flippers, plunger, gate, trigger, 2 kickers, standup
  target, 3 pop bumpers, 2 spinners, 2 flat ramps, 1 subway (lane ramp + exit
  kicker), 2 static rubbers, 6 walls.
- Generated script (2,775 bytes) has matching handlers for every target,
  bumper, spinner, trigger, drain, release and subway exit and passes the strip
  audit.
- `--layout-check` reports no overlapping colliders; its 16 remaining
  `narrow_lane` entries mix pairwise device-to-wall adjacency (shooter lane
  walls, outer wall corners) with a few device-to-device adjacencies
  (flipper/rubber, target/ramp, ramp/shooter wall). They reflect a known
  limitation of the current pairwise clearance heuristic, which does not yet
  measure true lane widths.

### Important limitation of this draft

The referenced manual URL was not reachable from the build environment, so the
layout is a representative Stern-style whitewood using the standard
20.25 × 42 inch playfield bounds (953 × 1976 VPU) and placeholder shot
geometry/scoring. Replace coordinates and points from manual page measurements
and a bare overhead photo before treating it as a Transformers MTMTE LE replica.
The table uses no graphics, images, donor table or ROM.
