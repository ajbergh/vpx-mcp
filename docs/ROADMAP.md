# Engineering roadmap

## Release plan through 1.0

**Next action:** establish real-table preservation, performance and client evidence before expanding write support. Then build a reproducible project workflow, explain editor changes, exchange reviewed changes and merge independent contributions safely.

See the [table engineering plan](TABLE_ENGINEERING.md) for proposed tool contracts, profiles, project manifest, change-set example, merge rules, community workflow and acceptance tests. [Current capabilities](CAPABILITIES.md) and [tool reference](TOOL_REFERENCE.md) describe implemented behavior.

| Target | Outcome required to advance |
| --- | --- |
| 0.1.0-beta.1 | [PR #8](https://github.com/ajbergh/vpx-mcp/pull/8) tracks Windows beta preparation. Verify packaged smoke, dependencies, notices, SBOM, checksums and publication approval separately. |
| 0.1.0-beta.2 | Close evidence gaps 13–15 below. Verify recovery, client discovery and compatibility. |
| 0.2.0 | Extract, assemble and validate a pinned project without unexplained data loss. |
| 0.3.0 | Review an editor save, exchange typed changes and build a conflict-checked candidate from a common base. |
| 0.4.0 | Expand typed object lifecycles, geometry and group edits with preservation tests. |
| 0.5.0 | Rank optimization candidates and distinguish estimated savings from measurements. |
| 0.6.0 | Compare physics, geometry and community framework integration with evidence. |
| 0.7.0 | Review GI, flashers, materials and visual changes across display modes. |
| 0.8.0 | Diagnose cabinet, VR, ROM, display and script dependencies without altering installations. |
| 0.9.0 | Validate trusted candidates with an optional isolated runtime controller. |
| 1.0.0 | Meet the [stable release checklist](TABLE_ENGINEERING.md#10--release-decision) including 25+ authorized tables and documented support boundaries. |

## Implementation queue

These are proposed work packages in review order. IDs preserve the original sequencing without reserving GitHub PR numbers. P0 covers prerequisites for collaboration, P1 expands safe editing and reporting, and P2 covers integrations. Split changes when separate validation is useful.

| ID | Priority | Deliverable |
| --- | --- | --- |
| R09 | P0 | Roadmap, architecture decisions and profile design. Implement and test profile filtering separately. |
| R10 | P0 | Authorized real-table harness, preservation checks and measured benchmarks |
| R11 | P0 | Environment diagnostics, installation checks and native MCP client tests |
| R12 | P0 | Versioned manifest, project discovery and workspace boundaries |
| R13 | P0 | Staged extraction and no-clobber assembly |
| R14 | P0 | Round-trip comparison and preservation reports |
| R15 | P0 | Consolidated semantic comparison with explicit coverage gaps |
| R16 | P0 | VPX Editor import preview, scope detection and incidental change review |
| R17 | P0 | Portable change-set schema, generation and validation |
| R18 | P0 | Reviewed application, verified reversal and recovery |
| R19 | P1 | Three-way conflict analysis using a common base |
| R20 | P1 | Conservative merge execution and independent candidate validation |
| R21 | P1 | Project-wide checks and versioned JSON and Markdown CI reports |
| R22 | P1 | Object coverage, dependency-safe editing and group transforms |
| R23 | P1 | Performance audits and optimization previews |
| R24 | P1 | Physics analysis followed by lighting and visual comparison |
| R25 | P2 | Read-only cabinet and dependency diagnostics |
| R26 | P2 | Optional runtime controller prototype and failure tests |

For each increment, record tested revisions, evidence, unsupported cases and follow-up work here. Keep the existing beta release gates and the validation requirements below. Proposed releases and tool names are subject to change.

## Current baseline

VPX MCP is an independent, general-purpose Rust MCP server for Visual Pinball inspection and authoring. It is not tied to a particular table generator or asset-extraction workflow.

PR #5 was squash-merged into main at [1be370b](https://github.com/ajbergh/vpx-mcp/commit/1be370b278bbb671ccf041668e2ebf2e724204ab) after [cross-platform CI 50138835280](https://github.com/ajbergh/vpx-mcp/actions/runs/50138835280) passed. The documentation refresh changes guidance only. Check [Actions](https://github.com/ajbergh/vpx-mcp/actions) for post-merge and current revision status.

| Milestone | Delivered baseline |
| --- | --- |
| PR #1 | 47 read-only tools, native inspection, local reviewed copy editing |
| PR #2 | Asset/global editing and initial batches |
| PR #3 | 74 tools, opt-in source writes, recovery, object/media/material creation |
| PR #4 | 89 tools, typed fields, geometry/topology, collections, modern materials, conservative removals, initial single-copy batches, version-matched 1072/1080 |
| PR #5 | 96 tools, dependency-aware sequences, optimized independent append batches, shaped-light/flasher editing, 169 object fields, static OBJ import/replacement and native mesh inspection/export |

The [capability matrix](CAPABILITIES.md) is the current feature reference. The full earlier chronological implementation log is retained in [history/ROADMAP-PR1-5.md](history/ROADMAP-PR1-5.md); historical pending statuses there are not active blockers.

## Next development phase — comprehensive authoring and optimization

PR #7 was squash-merged at [8b935ae](https://github.com/ajbergh/vpx-mcp/commit/8b935ae22e0c2297fd9fa9fc56f6c830cf500538) after [CI 50168759647](https://github.com/ajbergh/vpx-mcp/actions/runs/50168759647) passed locked Rust tests, release builds and MCP smoke on all three platforms. Initial implementations for priorities 1–12 are delivered; remaining evidence is tracked below. Tests include generated record preservation, staged sequence equivalence, 1072/1080 material removal, dependency refusal, and MCP rollback.

| Priority | Work | Acceptance criteria |
| ---: | --- | --- |
| 1 | Single-copy dependent sequential execution (23 of 23 step kinds; PR #7 CI passed) | Preserve reviewed per-step intent and intermediate logical state evidence; one private stage, complete final snapshot, MAC and typed readback; equivalent-state and failure/cancellation tests; do not weaken replay or per-operation policy. |
| 2 | Native shaped-light creation (implemented on PR #7; PR #7 CI passed) | Explicit independent center and bounded polygon; version-matched template, exact generated record/readback tests. |
| 3 | Hit targets (lifecycle, 14 numeric, four Boolean and three references implemented; PR #7 CI passed) | Default creation, eligible duplication/removal and useful numeric/typed fields with exact record tests. |
| 4 | Timers (lifecycle, Boolean enable and i32 interval implemented; PR #7 CI passed) | Explicit timer settings, canonical creation and lifecycle; no automatic runtime/event execution. |
| 5 | Decals (lifecycle, three numeric and two added references implemented; PR #7 CI passed) | Native creation, supported rendering fields and image/surface references, conservative dependency checks. |
| 6 | Material and collection removal (initial conservative tail removal; PR #7 CI passed) | Exact dependency analysis, canonical catalog/count edits, refusal of unresolved/scripted/ambiguous cases; no unsafe cascade. |
| 7 | Dependency-aware object rename (initial unreferenced-only implementation; PR #7 CI passed) | Review stored references, collections and script evidence; refuse unmodeled/dynamic cases; preserve unrelated records and prove final identity. |
| 8 | Table-wide mesh complexity audit (implemented as paginated scan; PR #7 CI passed) | Bounded per-object metrics, aggregate counts/size and prioritized diagnostics; separate index topology from spatial welding and collision validity. |
| 9 | Mesh optimization previews (exact dedup/unused candidate; PR #7 CI passed) | Deterministic, reviewable deduplication/repair estimates; preserve UV/normal seams, winding, material and geometry semantics; no unapproved modification. |
| 10 | GLTF/GLB import (restricted single identity-node static subset implemented; generated GLB fixture test added; PR #7 CI passed) | Bounded self-contained static subset, explicit coordinate/material policy, no implicit external fetch; deterministic native encoding and preservation tests. |
| 11 | Broader rendering/physics fields (147 numeric fields including 16 additional flipper/bumper/light/kicker/primitive fields; coupled geometry coverage remains limited; PR #7 CI passed) | Typed allowlists, explicit record layout, coupled-value validation, exact byte preservation. |
| 12 | Table-wide consistency audit (combined static report and bounded control-point policy diagnostics implemented; PR #7 CI passed) | Combine stored geometry, catalog/reference and script evidence without claiming runtime equivalence; actionable diagnostics with source identity. |
| 13 | Licensed real-table regression | Run inspection and copy-only regressions on at least three trusted licensed/user-owned fixtures; report sanitized evidence, never commit restricted content. |
| 14 | Performance measurement (generated dependent replay benchmark implemented; measurements outstanding) | Run the opt-in generated benchmark on supported hosts; capture plan/apply timing, sizes, host details and logical-state equality. |
| 15 | Controlled runtime validation (manual protocol documented; execution outstanding) | Separate explicitly authorized runtime test design, trusted VPX and dependencies, resource controls; no automatic execution of unknown tables or scripts. |

## Public beta release engineering

PR #8's standard [CI 50173178060](https://github.com/ajbergh/vpx-mcp/actions/runs/50173178060) passed on all three platforms. The separate [release workflow run 50173135173](https://github.com/ajbergh/vpx-mcp/actions/runs/50173135173) failed before creating any jobs; startup diagnostic text was unavailable through the API. Explicit release-branch push validation and workflow linting are added to expose and prevent configuration failures. Packaging and compliance gates remain outstanding.

See [release checklist](RELEASING.md) for the package, dependency, compatibility and publication gates. Major feature work is frozen for the first beta. The real-table, measured-performance and runtime evidence remains separately tracked; runtime certification is not a beta claim.

## Additional compatibility and distribution work

- Broaden real format/layout coverage only with preservation evidence; no automatic format upgrade. Investigate 1072/1080 variations, legacy/defaulted fields, additional trigger and backglass geometry, manual texture/slingshot topology, non-tail deletion and collection/script dependency semantics.
- Evaluate DOF, B2S, PinMAME, FlexDMD and external script dependencies as static evidence before proposing any cabinet-specific remediation.
- PR #8 prepares v0.1.0-beta.1: a Windows x64 package, archive and checksum verification, dependency audit/license notices and SBOM, packaged smoke tests and explicit publication gate. Linux and macOS CI runners and packages are temporarily disabled; release validation and publication are not implied by the PR.
- Keep reusable upstream changes upstream where appropriate; avoid project-specific generators and external asset-extraction dependencies.

## Validation gates

PR #7 CI [50162318167](https://github.com/ajbergh/vpx-mcp/actions/runs/50162318167) compiled on all three platforms. Rust tests reported one shared failure: the default flipper discovery test still expected nine numeric fields after the explicit elasticity-falloff field was added. Updated the Rust assertion and the corresponding release MCP smoke assertion to the ten-field default contract, retaining refusal of absent optional fields. The corrective revision passed Rust tests and release builds on Ubuntu and Windows in [50165271062](https://github.com/ajbergh/vpx-mcp/actions/runs/50165271062), but both failed the newly added rename smoke assertion: `vpx_get_game_item` returns a nested `item` object, not a top-level name. The test now checks the documented nested identity and independent object-property readback; macOS was cancelled on that run. The subsequent run 50168759647 passed on all three platforms.

Every implementation increment should update this roadmap and the relevant documentation. Require locked Rust tests and Windows release-build/MCP smoke tests on the actual revision while the other platform runners are disabled. Restore cross-platform validation before claiming CI coverage for Linux or macOS. Exercise rejection, exact unrelated-byte preservation, stale input, cancellation and recovery in mutation changes.

Generated fixtures establish deterministic correctness for covered layouts, not broad real-table compatibility. Real-table, performance and controlled runtime evidence remain separate release gates. Do not claim a measurement or runtime result unless it was actually obtained.

## Design principles

Read-only by default; local, typed operations; explicit review and opt-in publication; private staging, no-clobber copy publication and mandatory source backups; fail closed on unknown records or unresolved dependencies; no arbitrary shell or runtime VBScript execution. Preserve upstream independence, document limitations, and retain reviewable evidence.
