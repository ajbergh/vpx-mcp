# MA-05 generated pilot QA plan

Status: planned attack cases; no pilot run or real-player run is claimed. Run each case from a disposable copy of `fixtures/studio/practice/` and write reports to a fresh temporary attempt directory. Keep the frozen fixture unchanged. The input design uses the exact logical IDs `FlipperLeft`, `FlipperRight`, `PracticeRamp`, `RampReturn`, `InsertLeft`, `InsertCenter`, `InsertRight`, `GIUpper`, and `GILower`.

## Common baseline and intended change

1. Copy `fixtures/studio/practice/machine.json` to a fresh case directory and record its SHA-256 as base revision `R0`.
2. Run `target/release/vpx-mcp.exe --layout-check --design <case>/machine.json` and compile to a new root with `--design-compile --design <case>/machine.json --run-root <case>/run-r0 --json <case>/report-r0.json`.
3. The common intended entrance adjustment changes only `PracticeRamp.points[0]` from `[290.0, 1430.0]` to `[310.0, 1430.0]`. Save that as a new input/revision `R1`; do not edit the frozen source fixture. Re-run layout checking and compile to a different fresh root. Record the new design digest, semantic snapshot, candidate digest, elapsed time, and human edits.
4. The expected compile result for this small coordinate edit is a generated 1080 candidate with a verified MAC and the same 26-item count. `--design-compile` rebuilds the full candidate; it cannot demonstrate targeted work. The unchanged semantic inputs and graph invalidation results are the evidence for later orchestration cases.

Each specialist task must record the exact snapshot input keys and digests it read. Use the resolved keys in the actual MA-02 snapshot; do not infer key names from logical device IDs. Never let workers edit a shared candidate. Only the Director integrates a proposal, then compiles a fresh candidate.

## Attack cases

| ID | Case | Expected result | Evidence class |
| --- | --- | --- | --- |
| QA-1 | Stale own dependency | Reject the ramp task's proposal because one of its recorded read-input digests changed after it started. Keep the newer revision and candidate intact; requeue the ramp task against the changed digest. | Task/dependency validation and preserved-revision receipt. Layout-check alone cannot establish staleness. |
| QA-2 | Ramp intersects left flipper | Report `overlapping_colliders` for `PracticeRamp` and `FlipperLeft`; block candidate promotion. | Static geometry report only. No ball-path or player inference. |
| QA-3 | Unrelated insert proposal survives | Revalidate and retain a proposal owning `InsertLeft`, `InsertCenter`, and `InsertRight` after the ramp change, if none of its recorded read-input digests changed. Preserve the proposal's insert values in the integrated revision. | Proposal/assembly digest comparison plus static candidate audit. No visual alignment or illumination claim. |

### QA-1: stale own dependency

Before:

1. From `R0`, create a ramp-entrance task owned by `ramp_engineer`. Its owned IDs include `PracticeRamp`; its recorded read set includes the exact current layout/ramp keys and digests that its proposal consumes.
2. Have it prepare the intended `[290.0, 1430.0]` to `[310.0, 1430.0]` change against `R0`, but do not integrate the proposal yet.
3. Independently advance that same read dependency in the Director's disposable staging copy and publish a newer revision `R1` with the intended change.

After:

1. Submit the old `R0` proposal against current `R1`.
2. Expect a stale-input rejection tied to the exact changed key/digest. The Director's `R1` design and candidate digests must remain unchanged; the stale proposal must not write into the published revision or run root.
3. Reassign the ramp task with the new digest and a new attempt ID. Preserve both the rejection receipt and the reissued task record.

This case is blocked until MA-03/04 provide proposal revalidation, task state, and promotion receipts. Do not label a `--layout-check` result as stale-dependency evidence.

### QA-2: deliberate ramp/flipper collision

Before:

1. Start again from a fresh `R0` copy, not from another attack case.
2. Change only `PracticeRamp.points[0]`, from `[290.0, 1430.0]` to `[340.0, 1600.0]`. Leave every other device and coordinate unchanged. This point is inside the documented `FlipperLeft` angular sweep, and the first ramp segment is at playfield elevation.

After:

1. Run `target/release/vpx-mcp.exe --layout-check --design <case>/machine.json` and retain the stdout JSON and exit code.
2. Expect exit 3 and an issue with `code = "overlapping_colliders"` and IDs `PracticeRamp` and `FlipperLeft`. The report may also retain the baseline `crossing_at_separate_elevations` issue for the ramp/return pairing.
3. Mark the proposal blocked and do not compile/promote it as an accepted candidate. The issue is a static geometric overlap; it does not predict a dynamic collision or a player outcome.

These are expected outputs derived from the current checker and fixture geometry; this attack mutation has not yet been executed.

### QA-3: preserve an unrelated insert proposal

Before:

1. From `R0`, create an insert task owned by `insert_engineer`, owning exactly `InsertLeft`, `InsertCenter`, and `InsertRight`. Record its read keys/digests for the insert anchors and any texture/mask inputs it actually consumes.
2. Prepare the proposal against `R0`, including its input digests and proposed insert values.
3. In a separate ramp task, make the common entrance change `[290.0, 1430.0]` to `[310.0, 1430.0]` and publish the newer revision.

After:

1. Revalidate the insert proposal against the new revision by comparing only its recorded read-key/digest pairs.
2. If those inputs are unchanged, expect the insert proposal to remain valid and its three logical IDs/values to survive Director integration exactly. If a consumed anchor or mask digest changed, mark it stale and request a new insert attempt instead of claiming preservation.
3. Compare the normalized insert component/digest before and after ramp integration, then compile a fresh candidate and verify structural identity. The current compiler has no insert-visual or lamp-state renderer, and its playfield texture source is not embedded, so this case cannot claim appearance or illumination.

This case requires the MA-02 component/input mapping and MA-03/04 proposal revalidation/integration. Until those exist, it is a planned stale-isolation test, not a completed pilot result. The graph closure should include ramp-dependent geometry tasks and exclude the insert task when none of its read keys changed.

## Evidence and stop rules

- Save design SHA-256, task/attempt IDs, read keys and digests, proposal digests, checker/compile JSON, exit codes, and candidate/ownership digests for each attempt.
- Treat compile/readback, graph invalidation, and layout-check results as engineering evidence. Keep visual registration, illumination appearance, ramp traversal, and flipper motion pending without their corresponding independent evidence.
- Stop promotion on the QA-1 stale rejection or QA-2 overlap. Preserve the last accepted revision and route the finding to the owning role.
- Record retries and failed runs in timing totals. Never launch a player for these generated static attacks or describe the planned cases as passed.
