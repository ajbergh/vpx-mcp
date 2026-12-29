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
| #118 | Roadmap status, unblock criteria and branch disposition |
| #119 | Doc-only merge policy and auto-label workflow |
| #120 | Typed rules IR compiler (`--rules-compile`) |
| #121 | Deterministic design plan assembler (`--design-plan`, AB-06 partial) |
| #122 | Target bank device recipe |
| #123 | Lane-change insert and slingshot wall sensitivity |

AB-09 static device recipes are complete: slingshot wall sensitivity, drop target, rollover (#115), target bank (#122), lane-change insert (#123) and rubber slingshot flag/force/threshold (PR #124).

## Partial deliveries to finish

| ID | Delivered | Remaining work | Unblock criteria | Owner inputs |
| --- | --- | --- | --- | --- |
| AB-11 | Playfield `light` (#116), lane-change insert (#123), `flasher` (#125) and `gi_group` device (this PR); lights emit circular on-state polygons in `Lamps`, flashers in `Flashers` | Insert state groups and material defaults | Remaining state-group/material-default fields compile without collision changes and expose IDs for controller/DOF bindings | Design owner: state-group/material fixture |
| AB-16 | Deterministic `HwSwitchNumber`/`HwCoilNumber`/`HwLampNumber` codegen (#117) | Controller include/config generation and validation against `--controller-adapter` with mock replay | Generated bindings pass controller-adapter/mock replay; unsupported families refuse; no ROM embedded | Maintainer: approved controller family fixture |
| AB-17 | Typed rules schema, `--rules-compile` generator, example rules fixture and unit tests (PR #120) | Integration into compiled table script; event-ownership audit across hardware/sound/rules modules | Rules module is wired into a compiled candidate and the existing strip audit covers generated rule handlers; runtime playback stays covered by AB-21 | None for static integration |
| AB-06 | Deterministic `--design-plan` assembler validating and writing machine/sidecar files from one plan input (PR #121) | Full expansion of reconciled manual facts and measurements into device recipes/anchors | Planner derives device instances/anchors from facts and measurements, not only packaging pre-declared devices; fixture proves zero hand-written coordinates | Design owner: reconciled manual extract and measurement fixture |

## Ready to start (no external owner input required)

| ID | Item | Blocker | Exact unblock criteria |
| --- | --- | --- | --- |
| AB-07 | Design preflight/plan/compile/clearance MCP tools | Not implemented; tool count docs/tests must update together | Tools pass MCP protocol smoke, tool inventory is reconciled, write-enabled compile requires explicit authorization |
| AB-10 | Full trough/ball-serve/lock lifecycle | Trough exists but disabled; lifecycle not wired | Script generation owns trough serve, drain, lock capture/release and multi-ball inventory; layout check recognizes trough/serve roles; tests cover lost-ball and second-ball paths |
| AB-13 | Connected lane/elevation graph | Free-form obstacles only | Layout schema links devices into named shots; connector validates entrances/exits/returns and elevation conflicts; fixture round-trips |
| AB-20 | Layout gate lane-width corrections | Pairwise clearance still flags wall-adjacent devices | Narrow-lane findings use measured lane widths and connectivity; fixtures cover shooter lane, ramp lane and wall corner |
| AB-24 | Evidence bundle and ledger | No sanitized bundle writer | Build receipt links input, design and candidate digests plus stage results and unknown list; private content stays out of shared artifacts |

## Blocked on external owner inputs

| ID | Item | Blocked on | Owner inputs needed | Exact unblock criteria |
| --- | --- | --- | --- | --- |
| AB-12 | Magnets, diverters and moving toys | `vpin 0.42` has no magnet game item; supported subset not selected | Maintainer: choose supported subset and native representation | At least one typed diverter/toy fixture compiles with handlers and layout clearance; unsupported device refusal documented |
| AB-15 | Pinball-parts import into compile | `--vpw-parts` is read-only; requires local catalog/assets root | Maintainer: pinned `pinball-parts` checkout and redistribution-approved assets | One compile imports a validated mesh/material without changing collisions or hardware manifests; digest/attribution/license recorded; hash mismatch refuses |
| AB-18 | nFozzy/Fleep donor integration | Only lifecycle hook exists; no local donor in CI | Maintainer: authorized local VPW resource root and donor fixture | Generated strip binds donor physics/sound functions without duplicate handlers and records exercised functions/samples; standalone fallback explicit |
| AB-19 | Audio/DOF/B2S/DMD manifests | No generator or validation | Maintainer: target profile list and allowed dependency names | Codegen emits validated declarations/config for the selected profile and fails closed on missing files or unknown callbacks |
| AB-21 | External VPX runtime runner | No isolated runtime worker on CI | Maintainer: disposable Windows host with VPX build >= 7328, clean NVRAM and allowed candidate digest | Runner boots authorized candidate, injects scenario inputs, captures errors/screenshots/traces/FPS and writes a receipt accepted by `--runtime-receipt` |
| AB-22 | Runtime-driven repair | Depends on AB-21 and failing playtest fixture | Runtime host and fixture from AB-21 | Allowlisted runtime findings map to design/script repairs with three-attempt budget, protected-field diff and rollback receipt |
| AB-23 | Single build orchestrator | Depends on AB-06, AB-15, AB-21 and AB-22 | Stable outputs from those items | One `--build run` executes isolated stages offline with cancellation, limits and deterministic final report |
| AB-25 | Transformers MTMTE LE pilot | Manual PDF unavailable; placeholder coordinates/scoring | Owner: authorized manual, page measurements, overhead photo and output profile | Complete input pack produces measured design, candidate, layout report and runtime receipt; pilot metrics recorded |
| AB-26 | Held-out second machine | Needs a second authorized machine pack | Owner: second machine manual, measurements and rights | Same pipeline succeeds without title-specific tuning; generalization results recorded |
| AB-27 | Documentation, rights and release gate | Depends on AB-21..26 and approval | Maintainer: rights inventory, supported-layout list and approver | Supported layouts, limitations and rights gates documented; independent digest-bound playtest and approval recorded |

## Resumable next-steps checklist

1. Completed in-flight slices:
   - [x] Rubber slingshot behavior (flag, kick strength, threshold; PR #124).
   - [x] Flasher device recipe (PR #125).
   - [x] GI light group device recipe (this PR).
2. Design plan and rules follow-up:
   - [x] Deterministic `--design-plan` assembler with staged validation and no-clobber publication (AB-06 partial, PR #121).
   - [ ] Expand reconciled facts and measurements into device instances/anchors and report reused/generated/unresolved assemblies.
   - [ ] Wire the generated rules module into the compiled table script and extend event-ownership auditing.
3. Static work that can start immediately:
   - [ ] AB-20 lane-width layout gate with positive/negative fixtures.
   - [ ] Finish AB-16 controller-adapter validation with a mock trace.
   - [x] AB-06 `--design-plan` synthetic fixture assembler (partial; fact/measurement expansion remains).
   - [ ] AB-07 MCP wrappers with the tool-inventory updates.
   - [ ] AB-24 evidence bundle.
4. Request external inputs in parallel:
   - [ ] Authorized Transformers MTMTE LE manual and measurements (AB-25).
   - [ ] Pinned `pinball-parts` checkout and asset root (AB-15).
   - [ ] Disposable VPX runtime host (AB-21).
5. Runtime-dependent work after inputs exist:
   - [ ] AB-21 runner, AB-22 repair, AB-23 orchestrator, then AB-25/26 pilots and AB-27 release gate.
6. Keep each phase in its own branch and PR; request sub-agent review, fix findings, then squash-merge on green CI (doc-only PRs may use the fast path).

## Branch disposition

All autonomous work branches have merged PRs:

- `feat/autonomous-phase-0-foundation` → PR #112 (merged as `ecccadd`).
- `feat/autonomous-phase-a-manual-evidence` → PR #113 (merged as `de55337`).
- `feat/autonomous-phase-b-design-spec` → PR #114 (merged as `ab3d954`).
- `feat/autonomous-phase-c-mechanisms` → PR #115 (merged as `e387299`).
- `feat/autonomous-phase-c-lights-trough` → PR #116 (merged as `886f05a`).
- `feat/autonomous-phase-d-controller-codegen` → PR #117 (merged as `3b2473d`).

Because GitHub squash-merges rewrite commits, these local branches were not ancestors of `main` even though their PRs were merged. The local branches and worktrees were therefore removed after verifying each PR's merged state and clean worktree.

Current in-flight work: `feat/autonomous-phase-c-gi-group` (AB-11 GI group slice). Merge or close it before starting the next phase from current `origin/main`.

For future phase work, create a fresh branch from current `origin/main` (for example `feat/autonomous-phase-e-orchestrator`) rather than reusing any old branch.
