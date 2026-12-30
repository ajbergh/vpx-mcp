# MA-01 experiment contract

These criteria govern the portable experiment from the MA-01 baseline. Record the actual tested SHA and reconcile against current main before a run. The geometric and image thresholds are experiment criteria. The [baseline procedure](BASELINE.md) records which checks the current tools can measure.

## Fixture and identity

Build an original generated practice table: two flippers, a center ramp feeding a return lane, three illuminated inserts, a simple playfield texture, and upper/lower GI zones. Fixture construction is owned by the separate fixture specialist. Reserve these logical IDs, with exact spelling and case:

`FlipperLeft`, `FlipperRight`, `PracticeRamp`, `RampReturn`, `InsertLeft`, `InsertCenter`, `InsertRight`, `GIUpper`, `GILower`.

Freeze a design revision containing units, origin, orientation, scale, bounds, coordinate transform, asset provenance and digests, and reserved IDs. Keep an immutable base. The change request for every benchmark configuration is the same documented ramp-entrance adjustment, represented as a bounded proposal against that base. Reject stale inputs, unauthorized paths, ID collisions and changed dependency digests. Only the Director integrates and publishes the assembled design, script and candidate.

## Role cards

Every assignment receives the frozen revision and only its declared input digests. Use separate rooted directories for outputs; no specialist edits a shared VPX binary. Return task/attempt IDs, owner, read dependencies, owned IDs, changes, asset digests, checks, and unresolved assumptions.

| Role | Inputs; writable scope | Allowed work; output and checks | Stop condition |
| --- | --- | --- | --- |
| Director / layout / integration | Brief, frozen coordinate map, proposals; sole assembled design, script and candidate | Own anchors and reserved areas; validate proposals and collisions; integrate atomically; record normalized design, candidate and tool digests | Stop on stale inputs, unresolved ownership, failed gate or missing provenance; preserve last good candidate |
| Ramp engineer | Layout bounds, `PracticeRamp`, `RampReturn`; ramp proposal only | Centerline, width, heights, walls, guides, return endpoints and clearance envelope; report geometry and dependent checks | Stop if envelope conflicts with a flipper sweep or bounds |
| Physics / flipper engineer | Frozen anchors and playfield bounds; `FlipperLeft`, `FlipperRight` proposal only | Pivot, sweep, stops, rubbers and settings; report swept areas and expected input response | Stop on overlap with ramp clearance or unknown physics assumptions |
| Artwork artist | Anchor map and approved insert outlines; texture and mask assets only | Create original texture, registration marks and masks; return digests and registration checks | Stop if anchors/outlines change or asset provenance is missing |
| Insert engineer | Shared anchor map; three insert IDs and lamp declarations only | Define outlines, lamp IDs, colors and illumination states; check alignment and identifier uniqueness | Stop on anchor mismatch or collision |
| GI / mesh specialists | Settled geometry, texture and zone map; owned mesh/material/bake outputs only | Define two GI zones and mesh/material outputs; return preview, bounds, digests and bake recipe where supported | Stop if source digests change; invalidate affected output and rerun |
| Mechanism / script / sound specialists | Symbol registry and device/event contracts; their isolated module files only | Define separate device/event modules and sound bindings; report symbols, callbacks and collisions | Stop on unknown callback or duplicate ownership |
| Independent QA | Immutable candidate and frozen scenarios; findings only | Run static geometry, identity, registration and change-impact checks; tie each finding to candidate digest, expected/observed value, evidence class and owner | Stop at first unsafe or ambiguous candidate; never repair the candidate |

One worker may perform multiple roles serially. A worker slot is an actual delegated worker, not a simulated role or CI job. No recursive delegation. Shared desktop/player access is serialized.

## Frozen quality gates and tolerances

Apply these criteria unchanged to all single-agent and worker-count trials. Coordinates are in the frozen design unit; image tolerances use a deterministic generated reference at locked camera, viewport, exposure and light state.

| Gate | Acceptance criterion |
| --- | --- |
| Identity and ownership | All nine IDs above occur exactly once; no unresolved or unauthorized writes; all proposals validate against current digests |
| Layout registration | Named anchor and endpoint deviation at most 1.0 design unit; ramp/return endpoints connect within 1.0 unit |
| Geometry and clearance | Geometry readback deviation at most 0.5% of declared dimensions; at least 2.0 design units clearance from ramp envelope to both flipper swept areas; no out-of-bounds geometry |
| Inserts and texture | Insert centers within 1.0 design unit of frozen anchors; generated insert mask IoU at least 0.98 against expected masks; texture registration landmarks within 1.0 unit |
| GI | Both zones exist with correct IDs and bounds; generated zone-mask IoU at least 0.98 against expected masks |
| Ramp change invalidation | Entrance change rebuilds ramp mesh, clearance checks, affected shadows and shot tests. Unrelated artwork remains valid only when its consumed anchor/mask digests are unchanged |
| Candidate and evidence | Fresh candidate is readable and its design/tool/candidate digests are recorded; every claimed check has a result and evidence class. Failed runs remain in totals |

Static/synthetic gates do not establish playable behavior. Flipper response, ball path and ramp traversal require independent observations in a controlled local player session before a live pass can be claimed.

## Trial controls and measurements

Compare 1, 2 and 4 actual workers on the identical fixture, base revision, ramp change, acceptance gates and task definitions. Run at least three paired trials per configuration; rotate configuration order. Keep host, hardware, OS, tool/model versions, model policy, cache policy, resource limits and time budget fixed. Record any unavoidable deviation. Start every pair from an equivalent clean base and staging area; do not reuse generated outputs across trials unless the frozen cache policy explicitly allows it.

Before running, record host/CPU/RAM/OS, repository SHA, tool versions and digests, model/provider and policy, cache state, worker identities, time budget, asset profile and all manual interventions. For each trial retain sanitized raw start/end timestamps per worker and task, accepted-candidate wall time, integration and queue time, retries, failed attempts, integration failures, manual correction minutes, render time and player queue time separately. Record token totals and actual billed cost when available; otherwise state `unavailable` and include the source used for any cost figure. Never estimate a result and present it as measured. Keep private paths, licensed assets, tables, ROMs, captures and unsanitized logs out of Git.

Report each raw trial, median and spread for accepted-candidate elapsed time, manual minutes, retries/failures, and token/cost totals where available. Count failed runs. A run reaches accepted candidate only after every frozen static gate passes; runtime gates are reported separately. Proposed scale-up threshold: at least 1.5x median speedup versus one worker, no lost quality gates, no increase in manual effort, and within the declared budget. A negative or inconclusive result is valid; do not call unrun configurations evidence.

## Asset profiles and execution gates

- **Portable / CI:** generated original texture, masks, meshes and fixture data only. No player launch or private asset dependency.
- **Optional local profile:** operator-supplied VPW Example & Resource Table with compatible nFozzy/Fleep modules. Inventory dependencies, pin local digests, preserve module ownership and report missing resources. Keep all private source assets and local paths outside Git.
- **Engineering gate:** static design/compile/readback and synthetic visual evidence only, with digests and checks attached. Existing generated performance benchmarks measure different workloads and are not MA-01 concurrency or gameplay results.
- **Live gate:** pending until an authorized disposable Windows host and compatible VPX player are available. Player use is local CLI opt-in (`VPX_ENABLE_PLAYER_SESSION=1`), outside MCP and hosted CI, with reviewed scripts/dependencies and serialized desktop access. Record player/OS versions, exact candidate digest, inputs, outcomes and evidence. Missing hardware, skipped observations, stubs and injected diagnostics stay pending or are labeled by their actual evidence class.

## Known gaps / expected outcome

The portable baseline establishes repeatable static compilation. Registration and bake checks, dependency-scoped rebuilding, calibrated clearance, comparative timing and live observations remain pending. The ramp entrance edit is specified in the [baseline procedure](BASELINE.md).
