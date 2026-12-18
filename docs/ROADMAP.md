# Engineering roadmap

## Release plan through 1.0

**Next action:** implement R17 portable, fingerprint-bound change sets while keeping licensed-table, performance, client and runtime evidence gates explicitly pending.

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

| ID | Priority | Deliverable | Status |
| --- | --- | --- | --- |
| R09 | P0 | Roadmap, architecture decisions and profile design. Implement and test profile filtering separately. | Complete on `feature/tool-profiles`; active profile coverage and denial behavior are tested. |
| R10 | P0 | Authorized real-table harness, preservation checks and measured benchmarks | Implementation complete — reports capture sanitized versions, host and exact tool inventory and pin full discovery; authorized fixture and measured benchmark evidence remain pending. |
| R11 | P0 | Environment diagnostics, installation checks and native MCP client tests | Implementation complete — startup-independent `--doctor` reports stable, path-redacted readiness checks. External client setups remain deferred. |
| R12 | P0 | Versioned manifest, project discovery and workspace boundaries | Complete — strict schema-v1 TOML validation and read-only discovery/open tools enforce workspace separation and path boundaries. |
| R13 | P0 | Staged extraction and no-clobber assembly | Complete — pinned VPXTool operations require `VPX_ENABLE_PROJECT_WRITES=1`, validate private staging and refuse existing destinations. VPXTool integration remains unverified in this environment. |
| R14 | P0 | Round-trip comparison and preservation reports | Complete — exact extracted-tree and native comparisons, explicit semantic drift, empty unverified-normalization allowlist, and unknown changes retained. VPXTool integration remains unverified. |
| R15 | P0 | Consolidated semantic comparison with explicit coverage gaps | Complete — `vpx_compare_coverage` aggregates exact streams, named objects/assets and optional selected fields without implying semantic equality from incomplete coverage. |
| R16 | P0 | VPX Editor import preview, scope detection and incidental change review | Complete — `vpx_project_review_editor_save` binds review to the caller-pinned base hash and preserves in-scope, out-of-scope, unclassified and raw-stream findings; applies nothing. |
| R17 | P0 | Portable change-set schema, generation and validation | Planned |
| R18 | P0 | Reviewed application, verified reversal and recovery | Planned |
| R19 | P1 | Three-way conflict analysis using a common base | Planned |
| R20 | P1 | Conservative merge execution and independent candidate validation | Planned |
| R21 | P1 | Project-wide checks and versioned JSON and Markdown CI reports | Planned |
| R22 | P1 | Object coverage, dependency-safe editing and group transforms | Planned |
| R23 | P1 | Performance audits and optimization previews | Planned |
| R24 | P1 | Physics analysis followed by lighting and visual comparison | Planned |
| R25 | P2 | Read-only cabinet and dependency diagnostics | Planned |
| R26 | P2 | Optional runtime controller prototype and failure tests | Planned |

For each increment, record tested revisions, evidence, unsupported cases and follow-up work here. Keep the existing beta release gates and the validation requirements below. Proposed releases and tool names are subject to change.

### R09 progress — profile discovery filtering

The `VPX_TOOL_PROFILES` environment variable selects a comma-separated union of currently implemented `inspect`, `audit`, `author`, `optimize` and `project` tool categories. An unset variable preserves the full existing tool list; `full` explicitly does the same. Profile filtering hides routes from `tools/list` and rejects direct calls to hidden routes, but does not grant write or runtime authorization. The project profile includes R12 discovery, R13 extraction/assembly, R14 round-trip checking and R16 editor-save review; project artifact writes separately require `VPX_ENABLE_PROJECT_WRITES=1`. `cabinet` and `runtime` remain unavailable until those capabilities exist.

**Validation:** locked Rust tests (139 passed, 3 ignored), release build, Python regression harness tests, and release-binary profile protocol smoke passed. The smoke verifies complete category coverage for all currently registered tools, schema compatibility, hidden-call denial, full-default compatibility, and unavailable-profile refusal. The project category was added with R12 and is part of active-profile coverage. The full VPXTool-backed table smoke was not run because VPXTool is unavailable in this environment. Add cabinet or runtime categories only alongside their capabilities.

### R10 progress — preservation and evidence tooling

The authorized-table inspection and copy-edit harnesses write schema-version-2 reports containing sanitized executable versions, host OS/architecture, and exact tool inventory. Their MCP runs pin the full profile so caller settings do not reduce coverage. Harness unit tests cover version-token extraction without retaining command paths. Existing generated preservation tests and opt-in replay benchmarks remain available.

**Validation:** `cargo test --locked` passed (137 passed, 3 ignored); Python regression tests passed (4 tests); Python harness syntax validation passed; and the release-binary profile protocol smoke passed. The full VPXTool-backed table smoke was not run because VPXTool is unavailable. No licensed fixture, representative-host benchmark, or runtime result is claimed; those evidence gates remain deferred.

### R11 progress — startup diagnostics

The standalone `--doctor` command works without initializing the MCP server and emits schema-versioned JSON with stable codes, recovery guidance, and no configured filesystem paths or raw command output. It validates the table root, tool-profile configuration, and VPXTool's fixed version command; optional source-write/backup readiness is reported separately from server readiness. An unrecognized but successful VPXTool version response is surfaced as a warning rather than a false failure. Diagnostics never enumerate tables, alter files, or launch Visual Pinball.

**Validation:** `cargo test --locked` passed (139 passed, 3 ignored), `cargo build --release --locked` passed, Python regression tests passed (4 tests), Python syntax validation passed, and the doctor smoke passed against the release executable. The smoke covers startup-independent invocation, missing/invalid settings, path redaction, source-write readiness, and argument rejection. Native MCP client setups and the VPXTool-backed table smoke remain deferred; VPXTool is unavailable in this environment.

### R12 progress — versioned project manifests and boundaries

Projects use strict `vpx-project.toml` schema version 1 manifests and `vpx_project_discover` / `vpx_project_open`. `VPX_PROJECTS_ROOT` must be a separate existing root from table, asset and output roots. Discovery is bounded and does not follow symlink/reparse directories; invalid manifests are listed with a stable code. Open rejects traversal, unsafe Windows path components, links/reparse points, unsupported formats/schema, overlapping source/build directories, and manifest policies that weaken host write/backup safeguards. Toolchain version fields are informational and never select an executable. R13 uses fixed VPXTool 0.40.6 extraction and assembly in private staging. Extraction publishes only after validating a regular-file tree and refuses an existing source directory; assembly verifies the candidate and publishes only to an absent build filename. Both require the separate `VPX_ENABLE_PROJECT_WRITES=1` opt-in and never modify the source table.

**Validation:** `cargo test --locked` passed (139 passed, 3 ignored), `cargo build --release --locked` passed, Python regression tests passed (4 tests), harness syntax and client example parsing passed, and release MCP smoke verified doctor behavior, all profile categories, project discovery/open, invalid-manifest reporting, root-relative confinement, and overlap refusal. The VPXTool-backed table smoke remains unavailable because VPXTool is not installed; project manifest smoke uses generated fixtures and does not require table extraction.

### R13 progress — staged extraction and assembly

`vpx_project_extract` extracts a table-root-relative source into the manifest source directory using the fixed VPXTool 0.40.6 CLI. `vpx_project_assemble` assembles the source directory to the manifest build filename, verifies the staged VPX with VPXTool and the native parser, then publishes without overwrite. Both require `VPX_ENABLE_PROJECT_WRITES=1`, use private temporary staging, reject linked/unsupported extracted entries, verify source stability, and clean staging on completion/failure. Table sources are never modified.

**Validation:** focused project/backend tests cover fixed argument order, deterministic tree fingerprints, directory/file no-clobber publication, and rejection of existing targets. Against all three supplied Example_Tables fixtures, extraction and assembly completed, repeat publication was refused, and source-file hashes remained unchanged. A disposable direct VPXTool extract/assemble candidate also passed MAC verification.

### R14 progress — round-trip preservation

`vpx_project_roundtrip` privately extracts the exact supplied table base, compares the project source tree to that fresh extraction, assembles and verifies a candidate, re-extracts it, compares the two trees (including empty directories), and compares native fingerprints/streams through the worker. Script and selected settings drift are explicit; changed stream bytes and file-only differences stay unclassified unless exact evidence explains them. No serialization-normalization allowlist is enabled until a change is verified against the pinned VPXTool.

**Validation:** generated tree-comparison tests cover exact hashes, added/removed/modified files and empty directories. Round-trip checks ran on all three supplied fixtures. Each reported no selected semantic drift but retained unknown native-stream differences (2, 207, and 179 streams respectively), with no exact-file-match claim or unverified normalization allowlist.

### R15 progress — semantic comparison coverage

`vpx_compare_coverage` aggregates the existing exact non-MAC stream, unique-name object, unique-name image/sound, and optional selected decoded-field comparisons. It reports page completeness, ambiguous identities, unsupported/truncated selected properties and always-uncovered semantic/runtime areas. Exact file identity is distinguished from incomplete semantic coverage; incomplete comparisons never return a semantic-equality claim.

**Validation:** focused generated-table tests cover exact-byte results, detected object/field differences and persistent uncovered-area reporting. MCP smoke assertions cover aggregate exact results and coverage metadata.

### R16 progress — editor-save review

`vpx_project_review_editor_save` compares two table-root-relative files only when the caller supplies the exact expected base SHA-256 and a non-empty bounded scope. Scope supports named objects/assets, selected object fields, script and selected settings. Incidental and unknown record changes remain visible, ambiguous identities stay unclassified, unmatched expectations are reported, and no change is applied.

**Validation:** generated-table tests cover in-scope selected fields, an incidental out-of-scope object, raw stream retention, duplicate/invalid scope refusal and base mismatch handling. Same-file scope review returned exact matches for all three supplied tables; source hashes remained unchanged. External licensed-table, host, client and runtime evidence gates remain deferred.

**R13–R16 verification update:** VPXTool's `git:v0.40.6` version output is now parsed correctly, and the exact project-tool pin is updated to 0.40.6. `cargo test --locked` passes (149 passed, 3 ignored), `cargo build --release --locked` passes, all 4 Python regression tests and the full VPXTool-backed protocol smoke pass. The three supplied tables each passed `vpx_verify_table` MAC checks, aggregate self-comparison, editor-save self-review, staged extraction, assembly, and private round-trip analysis. Original table hashes were unchanged. Round-trip results are deliberately `unknown_differences`: no selected script/settings drift was detected, but native stream changes remain unclassified (2 / 207 / 179), so exact preservation is not claimed.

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
