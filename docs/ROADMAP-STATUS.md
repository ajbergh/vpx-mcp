# Autonomous build roadmap status

[Autonomous build roadmap](AUTONOMOUS_BUILD_ROADMAP.md) · [Review and gap analysis](AUTONOMOUS_BUILD_REVIEW.md)

Snapshot after Phase 0–D partial delivery. Merged with review and green CI:

| PR | Content |
| --- | --- |
| #112 | Whitewood object recipes (bumper, spinner, ramp, subway), review and roadmap |
| #113 | Phase A: manual extract validation, evidence reconciliation, input-pack and evidence-register commands |
| #114 | Phase B: hardware/layout/mechanism/scenario schemas and `--design-check` cross-reference validation |
| #115 | Phase C: slingshot, drop target and rollover devices |
| #116 | Phase C: playfield light and trough devices |
| #117 | Phase D: deterministic controller binding helpers from `hardware.json` |

## Remaining blocked items

| ID | Item | Blocked on | Owner inputs needed | Exact unblock criteria |
| --- | --- | --- | --- | --- |
| AB-06 | `--design-plan` expands facts, measurements and parts into `machine.json` + sidecars | No planner implementation; requires a settled input contract from AB-01..05 | Design owner: one reconciled manual extract, measurement evidence and a complete `design/hardware.json`/`layout.json` for one reference machine | Command emits valid `machine.json`, hardware/layout/mechanism/scenario files for a fixture with stable IDs, zero unresolved references and a dry-run unresolved list; rejects conflicting facts |
| AB-07 | Design preflight/plan/compile/clearance MCP tools | CLI-only services exists; MCP registration and tool-count reconciliation not done | Maintainer: approval to change the tool inventory and update `README.md`/`CAPABILITIES.md`/inventory tests | New tools pass MCP protocol smoke, tool inventory snapshot is updated, write-enabled compile still requires explicit authorization |
| AB-10 | Full trough/ball-serve/lock lifecycle | Trough device exists but is disabled and not wired to the ball lifecycle or shot graph | Design owner: trough geometry, ball count, serve timing and lock behavior for a fixture | Script generation owns trough serve, drain, lock capture/release and multi-ball inventory; layout check recognizes trough/serve roles; tests cover lost-ball and second-ball paths |
| AB-12 | Magnets, diverters and moving toys | `vpin 0.42` has no magnet game item and no typed diverter/toy recipe; physics/state model not defined | Maintainer: decide supported subset, native object representation and script event contract | At least one typed diverter or toy fixture compiles, emits handlers, passes layout clearance and has a documented unsupported-device refusal |
| AB-13 | Connected lane/elevation graph | Free-form obstacles; no entrance/exit/shot linkage model | Design owner: a layout fixture with ramp/subway entrances, exits, returns and switch locations | Design schema links devices into named shots; layout check reports connectivity and elevation conflicts without self-collision warnings; fixture round-trips |
| AB-15 | Pinball-parts import into compile | `--vpw-parts` is read-only and needs a pinned local catalog and assets root; no local checkout in CI | Maintainer: pinned `pinball-parts` checkout and asset root with redistribution-approved parts | One design compile imports a validated mesh/material without changing collisions or hardware manifests; digest/attribution/license recorded; hash mismatch refuses |
| AB-17 | Typed rules IR and script generator | Generated script only handles lifecycle, scoring pings, bumpers, spinners, rollovers, slingshots and subway exits | Design owner: rules fixture (modes, combos, timers, multiball, locks) and event ownership expectations | Rules compile deterministically with one event owner per handler, no duplicate declarations and audit coverage for generated handlers |
| AB-18 | nFozzy/Fleep donor integration | Donor hook exists for the table lifecycle only; no local VPW donor in CI | Maintainer: authorized local VPW Basic/reference resource root and a donor fixture | Generated strip binds donor physics/sound functions without duplicating handlers and records which functions/samples were exercised; standalone fallback remains explicit |
| AB-19 | Audio/DOF/B2S/DMD manifests | No generator or validation for these external dependencies | Maintainer: target profile list and allowed dependency names for the build | Codegen emits validated declarations/configuration for the selected profile and fails closed on missing files or unknown callbacks |
| AB-20 | Layout gate lane-width corrections | Current pairwise clearance flags wall-adjacent devices; no measured lane-width model | Maintainer: agreed definition of a lane and fixture examples (shooter lane, ramp lane, wall corner) | Narrow-lane findings use measured lane widths and connectivity; positive/negative fixtures cover each warning class; old false positives disappear |
| AB-21 | External VPX runtime runner | No isolated runtime worker on CI; VPX/PinMAME execution is prohibited in repository CI | Maintainer: authorized disposable Windows host with VPX build ≥ 7328, clean NVRAM and allowed candidate digest | Runner boots an authorized candidate, injects scenario inputs, captures errors/screenshots/traces/FPS and writes a digest-bound receipt accepted by `--runtime-receipt` |
| AB-22 | Runtime-driven repair | Repair plan only handles allowlisted static layout fields | Runtime worker from AB-21 and a failing playtest fixture | Allowlisted runtime findings map to design/script repairs with three-attempt budget, protected-field diff, rollback on regression and a receipt |
| AB-23 | Single build orchestrator | No stage orchestrator in CLI | Stable outputs from AB-06, AB-15, AB-21 and AB-22 | One `--build run` command executes extract/plan/compile/layout/runtime/repair stages isolated and offline, with cancellation, stage limits and deterministic final report |
| AB-24 | Evidence bundle and ledger | No sanitized bundle writer | Agreed receipt schema and locations for private logs/assets | Build receipt links input, design and candidate digests plus stage results and remaining unknowns; private content stays out of shared artifacts |
| AB-25 | Transformers MTMTE LE pilot | Manual PDF was unreachable during construction; layout uses placeholder coordinates and scoring | Owner: authorized manual PDF, page measurements, overhead photo and output profile | Complete input pack produces a measured design, compiled candidate, layout report and runtime receipt; pilot records first-attempt success, repairs, time and proxy count |
| AB-26 | Held-out second machine | Needs a second authorized machine pack | Owner: second machine's manual, measurements and rights | Same pipeline succeeds on the second machine without title-specific tuning; generalization results recorded |
| AB-27 | Documentation, rights and release gate | Depends on AB-21..26 and release approval | Maintainer: rights inventory, supported-layout list and release approver | Supported layouts, limitations and rights gates documented; independent digest-bound playtest and approval recorded; no auto-publication |

## Resumable next-steps checklist

1. Start with static work that has no external dependency:
   - [ ] Implement `--design-plan` (AB-06) with a synthetic fixture.
   - [ ] Add MCP wrappers (AB-07) only after reconciling the tool inventory docs/tests.
   - [ ] Add typed rules generation (AB-17) using the existing strip audit.
2. Prepare owner-supplied inputs in parallel:
   - [ ] Obtain the authorized Transformers MTMTE LE manual and measurements (AB-25).
   - [ ] Pin a local `pinball-parts` checkout and asset root (AB-15).
   - [ ] Provide a disposable VPX runtime host (AB-21).
3. Build runtime-dependent items only after the host and receipts exist:
   - [ ] Layout gate lane-width model (AB-20) can be done earlier with fixtures.
   - [ ] Runtime repair (AB-22) and orchestrator (AB-23).
   - [ ] Pilot AB-25, held-out AB-26, release gate AB-27.
4. Keep each phase in its own branch and PR; request sub-agent review, fix findings, then squash-merge on green CI.

## Branch disposition

All autonomous work branches have merged PRs:

- `feat/autonomous-phase-0-foundation` → PR #112 (merged as `ecccadd`).
- `feat/autonomous-phase-a-manual-evidence` → PR #113 (merged as `de55337`).
- `feat/autonomous-phase-b-design-spec` → PR #114 (merged as `ab3d954`).
- `feat/autonomous-phase-c-mechanisms` → PR #115 (merged as `e387299`).
- `feat/autonomous-phase-c-lights-trough` → PR #116 (merged as `886f05a`).
- `feat/autonomous-phase-d-controller-codegen` → PR #117 (merged as `3b2473d`).

Because GitHub squash-merges rewrite commits, these local branches were not ancestors of `main` even though their PRs were merged. The local branches and worktrees were therefore removed after verifying each PR's merged state and clean worktree. No unmerged feature work remains.

For future phase work, create a fresh branch from current `origin/main` (for example `feat/autonomous-phase-e-orchestrator`) rather than reusing any old branch.
