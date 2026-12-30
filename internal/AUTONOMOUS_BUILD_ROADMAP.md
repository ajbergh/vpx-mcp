# Autonomous table build roadmap

[Review and gap analysis](AUTONOMOUS_BUILD_REVIEW.md) · [Table engineering](TABLE_ENGINEERING.md) · [From-scratch roadmap](VPX-FROM-SCRATCH-2026-12-24.md) · [Roadmap](ROADMAP.md)

This roadmap turns a machine manual (for example the Transformers MTMTE LE
manual) plus authorized supporting evidence into a playable whitewood table
without hand-editing between submission and the static verdict. It covers only
what the [review](AUTONOMOUS_BUILD_REVIEW.md) identified as still missing. It
does **not** replace the existing table-project, review, compatibility or
release tracks.

**Baseline already delivered:** design compiler with typed devices (flippers,
plunger, gate, trigger, kickers, standup target, rubbers, walls and, as of the
whitewood draft, pop bumpers, spinners, flat/wire ramps and subways with exit
kickers), deterministic output, ownership manifest, MAC verification, layout
collision checks and the `--vpw-parts` placement planner.

**Suggested execution order:** A → B → C in parallel with D → E → F. Each work
item has its own tests and evidence; do not declare a phase complete from a
mock result. Branch names are suggestions.

## Definition of done — autonomous whitewood

A build job is complete only when, from a complete input pack and one
submission, a local coordinator produces:

1. Structured manual facts (with page/crop provenance) and an evidence report
   that lists every unresolved or conflicting fact.
2. A validated machine design (hardware, layout, mechanisms, scenarios) with
   stable IDs and no hand-authored coordinates.
3. A compiled 1080 candidate that reopens, verifies MAC, passes script and
   layout gates, and places bumpers, spinners, ramps, subways, targets, trough,
   shooter lane and flippers with no overlapping colliders or sub-ball lanes.
4. A generated script that binds the declared hardware and rules without
   duplicate event owners and with nFozzy/Fleep hooks when a donor is present.
5. A digest-bound runtime receipt for boot, launch, flipper/sling, one scoring
   shot, drain and second ball, with schema and log evidence.
6. A bounded repair loop that resolves allowlisted runtime/layout failures
   within a fixed attempt budget and records rollback on regression.
7. An explicit list of what could not be established (missing measurement,
   unsupported mechanism, missing ROM asset) with a requested next input.

## Phase A — Manual and evidence ingestion

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-01 | Manual extractor worker contract | L | New typed `manual-extract` schema: per-fact `page`, `bbox`, `label`, `normalized_value`, `confidence`, `reviewer_status`, with switch-matrix, coil, lamp, shot, mechanism and dimension sections. Runs an external Docling/OCR/vision worker; the Rust server never parses arbitrary PDFs in-process. Tests use synthetic JSON and a checked-in stripped fixture, not copyrighted pages. |
| AB-02 | Evidence reconciliation | M | `--evidence-reconcile` compares manual switch matrix, schematic table and authorized ROM diagnostics. Emits `needs_evidence` with the conflicting sources, affected mechanism and one requested measurement instead of guessing. Reuses the evidence-check conventions. |
| AB-03 | Playfield measurement workspace | M | Overhead-photo registration: lens/ball-scale landmarks, homography fit, per-landmark residuals, uncertainty; writes `design/evidence.json` and proposed bounds/landmarks. Reuses `--evidence-check`; refuses missing scale or uncertainty larger than the available clearance. No image is committed by default. |
| AB-04 | Input-pack manifest | S | Versioned `design/inputs.json` binds digests of manual, schematics, ROM alias, photos and output profile. A build fails closed when a critical input is absent or changed. |

**Phase A exit:** one manual + photo pack produces a schema-valid fact set and
measurement report with every value traceable to a page/crop; a deliberately
conflicting test pack reports the conflict and stops.

## Phase B — Machine specification and planning

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-05 | Complete design schemas | L | Add versioned schemas and parse/validate paths for `design/hardware.json` (switches, coils, lamps, polarity, controller mapping, trough, diagnostics), `design/layout.json` (landmarks, surfaces, shot graph, required shots, clearance classes), `design/mechanisms/*.json` (state machines, travel, dependencies) and `design/scenarios/*.json` (input/observation steps, deadlines, tolerances). Reject unknown fields, duplicate IDs and unit mismatch. |
| AB-06 | Design planner | L | `--design-plan` expands reconciled facts + measured landmarks + part catalog into `machine.json` and the new design files. Deterministic ordering, stable IDs, dry-run report listing reused/generated/unresolved assemblies and requested evidence. Never overwrites an existing design; conflicting facts block. |
| AB-07 | Design preflight and MCP surface | M | Expose `vpx_design_preflight`, `vpx_design_plan`, `vpx_design_compile`, `vpx_layout_overlay`, `vpx_check_clearance` and `vpx_validate_bindings` as thin, bounded tools over the existing CLI services. Read-only planning is default; compile requires explicit write authorization and an isolated run root. |
| AB-08 | Internal consistency validator | M | Cross-check hardware bindings against device IDs, scenario observations against switch/board names, layout shot graph against mechanism IDs, and generated object names for collisions. Report actionable `needs_evidence` diagnostics. |

**Phase B exit:** the Transformers draft can be produced from `design/*.json`
plus evidence without hand-writing coordinates, and mutating any linked ID is
caught before compile.

## Phase C — Mechanism and object coverage

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-09 | Slingshot and target bank devices | M | Add slingshot behavior to `rubber` (slingshot flag, kick strength, sensitivity), drop target, target bank, rollover and lane-change insert devices. Each emits native items, collections and audited handlers; layout colliders cover them. |
| AB-10 | Plunger, trough, ball serve and locks | L | Add autoplunger, shooter-lane entry/exit constraints, trough/serve kickers, ball lock devices and ball-inventory-aware script hooks. Design validation rejects a release below the plunger and a lane with no exit. |
| AB-11 | Lights, inserts, flashers and GI | M | Compiler creates native lights/flashers/inserts with state groups and material defaults from design data (no images required). Physics/collision unchanged. Collections expose lamp IDs for controller/DOF bindings. |
| AB-12 | Magnet, diverter, gate and toy mechanisms | L | Add typed recipes for magnet, diverter and moving toy primitives with declared travel/state and script events. Unsupported mechanisms fail closed with a diagnostic rather than silently omitting them. |
| AB-13 | Connected lane and elevation graph | L | Replace free-form obstacles with linked ramp/subway/orbit entities: entrances, exits, return lanes, elevation ranges and switches. Layout checking validates connectivity, overlap at same plane, and clearance. |
| AB-14 | Ramp/subway collision fidelity | M | Verify generated ramp width, wall heights, wire ramps and subway exit kickers against a static expected-shape fixture; add regression for the kick angle/speed and no ball-capture loop. |
| AB-15 | Pinball-parts binding into compile | L | Map design device IDs to a pinned local `pinball-parts` catalog entry, run existing `--vpw-parts` validation and import approved meshes/materials into the candidate without changing collision or hardware manifests. Record digest, attribution and license; refusal on hash mismatch. |

**Phase C exit:** a whitewood with slingshots, drop targets, trough, ball lock,
lights and a connected ramp/subway graph compiles and passes layout check; the
visual asset path stays optional and cannot change collisions.

## Phase D — Controller, rules and sound generation

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-16 | Hardware-to-controller codegen | L | Generate controller include/config and switch/coil/lamp bindings for an explicitly selected family (VPinMAME and Spike 3 profiles) from `design/hardware.json`. Validate with `--controller-adapter` and mocked input replay; no ROM is embedded. |
| AB-17 | Typed rules IR and script generator | L | Add a small rules model (modes, scoring, combos, timers, multiball, ball lock, skill shot) that deterministically emits VBScript. Central event-owner registry blocks duplicate handlers across rules, hardware and sound modules; extend the existing strip audit. |
| AB-18 | nFozzy/Fleep integration contract | M | When a local VPW donor is present, bind flippers/rubbers/slings to the donor physics and sound routines instead of duplicating them; record which functions and samples were exercised. Without a donor, emit the standalone fallback and mark the gap. |
| AB-19 | Audio, DOF, B2S/DMD manifests | M | Emit declarations/configuration for mechanical sound events, DOF/SSF, backglass and DMD when the profile asks for them; validate file existence and callback names, fail closed on missing dependencies. |

**Phase D exit:** a design with a declared hardware manifest produces a script
whose every switch/coil/lamp event has one owner and passes the static
controller adapter, with the donor physics path verified on a fixture.

## Phase E — Verification, runtime loop and orchestration

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-20 | Layout gate corrections | M | Replace pairwise "narrow lane" adjacency with measured lane widths and path connectivity; lane walls, plunger lane and wall corners stop producing false positives. Add positive/negative fixtures for each warning class. |
| AB-21 | External runtime runner | L | Optional isolated Windows worker launches an authorized candidate, injects the scenario inputs, captures script errors/screenshots/event traces/FPS and writes the digest-bound receipt already consumed by `--runtime-receipt`. No arbitrary manifest commands; timeout, process cleanup, NVRAM isolation. |
| AB-22 | Runtime-driven repair | M | Extend `--repair-plan` to map allowlisted runtime findings (missing handler, blocked shot, ball lost, wrong switch/coil binding) to design/script repairs with a three-attempt budget, protected-field diff and rollback on regression. |
| AB-23 | Single build orchestrator | L | `--build run` executes extract/plan/compile/layout/runtime/repair as isolated stages with cached receipts, stage limits, cancellation, max attempts and a final deterministic report. Runs offline; interactive MCPs are optional. |
| AB-24 | Evidence bundle and ledger | S | Write a compact sanitized build receipt linking input digests, design digest, candidate SHA-256, stage results, runtime observations and remaining unknowns. Keep private assets and logs out of shared artifacts. |

**Phase E exit:** one command takes an input pack to `playable prototype` or a
precise `needs evidence` report using real VPX execution on an authorized
disposable host; a broken lane or missing handler is detected and repaired or
stopped within budget.

## Phase F — Pilot, generalization and release

| ID | Work item | Size | Contract and acceptance |
| --- | --- | --- | --- |
| AB-25 | Transformers MTMTE LE shadow pilot | L | With the authorized manual and measurements, replace placeholder coordinates/scoring in `examples/design/transformers-mtmte-le.json`, run the full pipeline and record first-attempt pass rate, evidence requests, repairs, elapsed time and proxy count. Do not distribute restricted assets. |
| AB-26 | Held-out second machine | L | Repeat with a different machine family to measure generalization; compare against the first pilot without tuning to the held-out title. |
| AB-27 | Documentation, rights and release gate | M | Document supported layouts, missing mechanisms, evidence limits and rights handling. Public release requires the same independent approval and digest-bound playtest as the main release track; no auto-publication. |

**Phase F exit:** two machines have reproducible builds from complete input
packs, with honest reports of what was generated, substituted and left
unverified.

## Suggested milestones

| Milestone | Includes | Demonstrable result |
| --- | --- | --- |
| M1 — Facts to design | AB-01 to AB-08 | Manual page facts + photo measurements produce a validated design and compile command without hand-edited coordinates. |
| M2 — Full whitewood mechanics | AB-09 to AB-15 | Slingshots, trough, locks, lights, connected ramp/subway graph and optional catalog meshes compile with clean layout checks. |
| M3 — Rules and hardware | AB-16 to AB-19 | Declared machine hardware and rules generate an audited controller script with donor physics/sound hooks. |
| M4 — Closed loop | AB-20 to AB-24 | Bounded orchestrator runs compile → layout → real player scenario → receipt and repairs an allowlisted failure. |
| M5 — Pilot evidence | AB-25 to AB-27 | Two machine pilots recorded with evidence-grounded gaps and no overclaiming. |

## Cross-cutting rules (must not regress)

- The server stays read-only by default; every write remains opt-in, plan-bound,
  no-clobber and backup-protected.
- PDF parsing, Blender, PhotoCraft, ROM emulation and VPX run in separate
  processes or workers; the Rust server never executes table scripts or
  arbitrary manifest commands.
- Every generated object keeps a stable ID independent of display name, joined
  across evidence, native objects, script handlers and scenarios.
- Manual facts are evidence with provenance; conflicting facts stop the build
  with a requested measurement rather than a guess.
- No copyrighted manual page, private media, ROM, NVRAM or raw log enters
  public CI or shared reports.
- A successful static check, mock replay or skipped test never becomes a
  playable-prototype claim.
