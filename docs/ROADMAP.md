# Engineering roadmap

## Project scope

VPX MCP is an independent, general-purpose Visual Pinball inspection and authoring project. Development targets VPX tables, standard media formats and MCP-compatible clients without requiring any particular external table generator or asset extraction workflow. Project-specific adapters are outside the current roadmap.

**Validated baseline:** PR #1 was squash-merged into main at `dffdacef` after all Windows, Linux and macOS jobs passed (CI run `49954562013`). The baseline includes 47 read-only MCP tools and local operator-controlled script/property transactions. Asset replacement remains preview-only. Licensed real-table and runtime compatibility testing are still release gates.

## Milestone 0 — Initial read-only prototype (lockfile committed; release gates remain)

- The 38-tool revision fd48e0f passed all Windows/Linux/macOS unit, release-build and protocol checks (49938138150). The 41-tool local copy prototype a4dcd95 passed complete Linux and Windows jobs (49943224940), including generated VPX copy-edit tests; macOS was queued at inspection. Committed the exact CI-generated Cargo.lock in 4e6253d (234 packages, SHA-256 e37dba5209657ea1761de7a22c6fa8299994598f07dbcfa7be5d258e6f57994a) after independent checksum verification. Removed temporary dependency-generation/transfer steps and require --locked in CI. The merged locked baseline passed full cross-platform CI. Licensed real-table testing remains a release gate.

- Native Rust stdio server, strongly typed tools, configurable trusted CLI backend.
- Table discovery, metadata, script, game items, assets, verification, audit, semantic comparison, optimization preview.
- Path validation, allowlisted operations, time/output limits, no arbitrary shell, no mutation.
- Acceptance: all platforms build, all protocol smoke tests pass against pinned upstream, generated `Cargo.lock` committed, version/feature matrix documented, manual verification with at least three licensed or user-owned real tables. Never include commercial table assets in fixtures.

## Milestone 1 — Native structured inspection (implemented; merged baseline CI passed)

- First slice: selective VPin summary, script paging and literal search, with versioned structured results and unit/protocol tests. No table writes.

- Implemented paginated native object search (name/type/reference), object lookup by file-order index, collection catalog and ordered member lookup with event flags. Added in-memory and generated VPX fixture tests, including byte-for-byte preservation. Native indexes are revision-local.
- Implemented native paginated image, sound, rendering-material and physics-material catalogs and structured stored playfield/global physics settings. Explicitly distinguish modern/legacy material records, absent fields, payload lengths versus file size, and stored versus runtime settings. Added unit and protocol smoke coverage.
- Implemented partial typed static reference graph, reverse lookup and missing catalog-match candidates. Distinguish duplicate names, absent legacy catalogs and unresolved references; page and filter edges by source and target. Added generated-fixture and resolution tests. No claims of runtime validity or unused-asset detection.
- Implemented lexical VBScript procedure inventory, event-handler candidates matched against stored owner names, and dependency hints with simple literal arguments (COM, sound/music, DOF, external scripts, dynamic code). Added continuation/comment/string handling, same-line pagination and generated-fixture tests. Not a semantic parser or complete runtime analysis.
- Implemented one-shot native worker isolation for all 18 native tools using typed IPC, independent workspace validation, two concurrent workers, request/response caps, kill-on-drop and a 120-second deadline. Added timeout/capture unit tests, direct worker protocol checks and MCP malformed-file recovery checks. No memory sandbox or process-tree isolation; validate on all three operating systems.
- Implemented type-specific property inspection for ten common game-item types, with selected stored geometry, physics, rendering, flags, references and mesh metadata. Uses the native worker; no mesh or drag-point payloads returned. Added generated-fixture and bounded-output tests.
- Enabled pinned VPin's script-audit feature and exposed typed paginated upstream audit findings, severity/code/scope filters, script locations and explicit parser status. AST-backed diagnostics supplement rather than replace lexical analysis; no complete semantic model or runtime resolution. Fixed the boxed Primitive test fixture discovered by CI.
- Implemented a unified stored/lexical graph with event-owner, explicit receiver/member and selected literal API links; typed provenance, source lines, candidate counts, external-not-checked status, omitted dynamic/unsupported API counts, one-hop related-name filtering and exact script reference lookup. Kept static graph schema unchanged by sharing its stored-edge traversal. Added generated-fixture and protocol tests.
- Added a local opt-in real-table regression runner, three-table minimum, bounded catalog pagination, cross-tool count checks, original/copy SHA-256 and sidecar checks, sanitized aggregate report and mock harness tests. No licensed fixture execution yet. Fixed unified-graph test field mismatch (edges, not entries) from run 49937067128.
- CI now uses the committed lockfile and --locked for test/build; dependency updates must deliberately update Cargo.lock.
- Next: run real-table regression on licensed/user-owned fixtures and validate the latest locked build; richer object types and AST symbol/call-graph analysis remain follow-ups; evaluate OS-level memory/privilege limits before untrusted input workflows. No unused-asset or runtime binding claims.
- Return versioned domain schemas; preserve original unknown fields where relevant. Implement pagination and field projections; avoid embedding binary assets in JSON.
- Use native audit/diff APIs where practical; distinguish findings from parser failures. Maintain CLI fallback for commands with no stable library API.
- Add a capability/version handshake with tested VPXTool versions and per-operation availability; add fixture-based format tests and output snapshots.
- Expose MCP resources for table summaries and script chunks only after path checks. Add script search and cross-reference graph, treat embedded content as untrusted.

## Milestone 2 — Transactional development workspace (local copy-only prototype started)

- Implemented streaming source SHA-256, deterministic stateless exact script edit preview, and manifest recomputation/validation with full-file hash binding, unique literal matching, editor-lock checks and bounded fragments. No mutation, persistent transaction, approval or apply endpoint. Added unit and MCP error-path coverage. The 38-tool baseline fd48e0f passed full cross-platform CI (49938138150), including regression harness unit tests and release smoke tests. The current dependency snapshot includes sha2 and cfb. Real-table runs remain outstanding.

- Implemented an experimental operator-only --apply-reviewed-plan CLI, not an MCP tool. Requires explicit write opt-in, reviewed manifest ID and disjoint output root; source remains read-only. Stage uses VPin's selective GameData writer, MAC and script hash checks, strict non-CODE byte comparison and all other stream hashes, with no-clobber publication. Added generated fixture tests. Linux and Windows generated-fixture tests passed; no real-table writes tested. Server-side approvals, expiry, process time limits for local CLI and per-table locks remain future work. The committed lockfile replaces the temporary transfer step.
- Added a prepublication upstream AST parser-error gate and aggregate audit receipt, plus release-executable positive/negative smoke coverage for operator opt-in, reviewed ID, collisions, syntax failures and independent MCP script readback. Latest CI pending. This is static syntax evidence, not runtime certification.
- Implemented destination-bound local approvals, 1–3600 second expiry, single-use exclusive claims, persisted outcome/receipt, status and discard commands. Retired the direct apply CLI to avoid bypassing transaction state. Expiry checked before claim and before publication; interrupted claims fail closed. Added concurrency/expiry/replay and release CLI integration coverage. No authenticated approval or crash-atomic state/output guarantee. Latest CI required.
- Added read-only --inspect-transaction for completed/interrupted claims and persisted prepublication candidate fingerprints. Compare destination with candidate/receipt, source fingerprint, MAC and planned script; never modify status, retry or infer authenticated provenance. Added generated-fixture and CLI tests. Older records without candidates remain inspectable. CI pending.
- Added preview-only typed numeric property plans for 13 fields across flipper, bumper, light and kicker; source hash, object index/name/type, stored expected value, lock state, finite values and conservative range checks, deterministic ID and recomputation. Separate property plan schema is validated independently. Generated fixtures and protocol error checks; latest CI pending. Implemented selective raw BIFF f32 property mutation in private staging, using exact typed/tag/bit checks, complete expected stream verification, unchanged GameData and unrelated hashes, upstream MAC calculation, AST gate and shared operator approvals. Transaction inspection supports property readback; existing script approval JSON shape retained. Added generated tests for all 13 tag mappings and property publication/transaction/replay. Latest CI required; real-table testing outstanding.
- Added four read-only replacement tools for a configured asset root: inspect/hash external media, PNG/JPEG preview, canonical PCM WAV preview and dual-input manifest validation. Require unique existing names, same decoded format/media parameters, source and replacement hashes, editor lock checks, bounded media, no-op refusal and deterministic manifest; preserve existing routing metadata in sound preview. Reused already locked image crate as a direct dependency, updating only root package dependency list. No asset apply support. Generated PNG/WAV fixtures and protocol error coverage; latest CI pending.
- Extract/import VBS, full extract/assemble and controlled copy-only modifications. No direct modification of a source table in the default path.
- Use plan/apply with user-reviewed change manifest, source SHA-256, expiring plan IDs, atomic output staging, verification and semantic diff. Refuse stale plans or target collisions. Preserve unknown data and original files.
- Add opt-in image and sound replacements and game item changes, each with round-trip validation. Test backups and crash recovery. Never execute embedded VBScript in the MCP process.

- PR #2 implements conservative raw image/PCM payload replacement, staged publication, dual-input hash verification, canonical asset-root binding, existing expiring local approval, typed readback and recovery evidence. Refuses hashed images, linked/bitmap images, malformed layouts, and mismatched metadata. Generated fixture tests exercise both asset transactions and stale/root mismatch rejection; MCP smoke covers positive media inspection and invalid files. No MCP write endpoint. Latest CI and licensed-table testing pending.

- Added typed global table-property planning and validation (seven stored physics fields, exact expected f32 bits, finite policy bounds, slope ordering and explicit raw record check). Two new read-only MCP tools (49 total). Local single-use transaction can patch the exact four-byte GameData field, preserving script and all other bytes/streams, verify MAC and typed readback and expose global property recovery evidence. Generated unit tests and executable protocol tests; CI pending.
- Added opt-in local copy-edit regression runner using temporary copies of three or more licensed/user-owned fixtures. Tests stored friction preview, approval, apply, candidate/receipt/MAC/readback and replay protection without runtime execution or original modifications; sanitized local report. Synthetic release smoke uses the same runner. Real-table execution outstanding.

- Implemented ordered batch manifests and two read-only MCP tools (51 total), 2–8 operations/48 KiB, one source revision, unique target conflict detection, combined slope checks and full manifest revalidation. Local operator transactions apply each operation to verified private alternating copies, compare regenerated intent excluding only source identity and derived ID, check cumulative final readback, revalidate inputs and publish a single final output with no-clobber and ordered receipts. Batch approvals bind the asset root where applicable. Generated mixed-asset and script/global tests cover success, replay, duplicate targets and failure after an earlier successful private step. Single-copy optimization, real-table batch regression and complete latest CI remain outstanding.

- Added explicit opt-in direct MCP source replacement (53 tools: 52 read-only, one destructive). Separate VPX_ENABLE_MCP_WRITES and VPX_ENABLE_SOURCE_WRITES flags, disjoint backup root, matching reviewed plan ID and explicit source-write confirmation. Source lock, path/alias policy, verified original backup, reuse of strict copy engines for all single-operation/batch plans, adjacent staged replacement, prepublication evidence and fingerprint rechecks. Read-only default and local copy CLI retained. Worker deadline 600s; unknown outcome/stale lock/manual recovery and filesystem race/metadata limitations documented. Generated source-write unit and release protocol tests. Latest CI and real-table tests pending.

- Added native structured comparison (54 total tools): paginated exact non-MAC stream differences, selected decoded stored settings and script hashes/first differing line, input rehash. Slot-level evidence rather than stable semantic object identities; full named-object/asset diff remains planned. Generated fixture and MCP tests pending CI.

- Added bounded backup catalog, root-bound evidence and timestamped history, original/candidate SHA-256 and MAC verification, source relation and guarded restore/redo via three MCP tools. Restore requires both write flags, explicit confirmation and exact current/candidate and original backup fingerprints, retains a new recovery record, and refuses legacy unbound or corrupted records. Missing-source recovery and arbitrary historical overwrite are not supported. Generated restore/redo, stale and corrupt backup tests; CI pending.
- Added named object and image/sound comparisons using unique ASCII-case-insensitive catalog names and raw stream hashes. Added/removed/modified/moved-only/unchanged/ambiguous groups, bounded pagination, source rehash and duplicate refusal. 59 total MCP tools (57 read-only, two opt-in destructive). Field-level semantic changes and expanded property allowlist remain next. Latest CI and licensed real-table testing pending.

## Milestone 3 — Runtime and compatibility

- Explicit permission for launching trusted Visual Pinball executables and capturing playfield images; use a controlled runtime, never auto-launch unknown scripts.
- Version-aware audio, texture and script compatibility rules for 10.8/10.9 and standalone/mobile, including conservative optimization policies.
- Analyze DOF, B2S, PinMAME, FlexDMD and external dependencies; no blind remediation of cabinet settings. Document static-analysis limits.

## Milestone 4 — Standalone table authoring and distribution

- General-purpose asset mapping manifests using standard image/audio files and named VPX assets and objects. Validate mappings independently of how source media was produced.
- Table creation via minimal templates, deterministic asset insertion, semantic diff and reviewable script edits. Preserve licensing and attribution for source assets.
- Community release workflow, signed hashes, Windows/macOS/Linux binaries, example agent workflows and contributor documentation.

## Next development priorities

1. Validate the implemented selective image and sound stream replacement through the existing local approval workflow, with exact metadata preservation, input fingerprints, typed readback and no-clobber publication. Complete current cross-platform CI.
2. Licensed real-table inspection and copy-edit regression; expand compatibility only when validated.
3. Validate the implemented seven global table physics fields and local copy-edit regression. Validate reviewed multi-operation transactions with explicit conflict detection, private intermediate copies and one final publication. Optimize to a single staging copy only after strict cumulative preservation gates are established.
4. Native table creation, asset insertion, and standalone distribution.

## Design principles

Read-only by default; use typed operations instead of arbitrary shell execution. Prefer structured native results over scraping text. Keep upstream dependencies upstream, submit reusable changes when appropriate, and gate writes behind explicit permission and review. Validation and runtime testing are independent requirements.
