# VPX Studio MA-06–MA-10 completion ledger

Consolidated record for the visual, runtime, repair, operator and benchmark phases, 31 December 2026. The prerequisite stack MA-01–MA-05 is merged through PRs [#149](https://github.com/ajbergh/vpx-mcp/pull/149)–[#153](https://github.com/ajbergh/vpx-mcp/pull/153).

| Phase | PR | Branch | Tested head SHA | Merge commit | Required check | Evidence class |
| --- | --- | --- | --- | --- | --- | --- |
| MA-06 | [#154](https://github.com/ajbergh/vpx-mcp/pull/154) | `studio/ma-06-visual` | `579c15e4d50aa4ee8bf9565fd792ffef62b91700` | `f5698540689189e9d651c6e6244f948f5bbb5fba` | `test=SUCCESS` | Synthetic visual registration |
| MA-07 | [#155](https://github.com/ajbergh/vpx-mcp/pull/155) | `studio/ma-07-runtime` | `befdc5e5c3cd4903e5cf1e92d818ab5daf45c13e` | `f82ff03a9a4fecec9300d857a4124325c69129d9` | `test=SUCCESS` | Synthetic/offline receipt checks |
| MA-08 | [#156](https://github.com/ajbergh/vpx-mcp/pull/156) | `studio/ma-08-repair` | `6ffcc6629d359484181f1cb30a2d0cabff3d91c4` | `118f528939e718b758ed16399de4fd665c8f617c` | `test=SUCCESS` | Deterministic staged builds |
| MA-09 | [#157](https://github.com/ajbergh/vpx-mcp/pull/157) | `studio/ma-09-mcp` | `004cb8f28fdaeb8e995cd14ecb1a52af7c9004d7` | `3d3346a11a888913720ea4f5d166b5221ee07211` | `test=SUCCESS` | Static protocol and unit checks |
| MA-10 | [#158](https://github.com/ajbergh/vpx-mcp/pull/158) | `studio/ma-10-benchmark` | `29ecf84496d6fe7536a187aab4ec3d5b0566852a` | `ea2b1153fa2a12e4b581aa3a328aba81bdc0a45a` | `test=SUCCESS` | Harness unit tests; no trials |

The required check on each head was the Windows `test` job from the then-current single-job workflow. CI follow-up [#159](https://github.com/ajbergh/vpx-mcp/pull/159) later split the pinned companion engine build into a parallel job and added main-push dedupe.

## Phase evidence and remaining gates

### MA-06 — Complete the visual pass

- Evidence: original generated `playfield.png`, independent binary masks for both GI zones, frozen VPU landmark/insert/GI registration, embedded candidate texture binding, and `--studio visual-check`.
- Verified: `studio::visual` unit test, snapshot/assemble/baseline suites, and `visual_check_detects_seeded_defects_and_invalidates_stale_bakes` (assembled pass, shifted-insert/missing-GI localization, geometry-only bake invalidation).
- Limitations: synthetic registration and masks only; no screenshot, rendered capture or player image; no Blender, PhotoCraft or CinemaGI adapter.
- Pending operator gate: real rendered or captured visual comparison under a fixed camera, viewport, exposure and light state when live appearance matters.

### MA-07 — Runtime evidence

- Evidence: candidate/script-bound `--studio runtime-check`, pinned practice scenario gates, planned-input exclusion, separate synthetic/injected/replay labels, and rejection of out-of-order traces.
- Verified: runtime module unit tests, `tests/studio_runtime.rs`, and the full CI smoke run on the tested head.
- Limitations: all seeded receipts are offline synthetic fixtures; `source: "player"` is self-declared with no worker/session signature binding; no player was launched.
- Pending operator gate: an explicitly opted-in local player session on suitable hardware providing independent left/right flipper motion, ramp traversal and return observations bound to the candidate and embedded script digests.

### MA-08 — Repair and retest

- Evidence: durable repair ledger plus `--studio repair` driver, allowlisted targeted `plan_for` edits, fresh disposable staged compilation, real-clock budgeting, best-candidate retention and fail-closed restart checks.
- Verified: ledger unit tests (5) and `tests/studio_repair.rs` (3): targeted repair with staged compile, impossible-finding rollback and resumable bounded termination, zero-limit rejection, and tampered best-design detection.
- Limitations: repairs are limited to allowlisted layout findings (`reversed_gate`, `invalid_pivot`, `narrow_lane`, `overlapping_colliders`); candidates are never promoted into the published Studio run root; the regression suite is design parse, layout check and staged compile, not live QA.
- Pending operator gate: none for synthetic engineering scope; integrate any accepted repair through the normal publication/QA flow before claiming table quality.

### MA-09 — Operator interface

- Evidence: read-only `vpx_project_studio` MCP tool under `VPX_PROJECTS_ROOT` with bounded status, snapshot/tasks paging and proposal validation; strict request/root confinement and journal validation.
- Verified: Studio unit suite (20 tests), tool-profile tests (3), Python syntax checks, and the protocol smoke cases in `tests/studio_mcp_smoke.py` through `tests/smoke.py` on the tested head.
- Limitations: Studio claim/submit/integrate mutations remain CLI-only; MCP exposes no player launch; optional smoke depth for task-row truncation and some symlink-denial scenarios remains uncovered.
- Pending operator gate: none; live player evidence remains outside MCP by design.

### MA-10 — Comparative benchmark and decision

- Evidence: paired 1/2/4-worker trial planner with rotating order and fail-closed validation that rejects speculative or synthetic timing claims.
- Verified: Python benchmark harness tests (5) pass in the full Python suite on the tested head.
- Limitations: no real paired trials were executed; no comparative speedup, cost saving or rollout recommendation is supported. The host capacity to schedule four distinct specialists was not demonstrated.
- Pending operator gate: run at least three paired eligible trials per configuration on the same frozen brief and change request, holding environment and model policy constant; record raw sanitized times, spread, retries/failures, integration failures, manual minutes, quality gates, and token/cost totals where available, then apply the 1.5× median speedup threshold. Incomplete configurations remain declared incomplete.

## Summary of pending operator gates

1. Real visual capture/render comparison under locked camera and lighting.
2. Opted-in local player receipt with independent flipper, ramp and return observations.
3. Real paired 1/2/4-worker benchmark trials before any scale-up decision.

No phase claims a playable-table or live-gameplay result.
