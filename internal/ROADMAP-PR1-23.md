# Engineering roadmap

## Next milestone — Community Pipeline Public Preview

Start with [P1 — unified headless table review](COMMUNITY_PIPELINE_PROMPTS.md#p1). The first proof is a real example PR showing a 60% friction increase alongside compatibility findings and a verified candidate. Keep the existing pinned comparison as a control.

- [Post-PR 18 gap assessment, evidence, branch dependencies and sign-off](COMMUNITY_PIPELINE.md)
- [Copy-ready Codex prompts for each repository and PR](COMMUNITY_PIPELINE_PROMPTS.md)
- [GT requirements and release policy](GITHUB_PIPELINE.md)

## Release plan through 1.0

**Current milestone:** GT-01–07 and CI-01–06 are implemented. CI-07 profile comparison and CI-08 source-linked build evidence are partially implemented. P1 adds shared MCP/CLI build orchestration, canonical receipt-v2, and local two-root review; the pinned generated compatibility rehearsal remains a separate control. Hosted caller-revision selection, independent external engine trust and reusable companion workflows remain open. The compatibility matrix separates player build/platform from saved layout. [Compatibility matrix](../docs/COMPATIBILITY_MATRIX.md) · [Compatibility evidence](../docs/COMPATIBILITY_EVIDENCE.json) · [Pipeline scope](GITHUB_PIPELINE.md#project-integrity-and-deployment)

### P1 headless table review — implemented; hosted validation tracked on PR

The `feature/headless-table-review` work adds schema-v2 Rust receipts with a
distinct `vpx-mcp` producer, shared MCP/CLI assembly and project checks, and
`--table-review build|check|compare`. The comparison report preserves native
setting values and displays the generated 0.075 → 0.120 friction change as
+60%; it also keeps build/source hashes separate, compares paginated modeled
objects/assets/fields/dependencies, reports effective-script identities and
distinguishes scope drift, unknowns and incomplete evidence. Coverage loss is
still `unassessed`, never resolved. Golden vectors and a generated Windows CI smoke are in place. Local validation:
full locked Rust tests, format check, locked compiler check, Clippy, Python
discovery/syntax checks, and actionlint pass. The local VPXTool-backed smoke
was skipped because the pinned executable was unavailable; Windows CI installed
the pin and passed all checks, including the headless review smoke, on
PR #20 head `85cc4d0709660e581802667be8e679c016520103`
([run 50658953493](https://github.com/ajbergh/vpx-mcp/actions/runs/50658953493)).
A follow-up correctness review fixed exact-page-limit truncation, separated
unsupported field comparisons from truncated evidence, and ensures clipped
identities and incomplete data cannot satisfy scope or completeness checks.
It also hardens Markdown table output against untrusted markup and delimiters.
The current hosted validation for these follow-up changes is tracked on
[PR #20](https://github.com/ajbergh/vpx-mcp/pull/20). No release or table
content was published.

### P5 reviewed editor import — implemented on feature/reviewed-editor-import

`src/editor_import.rs` adds shared MCP (`vpx_project_create_working_copy`,
`vpx_project_plan_import`, `vpx_project_select_changes`,
`vpx_project_export_changeset`, `vpx_project_apply_import`,
`vpx_project_verify_import`, `vpx_project_reverse_import`) and headless CLI
(`--editor-import create-working-copy|plan-import|export-changeset|apply|verify|status|discard`)
services covering GT-22–27, CI-03–04, and CI-24 without launching VPX or
broadening write permissions.

Key invariants implemented and verified:
- Disposable working copies (`base.vpx`, `editor-copy.vpx`, `working-copy.json`) are created only outside tracked project roots with strict no-clobber checks and optional player-profile effective-script baselines.
- Base source/manifest/Git revision, `base.vpx` MAC/script bytes, and effective-script/sidecar state are revalidated before planning, export, claim, and final publication. Sidecar shadowing, shared folder scripts, and conflicting overrides block stale imports even when table bytes are unchanged.
- Scope selection supports subsystems (`lighting`, `physics`, `script`, `rendering`, `geometry`, `audio`, `timers`), named objects/fields, settings, scripts, and media; unsupported selections, duplicate identities, and rename ambiguities are explicitly rejected.
- `project_preservation` and exact BIFF byte-accounting distinguish proven incidental changes and `vpxtool_0_40_6_1072_empty_custom_info_tags` normalizations from unresolved native differences, blocking silent exclusion unless explicitly acknowledged.
- Approved edits apply through single-use `imp-*` transactions (`VPX_ENABLE_WRITES=1`, `confirm_apply`, TTL, cancellation checks, no-clobber destination, optional fresh VPXTool extraction) with rollback preview and independent rebuild verification.
- Local validation on `feature/reviewed-editor-import`: `cargo fmt --all -- --check`, `cargo check --locked`, locked Rust tests (including 6 new `editor_import` unit/regression tests covering 24 GI + 8 flasher + 2 unintended physics fields, script + unapproved GameData tampering, rename ambiguity, stale base, sidecar shadowing, shared folder script, unsupported fields, replay/no-clobber, cancellation, rollback, and verified normalization vs unknown streams), `cargo build --release --locked`, Python unit tests (`25` passed), `tests/smoke.py` (144 tools), `tests/editor_import_smoke.py` (CLI + MCP with pinned VPXTool 0.40.6), `tests/table_review_smoke.py`, and `actionlint` passed. P5a starter wrappers and hosted PR CI validation remain open until the PR runs.

### P6 reusable table release workflow — implemented on feature/table-release-workflow

`feature/table-release-workflow` adds `.github/workflows/vpx-table-release.yml`,
`scripts/vpx_table_release.py`, `schemas/table-release-v1.schema.json`,
`tests/test_table_release.py`, and `tests/table_release_smoke.py`, keeping the
engine release workflow (`.github/workflows/release.yml`) completely separate.
The reusable `workflow_call` workflow defaults to `publish: false` (dry-run,
`permissions: contents: read`), verifies merged-commit ancestry on the default
branch and tag uniqueness, enforces `rights`, `credits`, `dependencies`,
`manual_evidence` (refusing stale commit/artifact sign-offs), and
`known_limitations`, builds cleanly with the pinned P1 tools
(`scripts/vpx-table-ci-pins.json`), packages only allowlisted authorized files
with `SHA256SUMS.txt`, and extracts & verifies the package archive. Publication
requires `publish: true`, external `VPX_TABLE_RELEASE_POLICY=allow`, and
`VPX_TABLE_RELEASE_APPROVAL` scoped to exact commit/source/manifest/script and
output digest (or explicitly authorized `approved_extracted_tree_sha256`
equivalence when rebuild binary hashes differ). Note that P4a hosted evidence
(`ajbergh/vpx-example-table#2`) remains `incomplete_evidence` due to upstream P1
script-root configuration, so real table release publication also depends on
fixing effective-script root configuration or supplying manual sign-off and
external maintainer approval. No tags were created and no releases were
published.

Close the outstanding Table Engineering evidence and release gates below before making a 1.0 decision. R26 remains deferred until a supported OS-level isolation boundary and resource/cleanup controls are available and verified; the current local process wrapper is not sufficient to safely execute table code.

See the [table engineering plan](TABLE_ENGINEERING.md) for proposed tool contracts, profiles, project manifest, change-set example, merge rules, community workflow and acceptance tests. [Current capabilities](../docs/CAPABILITIES.md) and [tool reference](../docs/TOOL_REFERENCE.md) describe implemented behavior.

| Target | Outcome required to advance |
| --- | --- |
| 0.1.0-beta.1 | Release engineering was merged in [PR #8](https://github.com/ajbergh/vpx-mcp/pull/8); publication remains pending. Verify packaged smoke, dependencies, notices, SBOM, checksums and publication approval separately. |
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

## Compatibility delivery track

Use the [VPXCompat refactor tracker](VPXCOMPAT_REFACTOR.md) for status by requirement, the upstream detector inventory and the next implementation PR.

The [VPXCompat adaptation plan](../docs/COMPATIBILITY.md) owns the CI-01–24 acceptance criteria. CI-01–06 are implemented with generated evidence; CI-07–08 have an initial explicit-profile evidence evaluator. CI-14 has caller-supplied snapshot comparison, a standalone stdin/stdout entry point, local in-process comparison of two receipt-verified project builds, and a reusable workflow implementation on `feature/reusable-table-ci`. GT-16–20 have local unit and actionlint evidence on that branch; hosted caller evidence and repository-protection setup remain open. CI-09–13 and CI-15–24 remain open. The [GitHub pipeline](GITHUB_PIPELINE.md) owns their integration. Prior R-series completion statuses apply only to their original scope.

| Target window | Work | Exit evidence |
| --- | --- | --- |
| Beta 2 / 0.2 | GT-01–07 with CI-01–06 | Same VPX, different sidecar produces distinct deployment evidence. Search order, absent inputs, target builds and layout gaps are tested. |
| 0.3 | GT-15–19 with CI-07–08 and CI-14 | Complete profile-aware static analysis and clean base/candidate comparison; report new/existing/resolved/unassessed findings separately. Lost coverage never appears as a fix. |
| 0.4–0.8 | GT-22–34 with CI-09–13 and CI-22–24 | Domain audits, cross-repository fixtures, targeted playtests and reviewed copy remediation. |
| Independent, optional | CI-15–21 | Private incremental catalog, VPS and community script matching, read-only archives and sanitized exports. Core builds remain offline-capable. |
| 0.9 / 1.0 | Compatibility evidence and R26 review | Publish supported targets, regression coverage, unresolved cases and manual results. Keep runtime isolation a separate decision. |

### Project integrity review

GT-02–05 now check the prepared binary, Git revision when available and exact embedded script bytes before publication. Regression fixtures cover changed source after staging, cancellation before publication, Git drift, legacy script encoding and shared-folder scope changes. GT-04 reuses each tree inventory across comparisons and includes the optional repeat in the overall exact-match result. CI-14 counts findings during classification. These checks leave the representative corpus, trusted snapshot generation and hosted release gates open.

### P2 reusable table CI — local branch evidence

`feature/reusable-table-ci` adds the `workflow_call` workflow, an immutable P1 source/tool pin file, event-aware revision resolution, clean-checkout and runtime tool verification, sanitized report generation, and externally gated candidate packaging. The engine is rebuilt once from its pinned P1 source and both project roots use that same binary; its runtime digest is recorded per run rather than claimed as a reproducible release hash. Branch review changed candidate packaging to use the manifest's configured output and verify it against the receipt digest, and made merge-ref identities event-derived. The P2 helper's 12 generated tests passed, and repository-wide Python discovery passed (25 tests), covering fork/base/head handling, dispatch and push guards, malformed pins, checkout drift, report-path restrictions, sanitization and a positive checksum package. The pinned P1 Git revision, normalized Cargo.lock digest, catalog, VPXTool pins, and Rust/Cargo toolchain verified locally. Repository-wide `actionlint`, Python bytecode compilation and pin JSON parsing passed. The Windows CI workflow passed on PR #21 head `00750dffe311405c8d4764dde6d12b60462cef05` ([run 50671408363](https://github.com/ajbergh/vpx-mcp/actions/runs/50671408363)), including workflow lint, Python discovery, locked Rust checks/tests/build, VPXTool smoke and the pinned compatibility rehearsal. This repository still has no caller, so GitHub has not invoked the reusable workflow itself; the P3 template/example adoption must test that path. See the detailed caller contract and maintainer protection requirements in [COMMUNITY_PIPELINE.md](COMMUNITY_PIPELINE.md#p2-reusable-workflow-contract).

### GT-07 / CI-05–06 implementation evidence

The tested source revision is `17c87492192a4135c5b4f650e40d1eca3c8071b7`.
Its release executable advertised `0.1.0-beta.1`; the compatibility report
records its SHA-256 and exact 132-tool runtime inventory so matching beta
version strings cannot conceal different builds. The report also binds the
VPXTool 0.40.6 executable digest, Windows x64 platform, generated 1072/1080
structural results, and companion revisions. Locked Rust validation passed
(208 tests, 3 ignored), Python discovery passed (12 tests), actionlint passed,
and release plus companion smoke passed. The explicit 2051 and 7328 profiles
were exercised statically on generated 1072; player execution/gameplay was not
run. The Windows hosted workflow passed on PR #14 head
`64eaf669da01e33f14de4453bfa4327353de499e`
([run 50531565600](https://github.com/ajbergh/vpx-mcp/actions/runs/50531565600)).
That PR was squash-merged as
[efe2bc8](https://github.com/ajbergh/vpx-mcp/commit/efe2bc8aad3adeeaf83faeb6c1aa73f200f3fd69);
the post-merge Windows workflow passed at
[run 50532652545](https://github.com/ajbergh/vpx-mcp/actions/runs/50532652545).
See [COMPATIBILITY_EVIDENCE.json](../docs/COMPATIBILITY_EVIDENCE.json) and the
[coverage boundaries](../docs/COMPATIBILITY_MATRIX.md).

### CI-07/08 initial profile-evidence evaluator

`vpx_compare_player_versions` compares 1–8 caller-selected player build and
platform profiles without reading a VPX file or deriving player identity from
saved layout. The strict v2 rule catalog binds each build outcome to reviewed
source revisions: issue-reported affected/unaffected points remain distinct
from a source-reviewed fix and an unresolved issue change. Unlisted
build/platform pairs return `unknown`; explicitly disabled rules remain in
the result with their source evidence. This does not execute detectors,
identify table-specific candidates, or establish player/gameplay behavior.

`vpx_compare_compatibility_findings` compares caller-supplied normalized
snapshots with stable JSON/Markdown output. It requires identical engine,
catalog and analysis-configuration digests, explicit player profile, and
check/version set. Coverage loss is represented as unassessed rather than
resolved. The service does not validate snapshot provenance or execute
detectors. The new producer generates snapshots from pinned inputs. Broader policy enforcement remains open. Output contains only stable IDs, SHA-256
identities, severities and safe coverage reason codes, not paths or source
text. Finding IDs should hash check, rule and normalized subject identity,
excluding severity and changing evidence so detail changes do not masquerade
as new or resolved findings. The release executable's
`--compare-compatibility-findings` command accepts the same request over stdin
and emits the versioned report without starting MCP or requiring VPXTool.

Initial validation on this increment: `cargo check --locked`, formatting,
locked Rust tests (218 passed, 3 ignored), Python discovery (12 tests),
actionlint, release build and Clippy passed. Clippy reports existing warnings;
none originated in the compatibility diff module. The VPXTool-backed release
smoke passed with 134 tools, including CLI checks for valid output, mismatched
context, malformed JSON, extra arguments and the input-size limit. The pinned
companion smoke passed. Player execution was not run.

## Implementation queue

These are proposed work packages in review order. IDs preserve the original sequencing without reserving GitHub PR numbers. P0 covers prerequisites for collaboration, P1 expands safe editing and reporting, and P2 covers integrations. Split changes when separate validation is useful.

| ID | Priority | Deliverable | Status |
| --- | --- | --- | --- |
| R09 | P0 | Roadmap, architecture decisions and profile design. Implement and test profile filtering separately. | Complete and merged in PR #10; active profile coverage and denial behavior are tested. |
| R10 | P0 | Authorized real-table harness, preservation checks and measured benchmarks | Implementation complete — reports capture sanitized versions, host and exact tool inventory and pin full discovery; authorized fixture and measured benchmark evidence remain pending. |
| R11 | P0 | Environment diagnostics, installation checks and native MCP client tests | Implementation complete — startup-independent `--doctor` reports stable, path-redacted readiness checks. Codex CLI native discovery, version query, table enumeration and a summary metadata read are tested. The VS Code Codex extension did not return a VPX tool result; its installed update requires an extension restart, which was not triggered. |
| R12 | P0 | Versioned manifest, project discovery and workspace boundaries | Complete — strict schema-v1 TOML validation and read-only discovery/open tools enforce workspace separation and path boundaries. |
| R13 | P0 | Staged extraction and no-clobber assembly | Complete — pinned VPXTool 0.40.6 operations require `VPX_ENABLE_PROJECT_WRITES=1`, validate private staging and refuse existing destinations; all three supplied tables passed extraction and assembly. |
| R14 | P0 | Round-trip comparison and preservation reports | Complete — exact extracted-tree and native comparisons, explicit semantic drift, empty unverified-normalization allowlist, and unknown changes retained; all three supplied tables were exercised and residual streams remain unclassified. |
| R15 | P0 | Consolidated semantic comparison with explicit coverage gaps | Complete — `vpx_compare_coverage` aggregates exact streams, named objects/assets and optional selected fields without implying semantic equality from incomplete coverage. Selected-object changes include bounded per-domain summaries alongside paginated detail. |
| R16 | P0 | VPX Editor import preview, scope detection and incidental change review | Complete — `vpx_project_review_editor_save` binds review to the caller-pinned base hash and preserves in-scope, out-of-scope, unclassified and raw-stream findings; applies nothing. |
| R17 | P0 | Portable change-set schema, generation and validation | Complete — schema-v1 envelopes wrap validated same-source batch plans, use deterministic content IDs, and remain preview-only until a separately reviewed application. |
| R18 | P0 | Reviewed application, verified reversal and recovery | Complete — `vpx_changeset_apply` revalidates the exact envelope and publishes a no-clobber copy through single-use transactions; `vpx_changeset_reverse` emits a verified inverse preview for supported script and scalar property edits. Source writes are not part of this flow. |
| R19 | P1 | Three-way conflict analysis using a common base | Complete — read-only `vpx_merge_analyze` validates both portable change sets against one exact base, reports duplicates and conflicts, and validates compatible scalar/script candidates without applying them. Unsupported operation kinds are explicitly manual-review-only. |
| R20 | P1 | Conservative merge execution and independent candidate validation | Complete — provenance-bound merge plans combine supported edits, pass the existing batch validator, apply only through single-use copy transactions, and independently rebuild published candidates. Conflicts and unsupported operations fail closed. |
| R21 | P1 | Project-wide checks and versioned JSON and Markdown CI reports | Complete — `vpx_project_check` emits schema-v2 JSON and Markdown with receipt verification, lifecycle, native parse/MAC checks, static diagnostics and coverage gaps. |
| R22 | P1 | Object coverage, dependency-safe editing and group transforms | Complete for the reviewed supported-layout scope — common-pivot translation/rotation/scaling and explicit-reference alignment cover wall/ramp/rubber shapes, canonical invisible polygon triggers, shaped playfield lights, supported flashers, and center anchors across supported object types. Center-anchor transforms alter anchor coordinates only, not object dimensions or orientation; trigger centers stay coupled to the control-point mean. Grouped GI property preservation, TextBox lifecycle and selected typed edits, rubber snapshots, dependency-checked tail removal, and fail-closed rename for unreferenced items are covered. Rename/removal require an empty script; no cascading rewrite or slot reindexing occurs. Unsupported layouts and broader dependency rewriting remain explicit limits, not implied support. Negative scale factors preserve polygon point order, so collision/runtime behavior is unverified. |
| R23 | P1 | Performance audits and optimization previews | Static cross-domain resource tradeoff profiles implemented — schema-v3 `vpx_audit_performance` aggregates source-bound mesh/image/audio sizes and explicit estimates, ranks up to 64 mesh candidates by unused decoded vertex-buffer bytes, and groups stored versus estimated resource measures by domain. The measures are not combined into a savings score and do not predict runtime memory/FPS. Schema-v3 asset audit adds bounded known-PNG/JPEG structural validation, stored-dimension mismatch evidence, and a bounded plain-PCM parameter/payload check. Existing mesh previews remain read-only; quality judgment and empirical runtime benchmarking are separate evidence gates. |
| R24 | P1 | Physics analysis followed by lighting and visual comparison | Static analysis and metadata-gated comparison implemented — includes physics inventory/framework-name candidates, VPX 10.8 desktop lighting inventory with unvalidated same-table median proposals, schema-v4 primitive/flasher rendering inventory with unresolved stored image/material links grouped by source type/relation, selected typed physics/light field comparison, and rooted PNG/JPEG pixel comparison gated on capture metadata and dimensions. Dynamic references, renderer output, perceptual quality and gameplay equivalence are not inferred. |
| R25 | P2 | Read-only cabinet and dependency diagnostics | Complete — `vpx_audit_cabinet_dependencies` correlates lexical integration evidence with known candidate files under up to two explicitly configured installation roots. Dynamic paths and unknown install layouts stay uncertain; a missing known candidate is not proof of absence. |
| R26 | P2 | Optional runtime controller prototype and failure tests | Deferred — the current process wrapper cannot provide an OS-level isolation boundary for table code; do not expose or run a controller until containment, resource limits, cancellation and cleanup are verifiable. |

For each increment, record tested revisions, evidence, unsupported cases and follow-up work here. Keep the existing beta release gates and the validation requirements below. Proposed releases and tool names are subject to change.

### R09 progress — profile discovery filtering

The `VPX_TOOL_PROFILES` environment variable selects a comma-separated union of currently implemented `inspect`, `audit`, `author`, `optimize`, `project` and `cabinet` tool categories. An unset variable preserves the full existing tool list; `full` explicitly does the same. Profile filtering hides routes from `tools/list` and rejects direct calls to hidden routes, but does not grant write or runtime authorization. The project profile includes R12 discovery, R13 extraction/assembly, R14 round-trip checking and R16 editor-save review; project artifact writes separately require `VPX_ENABLE_PROJECT_WRITES=1`. The cabinet profile includes static dependency evidence and optional configured-root candidate checks; `runtime` remains unavailable. R09's validation below records the profile behavior at that earlier increment; later cabinet availability is verified in R25.

**Validation:** locked Rust tests (139 passed, 3 ignored), release build, Python regression harness tests, and release-binary profile protocol smoke passed. The smoke verifies complete category coverage for all currently registered tools, schema compatibility, hidden-call denial, full-default compatibility, and unavailable-profile refusal. The project category was added with R12 and is part of active-profile coverage. The full VPXTool-backed table smoke was not run because VPXTool is unavailable in this environment. Add cabinet or runtime categories only alongside their capabilities.

### R10 progress — preservation and evidence tooling

The authorized-table inspection and copy-edit harnesses write schema-version-2 reports containing sanitized executable versions, host OS/architecture, and exact tool inventory. Their MCP runs pin the full profile so caller settings do not reduce coverage. Harness unit tests cover version-token extraction without retaining command paths. Existing generated preservation tests and opt-in replay benchmarks remain available.

**Validation:** `cargo test --locked` passed (137 passed, 3 ignored); Python regression tests passed (4 tests); Python harness syntax validation passed; and the release-binary profile protocol smoke passed. The full VPXTool-backed table smoke was not run because VPXTool is unavailable. No licensed fixture, representative-host benchmark, or runtime result is claimed; those evidence gates remain deferred.

### R11 progress — startup diagnostics

The standalone `--doctor` command works without initializing the MCP server and emits schema-versioned JSON with stable codes, recovery guidance, and no configured filesystem paths or raw command output. It validates the table root, tool-profile configuration, and VPXTool's fixed version command; optional source-write/backup readiness is reported separately from server readiness. An unrecognized but successful VPXTool version response is surfaced as a warning rather than a false failure. Diagnostics never enumerate tables, alter files, or launch Visual Pinball.

**Validation at the R11 increment:** `cargo test --locked` passed (139 passed, 3 ignored), `cargo build --release --locked` passed, Python regression tests passed (4 tests), Python syntax validation passed, and the doctor smoke passed against the release executable. The smoke covers startup-independent invocation, missing/invalid settings, path redaction, source-write readiness, and argument rejection. At that time, native MCP client setups and the VPXTool-backed table smoke were deferred; current Codex CLI discovery/version/list/summary results and VPXTool evidence are recorded under REL-05 and the GT-07/CI-05–06 implementation evidence above.

### R12 progress — versioned project manifests and boundaries

Projects use strict `vpx-project.toml` schema version 1 manifests and `vpx_project_discover` / `vpx_project_open`. `VPX_PROJECTS_ROOT` must be a separate existing root from table, asset and output roots. Discovery is bounded and does not follow symlink/reparse directories; invalid manifests are listed with a stable code. Open rejects traversal, unsafe Windows path components, links/reparse points, unsupported formats/schema, overlapping source/build directories, and manifest policies that weaken host write/backup safeguards. Toolchain version fields are informational and never select an executable. R13 uses fixed VPXTool 0.40.6 extraction and assembly in private staging. Extraction publishes only after validating a regular-file tree and refuses an existing source directory; assembly verifies the candidate and publishes only to an absent build filename. Both require the separate `VPX_ENABLE_PROJECT_WRITES=1` opt-in and never modify the source table.

**Validation:** `cargo test --locked` passed (139 passed, 3 ignored), `cargo build --release --locked` passed, Python regression tests passed (4 tests), harness syntax and client example parsing passed, and release MCP smoke verified doctor behavior, all profile categories, project discovery/open, invalid-manifest reporting, root-relative confinement, and overlap refusal. The VPXTool-backed table smoke remains unavailable because VPXTool is not installed; project manifest smoke uses generated fixtures and does not require table extraction.

### R13 progress — staged extraction and assembly

`vpx_project_extract` extracts a table-root-relative source into the manifest source directory using the fixed VPXTool 0.40.6 CLI. `vpx_project_assemble` assembles the source directory to the manifest build filename, verifies the staged VPX with VPXTool and the native parser, then publishes without overwrite. Both require `VPX_ENABLE_PROJECT_WRITES=1`, use private temporary staging, reject linked/unsupported extracted entries, verify source stability, and clean staging on completion/failure. Table sources are never modified.

**Validation:** focused project/backend tests cover fixed argument order, deterministic tree fingerprints, directory/file no-clobber publication, and rejection of existing targets. Against all three supplied Example_Tables fixtures, extraction and assembly completed, repeat publication was refused, and source-file hashes remained unchanged. A disposable direct VPXTool extract/assemble candidate also passed MAC verification.

### R14 progress — round-trip preservation

`vpx_project_roundtrip` builds and verifies a private source snapshot, compares the base, source snapshot and re-extracted trees, and optionally repeats assembly. Schema v2 adds GT-04 evidence for observed metadata, selected semantics, named asset changes, loss and unknown records. The narrow VPXTool 0.40.6 format-1072 empty-tag rule preserves the raw stream difference in the report. Physical container encoding and uncovered records remain explicit. [Preservation contract](GITHUB_PIPELINE.md#round-trip-preservation)

**Validation:** generated tree-comparison tests cover exact hashes, added/removed/modified files and empty directories. Round-trip checks ran on all three supplied fixtures. Each reported no selected semantic drift but retained unknown native-stream differences (2, 207, and 179 streams respectively), with no exact-file-match claim or unverified normalization allowlist.

### R15 progress — semantic comparison coverage

`vpx_compare_coverage` aggregates the existing exact non-MAC stream, unique-name object, unique-name image/sound, and optional selected decoded-field comparisons. It reports page completeness, ambiguous identities, unsupported/truncated selected properties and always-uncovered semantic/runtime areas. Exact file identity is distinguished from incomplete semantic coverage; incomplete comparisons never return a semantic-equality claim.

**Validation:** focused generated-table tests cover exact-byte results, detected object/field differences and persistent uncovered-area reporting. MCP smoke assertions cover aggregate exact results and coverage metadata.

### R16 progress — editor-save review

`vpx_project_review_editor_save` compares two table-root-relative files only when the caller supplies the exact expected base SHA-256 and a non-empty bounded scope. Scope supports named objects/assets, selected object fields, script and selected settings. Incidental and unknown record changes remain visible, ambiguous identities stay unclassified, unmatched expectations are reported, and no change is applied.

**Validation:** generated-table tests cover in-scope selected fields, an incidental out-of-scope object, raw stream retention, duplicate/invalid scope refusal and base mismatch handling. Same-file scope review returned exact matches for all three supplied tables; source hashes remained unchanged. External licensed-table, host, client and runtime evidence gates remain deferred.

### R17 progress — portable fingerprint-bound change sets

`vpx_changeset_create` wraps an existing typed same-source batch preview in a portable schema-v1 envelope. `vpx_changeset_inspect` verifies a deterministic domain-separated content ID without filesystem access; `vpx_changeset_validate` recomputes all batch plans against the exact table and configured inputs. Paths remain root-relative, payload size and description are bounded, and change sets never authorize application.

**Validation:** generated-table tests cover serialization round-trip, operation summary, content tampering, stale source and wrong-path rejection. At R17 completion, the author profile and full protocol smoke covered all three tools in a 113-tool inventory; locked Rust tests passed (151 passed, 3 ignored), along with release build, four Python regression tests and VPXTool-backed smoke.

**R13–R16 verification update:** VPXTool's `git:v0.40.6` version output is parsed correctly, and the exact project-tool pin is 0.40.6. All three supplied tables passed MAC checks, aggregate self-comparison, editor-save self-review, staged extraction, assembly and private round-trip analysis; original table hashes were unchanged. Round-trip results are deliberately `unknown_differences`: no selected script/settings drift was detected, but native stream changes remain unclassified (2 / 207 / 179), so exact preservation is not claimed.

### R18 progress — reviewed apply, inverse preview and transaction recovery

`vpx_changeset_apply` requires `VPX_ENABLE_WRITES=1`, an exact `expected_changeset_id`, `confirm_apply:true`, a bounded transaction lifetime and a configured `VPX_OUTPUT_ROOT`. It rechecks the envelope, source path, source fingerprint and all embedded plans, then uses the existing single-use approval/claim engine to publish only to a new destination. The source table is never overwritten. The returned transaction ID can be checked with the local status and inspection commands; interrupted claims are reported as unknown and are not replayed.

`vpx_changeset_reverse` checks the current candidate against the original proposed table and script fingerprints before generating a new inverse preview. Reversal is currently limited to script, allowlisted object scalar and global scalar property changes, and refuses ambiguous, stale, structural, asset or otherwise non-lossless cases. The inverse remains preview-only and must be explicitly reviewed and applied as a separate no-clobber copy; otherwise recovery uses a separately verified original or backup.

**Validation:** `cargo test --locked` passes (153 passed, 3 ignored), `cargo build --release --locked` passes, four Python regression tests pass, and the VPXTool-backed smoke passes with a 115-tool inventory. Generated VPX and MCP tests apply a two-operation portable set, verify receipt/readback and unchanged source, refuse missing confirmation, wrong IDs, repeated publication and stale candidates, and apply an inverse back to the original script/property values. Recovering a candidate does not imply runtime/gameplay certification.

### R19 progress — common-base conflict analysis

`vpx_merge_analyze` accepts two R17 change sets and one base path. It independently revalidates both complete plans against the same source fingerprint and path before classifying operations. Identical plans are deduplicated; differing values for the same scalar property and overlapping script ranges are conflicts; disjoint edits are not called merge-safe until combined validation succeeds. For supported script and scalar property sets it returns a deterministic combined plan ID when the existing batch validator accepts the candidate. Disjoint script fragments are identified but still require a later merge-execution step. Structural, media, reference, collection and other unsupported operations require manual review; this report never applies changes.

**Validation:** `cargo test --locked` passes (156 passed, 3 ignored), `cargo build --release --locked` passes, four Python regression tests pass, and the VPXTool-backed smoke passes with a 116-tool inventory. Generated VPX and MCP tests cover order-independent compatible scalar contributions, exact duplicate deduplication, divergent same-target values, overlapping and disjoint script edits, stale common-base refusal, author-profile visibility, and preservation of source hashes.

### R20 progress — conservative merge and candidate verification

`vpx_merge_plan` binds both parent change-set IDs and the merged portable change set in a deterministic merge envelope. It deduplicates identical operations, combines disjoint supported script edits into one bounded unique fragment, and reruns the batch planner for target conflicts, dependencies and coupled table values. Unsupported operations, overlapping scripts, oversized/ambiguous spans and failed validation are refused. `vpx_merge_validate` rechecks the envelope and current base.

`vpx_merge_apply` requires the exact merge ID, explicit confirmation and the same opt-in, single-use no-clobber transaction engine as R18. `vpx_merge_validate_candidate` rebuilds the merged candidate in private staging, verifies its MAC and compares exact output fingerprints to the published candidate. It reports mismatches and never repairs files. No source overwrite path was added.

**Validation:** `cargo test --locked` passes (156 passed, 3 ignored), `cargo build --release --locked` passes, four Python regression tests pass, and the VPXTool-backed smoke passes with a 120-tool inventory. Generated tests and MCP smoke exercise duplicate deduplication, disjoint script composition, explicit conflict refusal, merge-ID rejection, apply receipts, source preservation, private candidate rebuilding, MAC verification and exact output matching. A deliberately modified candidate is reported as differing; no automatic repair occurs.

### R21 progress — project-wide checks and CI reports

`vpx_project_check` is read-only and returns a versioned JSON result with deterministic Markdown. It inventories the complete manifest source tree, reports absent artifacts explicitly, and for an available build captures its fingerprint, native format version, MAC verification, aggregate static reference-resolution counts, and script-audit severity counts. It reports unresolved/ambiguous references and script errors without executing table code; the schema and Markdown explicitly state that runtime behavior is untested. The `project` tool profile, smoke inventory, tool reference, capability summary and project engineering guide now include this check.

**Validation:** `cargo test --locked` passes (159 passed, 3 ignored), `cargo build --release --locked` passes, four Python regression tests and smoke-harness syntax validation pass, and the VPXTool-backed release MCP smoke passes with a 121-tool inventory. Generated-project tests cover incomplete/missing artifacts, deterministic Markdown, valid native build/MAC checks, static coverage counters, invalid build reporting, source stability and unchanged inputs. The smoke verifies project-profile exposure and the schema-versioned report. The output is read-only and records that no runtime test occurred.

### R22 progress — object coverage, dependency-safe editing and group transforms

`vpx_plan_group_transform` previews a common-pivot 2D translation, rotation or scaling over 2–8 explicitly selected wall, ramp, rubber, canonical invisible polygon-trigger, shaped playfield-light or supported flasher shapes. Negative scale factors reflect coordinates around the corresponding pivot axis; point order remains unchanged, so contour winding reverses and collision/runtime behavior is not verified. Polygon trigger centers are updated with their control-point mean; noncanonical centers are refused. Typed `VCEN` component edits cover translation, rotation, scaling and explicit-reference alignment of center anchors for flippers, bumpers, kickers, gates, plungers, spinners, timers, decals, point lights and point triggers; positioned flashers, primitives and hit targets use their existing scalar position fields. These transforms move anchor coordinates only; object dimensions and orientation remain unchanged. The plan can contain up to 16 sequence steps, allowing up to eight center-only selections. The tool validates exact source and item identities, refuses locked, duplicate/ambiguous, part-grouped and unsupported layouts, and emits a normal private-simulated authoring-sequence plan. Batch authoring supports multi-item property edits; generated-table regressions translate eight center objects while preserving an unselected TextBox and the source, align center-only objects to a polygon reference edge, rotate and scale center anchors around a shared pivot, and cover point-light/trigger/flasher centers. Grouped GI edits preserve both colors. Text boxes now have append, configured duplication, conservative tail removal, read-only property snapshots, and reviewed typed edits for transparency, explicit DMD state and font/background RGB. Rubber snapshots expose bounded physics, geometry, override and material-reference fields without returning full control-point payloads. Text-box x/y is the first corner in the 1000×750 backdrop coordinate space; new boxes default to 100×50 units, and duplication translates both corners while preserving dimensions. Unreferenced-item rename requires an empty script and fails closed on detected stored dependencies; supported item, asset, material and collection removal is dependency-gated and tail-only, with no cascade or reindexing. Unsupported object/layout forms remain explicitly refused.

**Validation:** TextBox generation, custom-size duplication with exact non-position-byte preservation, backdrop-bound refusal, tail removal, bounded display-property snapshots, copy-only typed edits and center-anchor group transforms are covered by Rust tests; the MCP smoke creates, inspects, discovers typed fields, applies/restores transparency, duplicates, and removes a generated text box. The latest full validation is recorded below. Unsupported object/layout forms continue to fail closed.

### R23 progress — performance audits and optimization previews

`vpx_audit_performance` now aggregates source-bound static primitive mesh metrics with embedded image and sound payload sizes. It reports a conservative RGBA32 estimate, an integer-PCM WAV duration only when every sound is recognized, explicit mesh coverage, a schema-v3 review queue of up to 64 mesh candidates ranked by unused decoded vertex-buffer bytes, and a cross-domain resource profile comparing stored and estimated measures with per-domain caveats. Image storage and RGBA32 estimates, mesh stream and decoded base-buffer metrics, and sound payload bytes are presented separately, not collapsed into a common savings score. The unused-vertex byte count describes unused records only; each candidate points to the exact preview tool for review and is not guaranteed final savings. The schema-v3 asset audit validates bounded embedded PNG/JPEG payloads when the stored path extension identifies the format, reports decode-policy failures and stored-versus-decoded dimension mismatches, and counts skipped unknown formats. It also checks nonempty stored sound payloads against a bounded plain-PCM parameter/alignment policy; nonmatches may be other formats or unsupported parameters, not corrupt audio. These structural checks are not quality judgments. Existing exact mesh optimization previews remain read-only and preserve triangle-corner attributes; no automatic optimization or deletion is introduced. Runtime performance benchmarking remains separate.

**Validation:** `cargo test --locked` passes (164 passed, 3 ignored), `cargo build --release --locked` passes, seven Python regression tests and smoke-harness compilation pass, and the VPXTool-backed release MCP smoke passes with a 123-tool inventory. Generated-table and protocol tests cover empty-report shape, source binding, stale revision refusal, and unchanged input. The report labels estimates and explicitly disclaims measured runtime memory and FPS.

### R24 progress — physics analysis followed by lighting and visual comparison

The existing typed object-field comparisons expose selected physics, geometry, rendering, flags and references for a uniquely named item; changes are grouped by domain as well as exposed through paginated field details. Global table physics settings and physics materials are independently readable. `vpx_analyze_physics` aggregates these stored settings, physics-material ranges and object override/reference coverage, while literal framework-name matches remain candidates rather than integration claims. Schema-v4 `vpx_analyze_lighting` summarizes stored light/flasher/reflection fields and shared state-source links, adds primitive/flasher rendering-configuration counts for visibility, static/3D mesh, image/material/map settings, reports unresolved stored image/material links grouped by source object type and relation, and proposes within-table median intensity/falloff values for visible VPX 10.8 desktop role groups with at least three peers. These counts describe stored configuration, not renderer results; proposals are unvalidated and require human review and visual validation, and shared state links do not establish GI behavior. Missing-link counts exclude dynamic/script references. `vpx_compare_coverage` retains exact native stream and named-object changes while an optional selected-field comparison reports stored physics or lighting differences. `vpx_compare_screenshots` compares rooted PNG/JPEG captures only when caller-supplied camera/render/lighting metadata and dimensions match; it reports exact pixel metrics and does not infer perceptual or gameplay equivalence.

**Validation:** `cargo test --locked` passed (167 passed, 3 ignored), `cargo build --release --locked` passed, seven Python regression tests passed, and the VPXTool-backed release MCP smoke passed with a 124-tool inventory. Focused tests cover changed light intensity/color, identical and changed pixels, metadata and dimension mismatches, rooted-path refusal and bounded decoding. The screenshot smoke confirms the real MCP route and unchanged inputs.

### R25 progress — read-only cabinet and dependency diagnostics

The `cabinet` profile exposes read-only ROM, stored-reference, lexical script-dependency, event-handler and consistency evidence. `vpx_audit_cabinet_dependencies` identifies static hints for DOF, B2S, PinMAME, FlexDMD/UltraDMD, external scripts and dynamic code, and checks known component candidates under optional `VPX_CABINET_INSTALL_A_ROOT` and `VPX_CABINET_INSTALL_B_ROOT`. It reports supporting script lines and relative candidate paths; dynamic paths remain uncertain and missing known candidates are not proof of absence.

**Validation:** `cargo test --locked` passes (168 passed, 3 ignored), `cargo build --release --locked` passes, seven Python regression tests and harness compilation pass, `git diff --check` passes, and the VPXTool-backed release MCP smoke passes with a 125-tool inventory. A focused Rust test compares known candidate paths under two configured installation roots without reading or changing external files. Runtime execution was not attempted.

### R26 status — runtime controller deferred

The optional runtime controller is not implemented, and the `runtime` profile remains unavailable. A bounded subprocess timeout and process termination alone do not isolate VPX table scripts or dependencies from the host. This repository's safe-execution policy excludes arbitrary shell and runtime VBScript execution, so a controller must wait for a supported OS-level sandbox/containment design with testable resource limits, cancellation and process-tree cleanup; no supplied table was launched.

## Remaining Table Engineering plan items

These are evidence, compatibility and distribution deliverables in addition to the implemented roadmap increments. Passing generated tests or a protocol smoke does not by itself satisfy real-host or release qualification.

| Plan area | Outstanding work | Current evidence/status |
| --- | --- | --- |
| Beta REL-01/02; 1.0 representative-table gate | Complete authorized inspection and copy-only preservation/recovery evidence across supported layouts; collect results for at least 25 representative tables, including exclusions. | The three supplied VPX 10.9 examples pass the sanitized read-only inspection regression and opt-in friction-edit regression on temporary copies, rerun against this release on Windows AMD64 with VPXTool 0.40.6. All three passed independent readback, MAC/receipt checks, recovery inspection, replay rejection and unchanged-original checks; the broader corpus target (25) and mutation coverage remain open. |
| Beta REL-03; performance evidence | Run the opt-in generated dependent-replay benchmark on supported hosts and report host/tool versions, sizes, timings, memory and logical equality. | Generated runs on Windows 10 Pro / Ryzen 5 3600 with Rust 1.100.1, VPX MCP 0.1.0-beta.1 and VPXTool 0.40.6. Dependent replay (three trials): 20,480-byte input, 3,147,060-byte generated assets, 3,170,304-byte outputs; logical states matched. Single-stage preview was 1,080–1,100 ms, copy preview 1,259–1,265 ms and reviewed apply 1,097–1,104 ms. Sampled test-process working set peaked at 23,224,320 bytes; this is not peak heap. Independent append (one run): eight operations, 9,478,144-byte outputs, equal logical states; batch plan/apply 649/1,063 ms versus sequence plan/apply 1,831/1,820 ms. These are generated workloads on one host, not representative-table, repeated-host or runtime results. |
| Beta REL-04; compatibility | Maintain separate VPX 10.7, 10.8 and 10.9 evidence by editor build, layout, inspection, native edits, round trip and gameplay. | VPX 10.8.0.2051.28dd6c3 opened all three supplied example tables in editor mode, plus an MCP friction-edited temporary copy of Basic Example (friction readback 0.25); each file's SHA-256 was unchanged by its editor open and the original table remained unchanged. This is open/parse interoperability evidence only: no VPX-native edit, save/round trip or gameplay was tested. The supplied VPX 10.9.0 installation is present; no 10.7 installation was found at the checked C:\\ and D:\\ roots. |
| Beta REL-05; client integration | Test Codex CLI and the VS Code Codex extension separately for native discovery, version query, table enumeration and metadata read without shell fallback. | Codex CLI 0.153.4 was tested using ephemeral `--ignore-user-config` configuration: native `vpx_version` and `vpx_list_tables` calls returned VPXTool 0.40.6 and all three supplied table names; `vpx_table_summary` read one table as format 10.8 with 68 game items, 4 images, 269 sounds and 12 collections. Calls completed without shell/file fallback or persistent client-setting changes. In the VS Code Codex extension, a version-only test returned “vpx_version is unavailable” and produced no VPX tool result. The extension shows an update requiring restart; restart was not triggered. VS Code 1.151.0 and `openai.chatgpt` are installed. |
| Beta REL-08/09; platform setup | Deliver a Windows setup-configuration preview that preserves existing settings; restore Linux/macOS CI and packaged smoke before claiming renewed support. | Read-only Codex/VS Code configuration preview and optional server doctor check are implemented. Linux/macOS release validation remains disabled/deferred. |
| Beta release workflow | Run the hosted validation workflow with publication disabled on the reviewed main revision. | Standard CI and release packaging share the checksummed VPXTool 0.40.6 pin, version probe and explicit smoke executable. Hosted release validation remains separate from PR CI. |
| 0.2; community workflow | Decide and deliver the proposed table repository template (setup/build/validation scripts, CI, CODEOWNERS and contribution forms), or explicitly remove it from release scope. | An in-repository starter now includes a manifest validator, pinned no-clobber build example, CI, CODEOWNERS placeholder and contribution form. It has no table assets and is not a separately published GitHub template repository. |
| 0.3-0.7; remaining capability boundaries | Track unsupported extension work separately; preserve explicit manual-review and no-equivalence limits. | R22–R24 are complete for the supported P1 scope documented above. Remaining items are broader typed/lifecycle coverage, automatic quality judgments or renderer validation, cabinet/VR presets and other future proposal areas. These are not open P1 capabilities; unsupported layouts, dynamic dependencies and runtime/visual guarantees remain outside scope. |
| 0.8; cabinet evidence | Compare a working VPX 10.8 installation with a clean 10.9 installation and a deliberately missing dependency; retain uncertainty for dynamic paths. | Synthetic configured-root candidate tests pass; the specified real-install comparison is outstanding. |

### Earlier implementation validation — PR #10

- [PR #10](https://github.com/ajbergh/vpx-mcp/pull/10) was squash-merged as [363419b](https://github.com/ajbergh/vpx-mcp/commit/363419b489b2bd58be83d51e8259f3359f4e381c). Its [Windows CI run 50507303416](https://github.com/ajbergh/vpx-mcp/actions/runs/50507303416) passed workflow lint, regression harness tests, locked Rust tests, release build, checksummed VPXTool 0.40.6 setup and protocol smoke on the PR head. This is not release-workflow or Linux/macOS validation.
- `cargo test --locked`: 193 passed, 0 failed, 3 ignored. Coverage includes bounded image/audio structural observations, schema-v4 primitive/flasher rendering inventory and grouped unresolved stored image/material links, schema-v3 performance resource profiles, static lighting/physics reports, ranked mesh-preview candidates, field-diff domain summaries, conservative group transformations for shaped playfield lights, supported flashers, canonical invisible polygon triggers and center-only translate/rotate/scale/align operations, trigger center-coupling refusal, and existing preservation/refusal cases.
- `python -m pytest -q`: 12 passed; `python -m py_compile tests\smoke.py`, `cargo fmt --all -- --check` and `git diff --check` pass.
- `cargo build --release --locked` and the VPXTool-backed release MCP smoke pass for 129 tools. The smoke verifies tool inventory, routing, profiles, the schema-v3 performance report and three resource-tradeoff domains, schema-v3 asset audit, schema-v4 lighting analysis including empty missing-reference groups, and preservation on generated fixtures. Focused Rust tests validate domain-specific stored/estimated byte bases, image/PCM structural findings, grouped missing-reference counts, primitive/flasher rendering counts, ranking nonempty mesh candidates and light/flasher/trigger group layouts while leaving source hashes unchanged. Fixture hashes remain unchanged.
- Read-only schema-v3 asset and schema-v4 lighting audits passed on all three supplied VPX 10.9 example tables, with report hashes matching unchanged source hashes. The lighting report counted 4, 0 and 1 unresolved stored image links respectively and no unresolved stored material links. The tables report 269, 280 and 283 supported plain-PCM payloads validated. For PNG/JPEG paths, Basic Example validated 2 payloads with none unvalidated; the two larger examples validated 124/216 and 61/150, while 85 in each were not validated under the bounded 8-bit color policy (the reported decoder detail is “Only decoded 8-bit grayscale/RGB and alpha variants are supported”). This is a decoder-policy limitation, not a corruption or quality verdict. Hash checks confirmed all source tables remained unchanged; no supplied table was launched or modified.
- The generated dependent-replay benchmark passed all three trials with equal logical states; host, toolchain, input/output sizes, timings and sampled working set are recorded in the REL-03 row above. This is a single generated workload, not runtime/gameplay evidence.
- The sanitized schema-v2 read-only regression passed on all three supplied VPX 10.9 example tables. It verified summary/catalog counts, paginated catalogs, object/property readback, collection membership, dependency graph counts, lexical script analyses and structured-audit count consistency; source and temporary-copy hashes remained unchanged.
- The opt-in schema-v2 copy-edit regression passed on the same three examples using only temporary copies. The stored friction edit passed review, approval, MAC and receipt verification, independent property readback, recovery inspection and replay rejection; all original table hashes remained unchanged. These results cover one mutation, not every supported authoring operation.
- VPX 10.8.0.2051.28dd6c3 opened all three supplied example tables in editor mode without entering gameplay; SHA-256 checks before and after each open were identical. This does not establish edit, round-trip or runtime compatibility.
- VPX 10.8.0.2051.28dd6c3 also opened the MCP friction-edited Basic Example temporary copy in editor mode without entering gameplay. Independent MCP readback reported friction 0.25; the copy hash remained `846DE50DDCBF645FF9D3EC97A44CC1C24DB58D327E447493800B4B63B812FC58` after opening, and the original table remained at its baseline hash. This verifies editor-open interoperability for one MCP-edited copy, not VPX-native save/round-trip or gameplay behavior.
- The Windows archive was locally assembled, extracted, version-checked and checksum-checked; it includes the 127-tool reference, setup preview and table starter. This packaging-mechanics check used temporary placeholder notices, so release compliance still requires the workflow-generated third-party license report and audit.
- Template manifest validation and no-clobber regression pass. `cargo fmt --check` and `git diff --check` pass; no supplied VPX tables were changed.

### 1.0 release decision checklist

| Gate from Table Engineering | Status |
| --- | --- |
| Results for at least 25 authorized representative tables, with exclusions and supported layouts documented | Open |
| Preservation for every supported mutation and recovery demonstrated after injected failures | Generated tests plus three real-table temporary-copy friction edits pass with recovery/replay checks; coverage of all mutations and injected failures remains open |
| Extraction/assembly validated per supported layout; versioned change sets reproducible and conflicts explicit | Three supplied tables and supported change-set tests provide partial evidence; full layout matrix open |
| Client/platform compatibility matrix backed by actual Codex CLI, VS Code and selected additional-client results | Partial — Codex CLI discovery, version query, table enumeration and one summary metadata read pass; the VS Code extension returned no VPX tool result, and additional clients remain untested. |
| API stability, schema migration, setup, contributor workflow, limitations and troubleshooting documented | Feature documentation exists; release-level review and sign-off open |
| Versioned packages and checksums verified; runtime support remains optional and isolated | Local Windows archive extraction/version/checksum mechanics verified with placeholder notices; release-grade compliance report/audit remains open. Runtime controller deferred under R26. |

## Current baseline

VPX MCP is an independent, general-purpose Rust MCP server for Visual Pinball inspection and authoring. It is not tied to a particular table generator or asset-extraction workflow.

PR #14 was squash-merged into main at [efe2bc8](https://github.com/ajbergh/vpx-mcp/commit/efe2bc8aad3adeeaf83faeb6c1aa73f200f3fd69) after its Windows PR-head workflow passed. The [post-merge Windows workflow](https://github.com/ajbergh/vpx-mcp/actions/runs/50532652545) also passed. The earlier PR #5 cross-platform baseline is recorded in [history/ROADMAP-PR1-5.md](history/ROADMAP-PR1-5.md).

| Milestone | Delivered baseline |
| --- | --- |
| PR #1 | 47 read-only tools, native inspection, local reviewed copy editing |
| PR #2 | Asset/global editing and initial batches |
| PR #3 | 74 tools, opt-in source writes, recovery, object/media/material creation |
| PR #4 | 89 tools, typed fields, geometry/topology, collections, modern materials, conservative removals, initial single-copy batches, version-matched 1072/1080 |
| PR #5 | 96 tools, dependency-aware sequences, optimized independent append batches, shaped-light/flasher editing, 169 object fields, static OBJ import/replacement and native mesh inspection/export |

The [capability matrix](../docs/CAPABILITIES.md) is the current feature reference. The full earlier chronological implementation log is retained in [history/ROADMAP-PR1-5.md](history/ROADMAP-PR1-5.md); historical pending statuses there are not active blockers.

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
