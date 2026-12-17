# Engineering roadmap

## Milestone 0 — Initial read-only prototype (CI remediation in progress)

- Initial CI exposed missing direct schemars dependency and mismatched rmcp/macro versions. The feature branch addresses both, tests release binaries, and uploads artifacts on successful smoke tests. The 19-tool revision passed complete Linux, Windows and macOS CI. A subsequent 23-tool revision (b0e0496) passed the complete CI workflow on all three operating systems. The 28-tool asset revision exposed a private-field test fixture compile error, addressed in 34c0dcf; the latest revision still needs CI. The corrected asset and graph revisions passed cargo test and release compilation on Linux and Windows when checked; remaining checks and the new 34-tool revision are pending. CI now restricts automatic push runs to main and cancels superseded PR runs to reduce duplication. The prior 23-tool documentation head 1979f31 also passed the complete workflow. Retrieved Cargo.lock from successful run 49931563209 and inspected its package manifest; it contains 228 packages and matches current direct dependencies, but is not yet committed. The corrected 28-tool revision (34c0dcf) and 31-tool graph revision (11a432f) subsequently passed complete cross-platform CI. The isolated-worker revision passed Linux and Windows unit tests before supersession. The object-property revision failed compilation in the Primitive test fixture (expected Box<Primitive>); corrected in the 36-tool revision, which requires fresh CI. All three platforms and a committed lockfile remain acceptance gates.

- Native Rust stdio server, strongly typed tools, configurable trusted CLI backend.
- Table discovery, metadata, script, game items, assets, verification, audit, semantic comparison, optimization preview.
- Path validation, allowlisted operations, time/output limits, no arbitrary shell, no mutation.
- Acceptance: all platforms build, all protocol smoke tests pass against pinned upstream, generated `Cargo.lock` committed, version/feature matrix documented, manual verification with at least three licensed or user-owned real tables. Never include commercial table assets in fixtures.

## Milestone 1 — Native structured inspection (native catalogs, static graph, lexical script analysis and process isolation implemented; latest CI pending)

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
- CI now resolves dependencies only if Cargo.lock is absent, uploads the Linux lockfile before Rust tests, and uses --locked for test/build. Commit and review the newly generated lockfile once available.
- Next: run real-table regression on licensed/user-owned fixtures, commit lockfile, validate the full 38-tool revision, then implement copy-only transaction planning; richer object types and AST symbol/call-graph analysis remain follow-ups; evaluate OS-level memory/privilege limits before untrusted input workflows. No unused-asset or runtime binding claims.
- Return versioned domain schemas; preserve original unknown fields where relevant. Implement pagination and field projections; avoid embedding binary assets in JSON.
- Use native audit/diff APIs where practical; distinguish findings from parser failures. Maintain CLI fallback for commands with no stable library API.
- Add a capability/version handshake with tested VPXTool versions and per-operation availability; add fixture-based format tests and output snapshots.
- Expose MCP resources for table summaries and script chunks only after path checks. Add script search and cross-reference graph, treat embedded content as untrusted.

## Milestone 2 — Transactional development workspace (local copy-only prototype started)

- Implemented streaming source SHA-256, deterministic stateless exact script edit preview, and manifest recomputation/validation with full-file hash binding, unique literal matching, editor-lock checks and bounded fragments. No mutation, persistent transaction, approval or apply endpoint. Added unit and MCP error-path coverage. The 38-tool baseline fd48e0f passed full cross-platform CI (49938138150), including regression harness unit tests and release smoke tests. Current lockfile artifact predates the new direct sha2 dependency; regenerate and review before committing. Real-table runs remain outstanding.

- Implemented an experimental operator-only --apply-reviewed-plan CLI, not an MCP tool. Requires explicit write opt-in, reviewed manifest ID and disjoint output root; source remains read-only. Stage uses VPin's selective GameData writer, MAC and script hash checks, strict non-CODE byte comparison and all other stream hashes, with no-clobber publication. Added generated fixture tests. Latest CI required; no real-table writes tested. Server-side approvals, expiry, process time limits for local CLI and per-table locks remain future work. The new CI lockfile snapshot is available early, with a checksum/chunk transfer step only while no lockfile is committed.
- Extract/import VBS, full extract/assemble and controlled copy-only modifications. No direct modification of a source table in the default path.
- Use plan/apply with user-reviewed change manifest, source SHA-256, expiring plan IDs, atomic output staging, verification and semantic diff. Refuse stale plans or target collisions. Preserve unknown data and original files.
- Add opt-in image and sound replacements and game item changes, each with round-trip validation. Test backups and crash recovery. Never execute embedded VBScript in the MCP process.

## Milestone 3 — Runtime and compatibility

- Explicit permission for launching trusted Visual Pinball executables and capturing playfield images; use a controlled runtime, never auto-launch unknown scripts.
- Version-aware audio, texture and script compatibility rules for 10.8/10.9 and standalone/mobile, including conservative optimization policies.
- Analyze DOF, B2S, PinMAME, FlexDMD and external dependencies; no blind remediation of cabinet settings. Document static-analysis limits.

## Milestone 4 — Ecosystem / Spike2-VPX

- Independent adapter for Spike2-VPX-generated asset manifests. Match named images, sound files, and table objects; validate asset mapping before authoring changes.
- Table creation via minimal templates, deterministic asset insertion, semantic diff and reviewable script edits. Preserve licensing and attribution for source assets.
- Community release workflow, signed hashes, Windows/macOS/Linux binaries, example agent workflows and contributor documentation.

## Design principles

Read-only by default; use typed operations instead of arbitrary shell execution. Prefer structured native results over scraping text. Keep upstream dependencies upstream, submit reusable changes when appropriate, and gate writes behind explicit permission and review. Validation and runtime testing are independent requirements.
