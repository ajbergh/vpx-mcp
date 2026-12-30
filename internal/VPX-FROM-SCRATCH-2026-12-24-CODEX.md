# Codex prompts for building VPX tables from scratch

[Engineering roadmap](VPX-FROM-SCRATCH-2026-12-24.md) · [Existing release roadmap](ROADMAP.md) · [Runtime protocol](RUNTIME_VALIDATION.md)

## Start or resume the entire roadmap

Paste this block into Codex from the ajbergh/vpx-mcp checkout. The phase numbers are local identifiers, independent of GitHub PR numbers.

```text
Work autonomously through all twelve phases in docs/VPX-FROM-SCRATCH-2026-12-24.md.
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md in full and follow its execution contract.
Start at the first unfinished phase whose dependencies are satisfied. Implement,
test, commit, push, open the PR, monitor CI, repair failures and automatically
squash-merge each eligible implementation PR. Verify the merge, update your
checkout and immediately continue to the next eligible phase in the same run.
Do not wait for routine confirmation or stop after a plan, commit, PR or merge.
Resume existing work before creating branches. Continue independent work when
one phase is blocked. Stop only when all evidence is complete or no authorized
work can advance. Report merged PRs, observed results and precise blockers.
```

## VPW build defaults

Read the roadmap sections “Start with local VPW resources” and “Default physics and mechanical sound” before every phase. Prefer the local VPW Basic example and compatible same-manufacturer VPW components. Include nFozzy physics and Fleep mechanical effects from the supplied resources. Keep the full example as a feature reference and blank as an explicit control. Do not change source tables, publish private content or run donor scripts while indexing. When local packs are missing, continue with synthetic tests and other independent work. Keep real VPW acceptance pending.

## Execution contract

1. **Recover state.** Read applicable AGENTS.md, both roadmaps, active workflows and project instructions. Fetch origin/main. Check local changes, existing branches, open and merged PRs, and the progress table below. Preserve unrelated work using a clean worktree. If these prompts only exist on a docs branch, read them there and branch implementation from current main. Do not merge the docs PR as part of this loop.
2. **Choose work.** Use the lowest eligible phase number. A phase depends on evidence for its prerequisites. If a dependency is blocked, continue other eligible phases. Track partial implementations separately from accepted work. Use the proposed branch names below or resume the matching existing PR. Only merge implementation PRs you own for this roadmap in ajbergh/vpx-mcp. Keep companion repositories read-only unless separately authorized.
3. **Implement.** Inspect the current code before editing. Write a failing regression or acceptance test, implement the smallest coherent change and update user docs, examples and tool schemas. Preserve reviewed writes, non-overwrite semantics and existing release gates. Use original or authorized fixtures. Keep private assets and execution off public CI. Use the existing development guide and workflow as the command source.
4. **Validate.** Run targeted tests, cargo fmt --check, cargo test --locked, cargo build --release --locked and the relevant release-binary smoke tests from docs/DEVELOPMENT.md. Run applicable workflow lint and platform tests. Record exact commands, outcomes and unavailable dependencies. A mock, skipped job or parser pass cannot prove runtime behavior.
5. **Commit and open.** Make focused commits, stage only intended files, push the feature branch and open a non-draft PR against main. Include phase ID, dependencies, acceptance evidence, remaining risks and rollback. Update this table in the implementation PR with the PR link and evidence. If the prompts are pending review, keep progress in the PR body until the file lands. Preserve the separately maintained RC ledger.
6. **Monitor and merge.** Inspect checks for the current PR head, required reviews, unresolved requests and mergeability. Read failure logs, fix the root cause, push and recheck. Refresh against main when necessary. Never weaken tests, bypass protections, self-approve, force-push or merge unrelated changes. Check that expected workflows actually ran. When acceptance evidence and required checks are green and GitHub permits the merge, squash-merge automatically with the verified head SHA. If the repo requires a merge queue, enqueue and monitor the result.
7. **Continue.** Verify the merged state and resulting commit on origin/main. Check post-merge CI, address regressions and immediately start the next eligible phase. If a review, external worker, private input or human playtest is unavailable, record exactly what is missing, keep the affected PR open and advance independent phases. Avoid repeating identical failed operations. The next run must reconcile the ledger with GitHub before resuming.
8. **Finish.** Close out with a tested documentation PR recording merged SHAs, scenario evidence and remaining limitations. Do not declare completion while mandatory evidence is missing. A release tag, public binary release or distribution of third-party assets requires separate authorization.

## Progress

Update rows as evidence arrives. A merged PR is verified through GitHub. Use pending, active, blocked or accepted with a link to the PR and its evidence.

| Phase | Dependency | State | PR and evidence |
|---|---|---|---|
| 01 · Capability baseline | Existing repository | Accepted | [#45](https://github.com/ajbergh/vpx-mcp/pull/45) (`c4526c9`) · `--vpin-differential` (VPin 0.42.0 vs VPXTool 0.40.6 / VPin 0.43.1) reports no field-level mismatch on generated 1072/1080 fixtures, read-only `--vpw-resources-doctor` with synthetic absent/renamed/incompatible variants, live tool inventory 144/134/10 reconciled in README and CAPABILITIES. Real VPW package acceptance pending. |
| 02 · Known-good runtime control | Existing Lab | Accepted (static gate) | [#46](https://github.com/ajbergh/vpx-mcp/pull/46) (`193196e`) · `--runtime-control` digest-bound candidate retrieval and manual checklist gate for RC-05/06/09/17/19, validated with generated fixtures. Runtime evidence pending: no VPX Editor MCP, no approved disposable worker launch, no licensed VPW package, no downloaded Lab bundle, no independent human tester. |
| 03 · VPW starter and blank compiler | 01 | Accepted | [#47](https://github.com/ajbergh/vpx-mcp/pull/47) (`a6600ed`) · design compiler `--design-compile` with schema v1, 1072/1080 bootstrap, ownership manifest and profile diagnostics. Real local VPW package validation found and fixed the Basic-variant classification; a real `vpw-basic` compile stages a byte-identical donor copy and a new 1080 candidate. |
| 04 · Playable strip with nFozzy and Fleep | 03 | Accepted (generation) | [#49](https://github.com/ajbergh/vpx-mcp/pull/49) (`18b5415`) · typed strip devices, generated ball-lifecycle/scoring/input handlers, named collections and script audit. [#54](https://github.com/ajbergh/vpx-mcp/pull/54) (`fe47bf8`) fixed clearance/role/audit/receipt defects, [#55](https://github.com/ajbergh/vpx-mcp/pull/55) (`fd275d1`) hooks the strip into a donor lifecycle (`StripInit`/`StripKeyDown`/`StripKeyUp` forwarded from the donor's own `Table1_*`) with block-scoped name analysis. Real VPW Basic 1.7.1 strip compiles: 10 items, 3 collections, 90,226 script bytes, MAC verified, clean audit. Structural assertions only: no player launched. [#62](https://github.com/ajbergh/vpx-mcp/pull/62) fixes the three defects the first real player sessions found: plunger `speed_pull`/`speed_fire` were `0.5` instead of vpinball's `5.0`/`80.0`; the release kicker captures its ball again until it is switched off after the kick (`Enabled = False`); and a design whose ball release is not above the plunger is now refused. Open: the example lane has no exit into the playfield, and a nominal plunge lifts the ball about 735 VPU against a 1288 VPU lane. |
| 05 · Runtime receipts | 02, 04 | Accepted (importer) | [#51](https://github.com/ajbergh/vpx-mcp/pull/51) (`2829ebf`) · read-only `--runtime-receipt` scenario/receipt importer (stale hashes, crash, timeout, missing observation, injected diagnostics). [#57](https://github.com/ajbergh/vpx-mcp/pull/57) added the `source: player` guard. **Visual Pinball 10.9 build 7328 is the minimum supported build and every newer 10.9 build is accepted**; the report exposes `minimum_player_build`/`scenario_player_build`/`receipt_player_build`, and `VPX_PLAYER_EXE` resolves `controller.vbs` from the player's `scripts` folder. **First real player session recorded**: a blank-profile strip candidate played on `VPinballX_BGFX64.exe` (banner build 7482, above the 7328 floor) returned `replay_verified`; scenario, receipt, request, report and a README that states each step's limits are committed under `examples/runtime/strip-boot-and-input/`. The session proves the candidate loads, keeps the player alive and creates its window without a script-error dialog; a separate probe capture shows the rendered playfield. It does **not** prove key delivery or anything about the ball. Later probes in the same session added script telemetry (`-c1`/`GetCustomParam`, file writes), the 10.9 key codes (Enter = `PlungerKey`, Space = centre nudge, Right Shift needs scan `0x36`), the focus requirement, and four strip defects (plunger strength 0.5, kicker recapture, release position, no lane exit). Still missing: score, drain, trough and second-ball observations, physics or sound evidence, and a worker that runs inside CI. |
| 06 · Evidence intake | 01 | Accepted | [#48](https://github.com/ajbergh/vpx-mcp/pull/48) (`e89d56e`) · `--evidence-check` planar registration with swapped-landmark, wrong-scale and ambiguous-switch detection plus measurement requests. VPW table ranking and catalog index deferred to phase 09. |
| 07 · Layout and clearance | 04, 06 | Accepted (static gate) | [#50](https://github.com/ajbergh/vpx-mcp/pull/50) (`9af8a51`) · `--layout-check` clearance, elevation-aware crossings, reversed gates, shot graph and SVG overlay. No 2D-versus-VPX trace, nFozzy zone recomputation, ramps or wireforms yet. |
| 08 · Controller adapter | 05, 06 | Accepted (static gate) | `--controller-adapter` validates a hardware manifest (ROM, platform, includes, switch/coil/lamp numbering, binding targets, disabled coils, callbacks, trough against balls in play, drain binding) and replays declared mock inputs into a trace flagged `synthetic`. `--runtime-receipt` rejects any receipt whose `source` is not `player` (`synthetic_source`), so a mock trace cannot verify a scenario. PinMAME probe, player launch and generated trace comparison pending: no licensed ROM run, no approved worker session. |
| 09 · VPW component reuse and Blender | 06, 07 | Accepted (catalog and Blender slices) | `--vpw-parts` resolves placements from a pinned catalog: alias lookup with VPW preference and ambiguity reporting, original digest check, mesh bounds/triangle validation through the mesh asset loader, dependency resolution, attribution check, deduplication and one collision owner per surface; the planner opens no table so collision and hardware stay unchanged. `--blender-jobs` adds typed background Blender jobs: `plastic_extrusion`, `wire_sweep` and a `neutral_proxy` box in VPX coordinates, one deterministic script, headless `--background --factory-startup` run with a timeout, mesh validation (8 MiB ceiling, triangle budget, `expect.size`/`expect.origin`, signed-volume winding, UV seam and degenerate-texture counts) and an asset receipt (Blender version, script and mesh digests, bounds, volume, attribution, licence, `collision_unchanged`). Measured with Blender 5.3.1 headless: 200×100×6 plastic → 12 triangles, volume 120000 VPU³; mirrored job → bounds `-300…-100`, still outward; wire radius 3 → 44 triangles; proxy 40×30×20 → 12 triangles, 12 seam edges, volume 24000 VPU³; three runs byte-identical. `sandraschi/blender-mcp` installed from a pinned commit for interactive previews. Outstanding: pinned catalog with licences, sculpt proxies, generated assets wired into a build (phase 11). |
| 10 · Automated repair | 05, 07, 08 | Accepted (static gate) | `--repair-plan` repairs allowlisted numeric device fields from the layout check (narrow lane, overlap, reversed gate, invalid pivot) with a three-repair budget, signature-improvement check, rollback, protected-field comparison and a non-overwriting destination; repeated signature, unrepairable issue and budget exhaustion stop safely. Repair of runtime findings stays blocked on real player evidence. |
| 11 · Art and optimization | 09, 10 | Accepted (PhotoCraft and CinemaGI lightmap slices) | `--photocraft-recipe` drives `photocraft-cli mcp --headless` (MCP on stdio) for headless photo editing of playfield masters and reference art: a typed recipe of 1..32 engine commands below a read root, one derived image in a fresh write root, a catalogue check with the document open, and a receipt (engine version, recipe/master/derived digests, document history, `input_unchanged`); the master is never written. Measured with PhotoCraft 0.24.6: a 64×48 master → `image.imageSize` + `image.adjustments.levels` → 32×24 PNG, history `["Open","Image Size","Levels"]`, master bytes unchanged. `--cinemagi-plan` generates and audits the host side of baked light (the VLM + CinemaGI method, recorded in [CINEMAGI.md](../docs/CINEMAGI.md)): from a typed lighting plan (lamp binds, part and mover-shell layers, air sheets, lenses, table lights, the manual's lamp table, answerable exceptions) it emits the deterministic `Sub GcBindAll()` block with the guide's fade defaults, checks the runtime script's limits and silent failure modes (256 binds, 64 part layers per lamp, 4 air/4 lenses per lamp, 1001 table lights, one bind per key, RGB needs three lamps, no double tint, manual audit), and with `--host-script` lints the host script lexically (`ChangedLamps` once, `GcInit` once, `GcFrame`, `GcInput`, `GcApply`, `GcLevel`/`GcBindAll`/`GcFollow`). Measured: `examples/cinemagi/strip-lighting.json` + `host-hooks.vbs` pass, 15-line block sha256 `69257e61…`, order-independent and byte-stable. Outstanding: the bake itself (Cycles/LuxCore renders, layers and insert moulds need the table's media and an RTX card), permitted mechanical sound assets, materials, POV, texture budgets, lamp/flasher state comparisons, performance measurements and the listening checklist. |
| 12 · Blind pilot and release | 10, 11 | Pending | Not implemented; needs a held-out input pack and independent approval. |

Progress detail, merged commits, observed test evidence and the exact blockers are
recorded in [VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md](VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md).

## Individual phase prompts

Each block can start or resume the workflow. Follow the execution contract above through subsequent phases.

### 01 · Capability baseline

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 01.
Prerequisites — Existing repository
Suggested branch — feat/scratch-01-baseline

Objective
Compare both locked VPin paths on root, Lab and generated 1080. Record item names, counts, dimensions, drag points, asset hashes, materials, collections, effective script and integrity. Reconcile README. Add missing-field and unsupported-version tests. Inventory local VPW resources with a read-only doctor command. Test absent, renamed and incompatible Basic variants using synthetic fixtures.

Implementation
Trace Cargo.lock, Cargo.toml, vendor/vpxtool, src/project.rs and the live MCP handshake. Build a differential test harness using native reads and the embedded tool. Compare semantic fields before and after assembly.

Acceptance evidence
Report the first field-level mismatch with fixture and reader versions. Preserve unknown fields. Pin a regression before any dependency change. Generate the README tool count from the verified inventory.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 02 · Known-good runtime control

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 02.
Prerequisites — Existing Lab
Suggested branch — feat/scratch-02-runtime-control

Objective
Complete deployment-context candidate retrieval and manual checklist under RC-05/06/09/17/19. Try VPX Editor MCP against a copy, capture boot errors on a deliberately failing original fixture and verify no mutation. If Lab fails, preserve the failure as a regression. Capture a separate VPW Basic boot and dependency baseline on an authorized copy. Keep Lab results independent.

Implementation
Read docs/RUNTIME_VALIDATION.md and the Engineering Lab PLAYTEST.md in ajbergh/vpx-example-table. Bind the deployment receipt to the downloaded Lab candidate. Use an approved disposable Windows environment and a separate editor copy.

Acceptance evidence
Record the actual editor/player versions, boot outcome, launch and drain observations, input/output digests and independent checklist status. Reject a mismatched download. Leave manual sign-off pending until a tester supplies it.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 03 · VPW starter and blank compiler

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 03.
Prerequisites — 01
Suggested branch — feat/scratch-03-compiler

Objective
Add schema, manifest ownership and validated empty 1072 bootstrap, then a tested 1080 constructor. Use fresh run directories. Compile, assemble and reopen twice with stable semantic output. No donor file for blank builds. Never overwrite sources. Reject unsupported format combinations. Implement vpw-basic by default, vpw-modules on explicit selection and blank for controls. Apply the no-donor requirement only to blank builds. Verify offline staging, source immutability, changed hashes and missing-resource diagnostics.

Implementation
Extend src/table_create.rs and src/project.rs with a versioned machine model, stable IDs, deterministic ordering, ownership checks and a new output per attempt. Keep src/sequence_plan.rs and script patch limits intact.

Acceptance evidence
Test repeated builds from a clean directory, a malformed design, unsupported fields, a conflicting manual edit and an existing destination. Compare semantic snapshots and verify the MAC after reopening.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 04 · Playable strip with nFozzy and Fleep

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 04.
Prerequisites — 03
Suggested branch — feat/scratch-04-playable-strip

Objective
Add table bounds, slope, glass, flipper geometry, power, rubber, plunger, gate, trigger, drain, ball release, one scoring target and standalone script. Generate named collections and events. Test 400 items and a 250 KiB synthetic script separately for throughput. Wire the supplied nFozzy physics and Fleep mechanical events into a second VPW build of the strip. Retain a standalone blank control. Reject duplicate handlers and stale demo references.

Implementation
Generate an original ROM-free layout using the compiler. Separate the ball lifecycle, scoring and input handlers. Trace each generated object back to its design ID.

Acceptance evidence
Assert a single ball release, scoring once per intended hit and the next ball after drain. Include a missing-handler regression, script audit and measured scale-test output. Reserve runtime certification for phase 05.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 05 · Runtime receipts

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 05.
Prerequisites — 02, 04
Suggested branch — feat/scratch-05-runtime-receipts

Objective
Convert the Lab checklist into scenario data. Capture logs, timed inputs and screenshots in a disposable Windows worker. Reject stale hashes, crashes and missing observations. Prove a complete game cycle on the newly generated strip. Compare flipper center/tip trajectories, catches and rebounds. Verify positional sound dispatch, simultaneous balls and loop termination on the VPW candidate.

Implementation
Build a separate runner and a read-only receipt importer. Model input, observation, deadline and result explicitly. Bind player, includes, effective script, scenario and candidate hashes. Keep process launch out of the MCP server.

Acceptance evidence
Exercise timeout, stale script, missing observation, crash and successful replay fixtures. Record a real launch, flipper response, score, drain and second ball. Distinguish injected diagnostics from unmodified gameplay.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 06 · Evidence intake

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 06.
Prerequisites — 01
Suggested branch — feat/scratch-06-intake

Objective
Manual OCR and BOM, photo registration, timestamps, confidence overlays and measurement requests. Use a known synthetic board photographed at angles. Detect a swapped landmark, wrong scale and a deliberately ambiguous switch. Index supplied VPW tables by manufacturer, platform, era, BOM aliases and geometry. Produce ranked reusable components with source hashes, permissions and rejected alternatives.

Implementation
Normalize Docling output, FFmpeg source timestamps and OpenCV transforms into evidence records. Support manual entry without those tools. Preserve original bytes, page/crop provenance and confidence.

Acceptance evidence
Test rotated rows, glare, nonuniform frame timing, per-plane height and held-out landmarks. Return an actionable measurement request for a critical unknown instead of silently filling it.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 07 · Layout and clearance

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 07.
Prerequisites — 04, 06
Suggested branch — feat/scratch-07-geometry

Objective
Implement SVG and readback overlays, clearance and shot graph. Add walls, rubber, posts, slings, gates, targets, ramp profiles and wireforms. Catch narrow lanes, impossible underpasses and double collisions. Compare one offscreen 2D trace with VPX. Recompute nFozzy correction zones, rubber collections and sling endpoints after layout changes. Reject incorrect pivots and overlapping colliders.

Implementation
Generate collision and visual overlays independently from design and reopened output. Evaluate ball radius, uncertainty, height under ramps, moving envelopes and directed gates.

Acceptance evidence
Add a passable lane and a pinched twin, a false crossing at separate elevations and a reversed gate. Report minimum clearance, offending IDs and annotated crops. Record 2D versus VPX discrepancies separately.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 08 · Controller adapter

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 08.
Prerequisites — 05, 06
Suggested branch — feat/scratch-08-controller

Objective
Implement hardware schema, private PinMAME probe, standalone mock and first VPM template. Reproduce credit → start → eject → shooter → scoring switch → drain → next ball. Wrong polarity, missing ROM and disabled coil must produce distinct failures. Merge the target controller bindings with starter events exactly once. Test that donor ROM identity, rules and output callbacks cannot leak into the generated project.

Implementation
Model electrical polarity, logical switch state, emulator numbering, coils, lamps and ball inventory. Generate validated callbacks. Run an explicit mock in CI and a separate private probe against an authorized set.

Acceptance evidence
Test a startup fault, missing include, inverted opto, jammed trough and duplicate callback. Match a time-ordered trace to the actual player session. Exclude private ROM bytes, NVRAM and raw logs from commits.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 09 · VPW component reuse and Blender

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 09.
Prerequisites — 06, 07
Suggested branch — feat/scratch-09-parts

Objective
Build catalog index, aliases, part placement, plastic extrusion, wire sweep and mesh validator. Test a post, flipper, ramp and custom sculpt proxy. Confirm that enabling visuals leaves the collision and hardware manifests unchanged. Prefer matching same-manufacturer VPW parts before Blender generation. Resolve complete dependency sets. Test duplicate names, missing textures, incompatible dimensions, deduplication, credit tracking and original hash preservation.

Implementation
Implement typed background Blender jobs with a pinned catalog and asset receipts. Resolve aliases, pivots, units, handedness, material dependencies and attribution. Support interactive MCP previews independently.

Acceptance evidence
Check mirrored transforms, ambiguous aliases, UV seams, oversized meshes and unavailable optional assets. Compare exported bounds against landmarks and verify exactly one collision owner per physical surface.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 10 · Automated repair

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 10.
Prerequisites — 05, 07, 08
Suggested branch — feat/scratch-10-repair

Objective
Classify failures, edit only relevant typed fields, regenerate downstream stages, rerun affected scenarios and full final suite. Stop on repeated signatures, lack of improvement or budget exhaustion. Never change expected test outcomes to pass. Repair broken bindings locally. Keep locked donors immutable. A changed donor digest requires fresh selection and validation. Never disable physics or sound assertions to achieve a pass.

Implementation
Implement the coordinator with versioned stage inputs, replayable attempts, rollback and an explicit allowlist of editable fields. Start with a pinched lane, disconnected sensor and absent drain binding.

Acceptance evidence
Allow at most three repairs after the first build. Preserve failing traces, prove unchanged tests and protected fields, and verify that a repeated failure or missing evidence stops safely. Run final scenarios from a clean build.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 11 · Art and optimization

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 11.
Prerequisites — 09, 10
Suggested branch — feat/scratch-11-art

Objective
Add PhotoCraft recipes, permitted mechanical sound assets, materials, POV, optional lightmap export, texture budgets and performance measurements. Compare all lamps off/on, single lamp, GI and flasher states. Confirm final uninstrumented behavior again. Verify Fleep coverage and routing with a listening checklist. Report reused versus generated assemblies, attribution and assets excluded from distribution.

Implementation
Create a derived visual build from an immutable unbaked master. Scope PhotoCraft jobs to private roots. Compare optional Lightmapper exports for geometry, script and asset drift. Use only authorized media.

Acceptance evidence
Record matched-camera comparisons, frame times, memory and attribution. Reject unintended physics changes and stale receipts. Retest the final candidate after optimization. Report unavailable optional integrations explicitly.

Run the commit, PR, CI and automatic merge loop. Continue to the next eligible phase.
```

### 12 · Blind pilot and release

```text
Read docs/VPX-FROM-SCRATCH-2026-12-24-CODEX.md and its companion roadmap.
Apply the execution contract, starting with phase 12.
Prerequisites — 10, 11
Suggested branch — feat/scratch-12-pilot

Objective
Freeze compiler, adapters and tests. Run a second unseen supported input pack with no manual project edits. Publish sanitized metrics and documented limitations. Keep independent approval and rollback under the existing release process. Run a held-out VPW Basic build offline with pinned same-manufacturer resources and a separate blank control. Report physics, sound, reuse and unresolved evidence independently.

Implementation
Freeze tool versions, acceptance thresholds and required scenarios before opening the held-out pack. Run the coordinator from an empty output directory. Record first-pass and repaired outcomes separately.

Acceptance evidence
Report every attempted pack, manual intervention, proxy, blocker and failed scenario. Rebuild and compare semantic output. Require independent evidence on the final digest, rehearse rollback and prepare a release report without publishing a release.

Verify every phase and complete the closeout PR under the execution contract.
```
