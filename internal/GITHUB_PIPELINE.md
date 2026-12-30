# GitHub table development pipeline

Decision record and delivery plan • 19 December 2026 • [Engineering roadmap](ROADMAP.md) • [Table engineering design](TABLE_ENGINEERING.md)

## Objective

Three contributors start from one revision, change physics, GI lighting and DOF scripting independently, and open pull requests. A maintainer can identify unintended edits, rebuild each candidate, resolve conflicts, obtain cabinet and desktop feedback, and release one reproducible, authorized table. A contributor using VPX Editor should not need to edit JSON by hand.

Use the next cycle to connect existing capabilities. Defer broad new analysis features until the reference workflow works. Preserve R10/R11 evidence requirements, the stable release checklist and the R26 isolation decision. A table build never launches VPX or runs table scripts.

## Ownership

| Repository | Owns | Local plan |
| --- | --- | --- |
| [vpx-mcp](https://github.com/ajbergh/vpx-mcp) | Typed operations, project lifecycle, preservation, comparison, merge safety, report contracts and headless automation | This document and R09–R26 |
| [vpx-table-template](https://github.com/ajbergh/vpx-table-template) | Starter structure, local scripts, GitHub workflows, contributor guidance, packaging | [Adoption backlog](https://github.com/ajbergh/vpx-table-template/blob/main/ROADMAP.md) |
| [vpx-example-table](https://github.com/ajbergh/vpx-example-table) | Generated fixture, positive and negative integration tests, sample contributions and release rehearsal | [Acceptance scenarios](https://github.com/ajbergh/vpx-example-table/blob/main/ROADMAP.md) |

Use one repository per community table. Keep a minimal contract fixture in MCP and maintain the standalone scaffold as the community entry point. Keep VPXTool, Git hosting, spike2-vpx and author-specific generators independent. Coordinate by GT identifier and link exact tested revisions in PRs. Port changes from the template to the example in a separate review and test both. Do not automatically mirror source, assets or licenses.

## Baseline and evidence

[PR #10](https://github.com/ajbergh/vpx-mcp/pull/10) merged as 363419b. The review at cabc6e9 found 129 tools in the local release binary. PR evidence reported 193 Rust passes and three ignored. The review independently ran 12 Python tests. The installed 103-tool beta and the 129-tool local build both advertised 0.1.0-beta.1. Record revision, digest and inventory alongside the version. Hosted checks and gameplay were outside that review.

| Observation | Consequence and required regression |
| --- | --- |
| The embedded starter tracks src/table/.gitkeep. Extraction refuses an existing directory while its validator expects one. | Allow an initialized project with absent source. Extract once and reject any existing destination. Never remove user files to initialize. |
| With a verified candidate present, invalid gamedata.json still yielded a passing project check. Assembly failed. | Inventory stability cannot establish source-to-build identity. Bind the output to its inputs and require a fresh build. |
| Generated 1072 table gained an eight-byte /GameStg/CustomInfoTags stream. Three reported real tables had 2, 207 and 179 unclassified changes. | Keep unknown differences visible. Prove narrow normalization rules per layout and tool version. Never ignore an entire stream category. |
| The embedded template workflow checked metadata only. MCP CI selected test_regression.py explicitly. | Exercise all Python suites and require source builds in populated table repositories. Keep empty starter validation distinct. |
| Editor review classifies changes without importing them. Change sets are capped at 64 KiB. Merge coverage is conservative for scalar and script operations. | Provide selective import and honest manual conflicts. No arbitrary binary merge claims. |

The standalone scaffold and generated example have local Python receipts. The MCP workflow has its own native receipt and validates the same manifest layout. The baseline observations above describe the pre-milestone implementation.

### Project integrity and deployment

GT-01–03 add manifest initialization, a first-extraction baseline, and source-bound build receipts. CI-01–04 identify the exact top-level script selected by a pinned player policy and produce a separate deployment record. The release-binary smoke exercises initialized, extracted, modified and validated projects with generated files, including a stale build and a deployment-only change. GT-05–06 gain generated regressions and full Python test discovery. Hosted runs and clean cross-repository release rehearsals remain distinct evidence.

The core Windows workflow tests a clean initialized starter and the generated 1072 example. It runs their Python pipelines, then independently assembles the same source with MCP into an empty build directory. The pinned repositories contain fixture source only. [Template bf646a0](https://github.com/ajbergh/vpx-table-template/tree/bf646a045bde545161563a32981365df4e122e52) · [Example 37b20ec](https://github.com/ajbergh/vpx-example-table/tree/37b20ecf81736ba455fe67ad38b0dfea15c7707c)

The canonical schema-v2 MCP build receipt lives at `<build.directory>/provenance.json` and identifies its `vpx-mcp` producer. It records project name/version and target, Git HEAD where available, exact manifest SHA-256, source inventory, embedded script SHA-256, output path and fingerprint, VPXTool and MCP version/executable fingerprints, and structural verification. Its evidence digest covers those fields; the record is content evidence, not a signature. The receipt binds VPXTool's verification digest to the exact published binary and records runtime testing as false. The `vpx_project_check` response rechecks source, manifest, target, revision, tool, output and embedded-script identities separately, then performs native parse, MAC, static reference and script checks. A change in observed Git HEAD, including a transition between available and unavailable, makes the build stale. An absent Git identity on both sides provides no revision assurance. Git identity reads only in-tree metadata.

Extraction, assembly and project checks require a regular `script.vbs` matching the embedded CODE payload byte for byte, including encoding and line endings. Empty scripts are valid. Unsupported framing or exceeding the 8 MiB script or 32 MiB GameData limit prevents confirmation. Keep expanded index filenames lowercase. Project paths cannot include `.git` components or literal backslashes in Unix filenames. Only `status=passed` satisfies the static build gate. Lifecycle state is derived from artifacts and evidence. Release status requires the future packaging and approval workflow.

Source inventory uses UTF-8 relative paths with forward slashes, exact case and bytewise sort order. Each directory or regular file contributes path bytes, a NUL delimiter, one byte for the directory flag, an unsigned 64-bit little-endian size and the ASCII SHA-256 hex of file contents. A directory contributes zero size and an empty digest. The root is omitted. Empty directories, empty files and all file byte changes therefore have distinct effects. The manifest digest is over raw TOML. The receipt's evidence hash is over compact UTF-8 JSON in schema field order. Deployment links the exact receipt-file bytes, the output hash, player profile, search policy, candidate inventory, and embedded and selected fingerprints. External sidecars belong outside the extracted source tree.

The template and example `scripts/pipeline.py` still use a flat Python schema-v1 receipt and a file-only JSON inventory hash. The older MCP schema-v1 nested receipt is another distinct producer contract. The canonical reader identifies and rejects both legacy formats, ambiguous records, and altered records; do not silently reinterpret either one. Use the Python producer's checker for Python artifacts. Rebuild reviewed source with MCP into a fresh destination when canonical provenance or deployment evidence is required. Keep both repositories' existing checks active.

Assembly builds from a private snapshot and compares it against the source again before committing evidence. A change to source files, the manifest, the tools or the current Git revision during assembly aborts publication. A crash between receipt and candidate publication leaves incomplete evidence that the checker rejects. Archive interrupted or stale artifacts before retrying. Repeated VPX assemblies can have different binary hashes. A receipt labels one build, so byte equality across runs requires separate evidence. [Reviewed writes and recovery](../docs/WRITES_AND_RECOVERY.md#project-output-publication)

### Round-trip preservation

`vpx_project_roundtrip` takes an exact VPX base and builds a private project source snapshot. The report compares fresh base extraction, project source and candidate re-extraction as separate pairs. This distinguishes edits already present in the project from missing entries after assembly. Each candidate is verified against its own output fingerprint. Set `repeat_assembly=true` to compare two verified candidates built from the same source snapshot. With that option, overall `exact_match` also requires identical repeated candidates and re-extracted trees. The `exact_table_file_match` field still describes only the base and first candidate.

| Classification | Evidence |
| --- | --- |
| Exact | Matching whole-file fingerprints or matching complete tree inventories for the specific comparison. |
| Verified normalization | VPXTool 0.40.6 on native format 1072 can add the previously absent `/GameStg/CustomInfoTags` stream. The rule matches only the exact eight bytes `04 00 00 00 45 4e 44 42`, an empty BIFF list. A nonempty list, a changed existing stream, a removed stream or a different native format receives no such exemption. |
| Metadata | A recognized UTF-16 table information stream or a changed stored timestamp on a corresponding compound-file storage. |
| Semantic | A decoded embedded script or allowlisted global numeric setting changed and the corresponding unique raw GameData record changed. The remaining records and their order are checked independently. |
| Asset | An added or changed stored image or sound stream ties to a unique parsed asset identity and an exact native slot fingerprint. |
| Loss | A stream or storage disappeared, the count of a framed GameData tag decreased, or a project entry was absent from the re-extracted source tree. The evidence identifies stored loss and its scope. |
| Unknown | Unexplained record or stream changes, unassessed pages, ambiguous assets, aliased compound-file paths, or raw container encoding beyond the logical comparison. |

In a Windows fixture rehearsal, VPXTool 0.40.6 added the empty tag list to a generated 1072 base. Repeated builds had equal non-integrity stream hashes and extracted trees, with different whole-file hashes and observed storage timestamp changes. A generated 1080 layout also showed timestamp differences in repeat builds with equal extracted trees and logical stream bytes. The tool reports observed storage metadata and leaves the physical container encoding unassessed when file hashes differ. No VPX player was launched during this rehearsal. Representative table layouts and gameplay remain separate validation work.

## Compatibility integration

The [VPXCompat refactor tracker](VPXCOMPAT_REFACTOR.md) breaks GT-15–19 into [proposed pull requests](VPXCOMPAT_REFACTOR.md#pull-request-sequence) and lists the fixture evidence for each detector.

The [compatibility plan](../docs/COMPATIBILITY.md) defines CI-01–24. Keep the [tested matrix](../docs/COMPATIBILITY_MATRIX.md) separate from static findings. The supplied-snapshot comparator accepts unverified inputs. The Windows rehearsal now generates its own inputs from two checked builds before comparing them.

[Run the rehearsal locally](DEVELOPMENT.md#native-compatibility-rehearsal). The [harness](../tests/compatibility_pipeline.py) clones the generated example twice into disposable directories and checks out [06347b7](https://github.com/ajbergh/vpx-example-table/tree/06347b7324430bd9b81e288359d40afb76abcb0f) and [37b20ec](https://github.com/ajbergh/vpx-example-table/tree/37b20ecf81736ba455fe67ad38b0dfea15c7707c) by full commit ID. Their extracted table inputs are identical. The comparison has three distinct scenarios.

| Scenario | Expected evidence |
| --- | --- |
| Clean | Both revisions pass assembly, receipt and structural checks. No finding is introduced or resolved. Physical VPX bytes may differ. |
| Overlay | Synthetic same-name sidecars introduce a camera setting, retain a saved-value call on a different line and remove a literal COM reference. |
| Dynamic | A computed COM class makes the earlier literal reference unassessed. |

The CI job checks the VPXTool archive and executable, captures the locked engine build digest before smoke tests, compares it against both receipts and scan contexts, and checks the embedded catalog digest against the repository data. It records the checked-out engine revision, which can be a synthetic merge commit on pull requests. The engine under test is built in the same job. Its digest detects drift within the job. A production table repository still needs an independently trusted engine release and protected rule pins.

Structural checks, receipt drift, incorrect classifications and missing mandatory coverage fail the rehearsal. The mandatory static fixture checks are `camera`, `saved-values` and `windows-com`. The dynamic case explicitly requires incomplete COM coverage. Other coverage gaps remain visible in the job summary and `compatibility-evidence` JSON artifact. The artifact includes sanitized snapshot comparisons, build and deployment digests, semantic coverage and separate generated 1080 evidence. It excludes raw script text, project paths and binaries. No table script or candidate generator runs. The separate starter smoke runs only reviewed, pinned companion pipelines.

This validates generated inputs under one Windows player profile. Adopting this in the starter and example requires selecting actual table PR revisions under trusted workflow control, using reviewed engine and rule releases, defining mandatory coverage and reviewing publication rights. Keep the existing independent project validation gates.

| Pipeline step | Inputs | Evidence |
| --- | --- | --- |
| GT-01–07 | Controlled source, external VBS candidates, player search profile and layout | CI-01–08 build/deployment records, source-reviewed profile outcomes and explicit unknowns. Never assume the runner models a cabinet. |
| GT-10, GT-14–19 | Pinned engine, rules and target snapshots, exact base and candidate revisions | CI-07–08 and CI-14 signed-off fixtures, coverage counts, regression summary and JSON evidence. |
| GT-20–27 | Reviewed package inventory, separate editor save and intended scope | CI-09–13 and CI-24 warn about shadowed edits, propose manual checks and require typed approval before remediation. |
| GT-28–34 | Common base, authorized external dependencies and final merged candidate | CI-22–23 run cross-repository regressions. Re-evaluate script selection after renames and packaging. |

CI-15–21 remain optional. No public runner needs a personal index, network catalog lookup or a cabinet installation. Compare freshly computed evidence under identical rules. Keep required checks separate from advisory reports until regression fixtures verify their policy.

## Delivery backlog

P0 items establish the core workflow. P1 items broaden contribution or distribution. IDs are stable across repositories and do not reserve GitHub PR numbers.

### Phase 1 — Integrity

| ID | Priority | Acceptance |
| --- | --- | --- |
| GT-01 | P0 | Initialize without source, extract once, refuse collisions and preserve existing files. |
| GT-02 | P0 | Implemented locally — canonical schema-v2 receipts bind source tree, manifest, candidate, available revision, target, toolchain and embedded script identities. Link deployment evidence separately (CI-04). |
| GT-03 | P0 | Implemented locally — checks distinguish missing, stale, invalid and incomplete provenance; reject altered or ambiguous records and the distinct legacy Python/MCP v1 producers. Sidecar-only drift invalidates effective-script/deployment evidence independently. |
| GT-04 | P0 | Classify exact, verified normalization, metadata, semantic, asset, loss and unknown differences. Cover repeated assembly and unknown records. |
| GT-05 | P0 | Generate clean build fixtures, repeat from a fresh checkout, test cancellation, drift and failure cleanup. |
| GT-06 | P0 | Discover all applicable Python suites, run locked Rust tests, release protocol smoke and scaffold integration checks. |
| GT-07 | P0 | Implemented — publish tested MCP revision and executable digest, actual tool inventory, VPXTool version/digest, Windows platform and generated-layout results. Player execution remains unclaimed. |

Exit when broken source and stale candidates cannot satisfy required checks.

### Phase 2 — Repository foundation

| ID | Priority | Acceptance |
| --- | --- | --- |
| GT-08 | P0 | Standalone starter copies into a clean project with documented defaults. Test actual template creation separately. |
| GT-09 | P0 | One setup command checks prerequisites and explains version mismatches without changing global settings. |
| GT-10 | P0 | Local build and validation use the same manifest and verification policy as CI. |
| GT-11 | P1 | Document LFS, locks, ignores, media rights and exclusion of personal data. Detect missing LFS payloads. |
| GT-12 | P1 | Test clone, branch, edit and PR instructions with GitHub Desktop and conventional Git. |
| GT-13 | P1 | Provide agent guidance for allowed paths, reviewed changes, testing and publication. |
| GT-14 | P0 | Build the generated reference project without a private table, external ROM or personal configuration. |

Exit when a new contributor can clone and assemble the reference project without editing its internal structure.

### Phase 3 — GitHub automation

| ID | Priority | Acceptance |
| --- | --- | --- |
| GT-15 | P0 | Implemented locally — MCP project assembly/check and the `--table-review build`, `check`, and two-root `compare` command share Rust orchestration. The generated CLI smoke is in Windows CI; the pinned regression rehearsal remains separate. |
| GT-16 | P0 | P2 branch implementation pins the trusted P1 source revision, Cargo.lock, Rust/Cargo toolchain, compatibility catalog, VPXTool archive and executable. It builds one P1 binary and verifies its runtime digest and embedded catalog; the digest is per-run evidence, not a reproducible-release-binary claim. |
| GT-17 | P0 | P2 branch implementation checks out exact event base/head revisions (including forks), records the merge-ref separately, verifies clean project roots, and rebuilds both with the same pinned P1 binary and VPXTool. Push and dispatch have explicit revision rules. |
| GT-18 | P0 | Implemented locally for modeled evidence — reports `vpx_compare_native` settings and stream coverage, paginated named objects/assets, selected fields for matched objects, static dependency changes, effective/embedded script identities, scope drift, unknowns, and incomplete/truncated evidence. Dynamic script behavior, unsupported native semantics, and gameplay remain unknown. |
| GT-19 | P0 | P2 branch implementation emits sanitized JSON/Markdown and a GitHub job summary, with source/manifest/revision/tool/output/script identities, compatibility outcomes and stable policy exit codes. Full-SHA actions, contents-read permission, no persisted credentials and immutable workflow-source verification are configured. |
| GT-20 | P0 | P2 branch implementation defaults candidate upload to deny; an external repository variable can permit a three-day checksum-bound package only for non-fork `review_ready` results. Reports alone are retained for seven days. Authorization remains a maintainer/repository-protection responsibility. |
| GT-21 | P1 | On approved tags rebuild the merged revision, verify checksums and package notes, credits, dependencies, known issues and rollback instructions. |

Exit when a PR produces an independently built, reviewable candidate for an authorized project. Keep validation read-only on ephemeral runners, without secrets or privileged PR execution. Use trusted tooling for required checks and protect workflow changes. Separate artifact approval from compilation.

### Phase 4 — VPX Editor contributions

| ID | Priority | Acceptance |
| --- | --- | --- |
| GT-22 | P0 | Generate disposable editor copies tied to a baseline revision and table hash. |
| GT-23 | P0 | Import a separate editor save into staging and compare against that precise base. |
| GT-24 | P0 | Select intended edits by object, field and subsystem. Reject unsupported selections explicitly. |
| GT-25 | P0 | Distinguish proven incidental changes from unresolved native differences and block silent exclusion. |
| GT-26 | P0 | Export a bounded portable change set with preconditions, target identities and dependency evidence. |
| GT-27 | P0 | Rebuild independently, compare with approved intent and reject any additional semantic edits. |

Acceptance example: a lighting-only save changes 24 GI intensities, eight flasher settings and two unintended physics fields. Select lighting, exclude physics, examine unknown records and prove the final candidate leaves physics unchanged.

### Phase 5 — Collaboration

| ID | Priority | Acceptance |
| --- | --- | --- |
| GT-28 | P1 | Specify extracted-source and external-base change-set modes with migration and policy tests. |
| GT-29 | P1 | Combine three independently reviewed contributions while preserving common-base provenance. |
| GT-30 | P1 | Report geometry, binary asset, rename and delete-versus-edit conflicts for manual resolution. |
| GT-31 | P1 | Order dependent change sets deterministically. Reject cycles and missing prerequisites. |
| GT-32 | P1 | Preview migration to a different base and require new approval for changed preconditions. |
| GT-33 | P1 | Record desktop, cabinet, DOF and VR results where relevant against the exact candidate digest, deployment identity and target build. |
| GT-34 | P1 | Package permitted changes against a separately obtained original. Test rejection of the wrong base. |

Exit when physics, lighting and script contributions produce one tested release with no silent conflicts.

## Contracts and decisions

- **Lifecycle:** initialized → extracted → modified → built → validated → released. Edits invalidate downstream evidence. Preserve previous builds and never overwrite source automatically.
- **Receipt:** schema-v2 `build-receipt-v2.schema.json` identifies the `vpx-mcp` producer and separately binds target, exact revision when available, source tree SHA-256, manifest SHA-256, embedded script SHA-256, output SHA-256, VPXTool and MCP identities, verification status and explicit runtime status. The checker rejects altered, ambiguous, stale and distinct legacy Python/MCP v1 inputs. A local receipt detects drift; trusted CI must recompute it from the reviewed commit.
- **Results:** passed, failed, stale_build, missing_build, invalid_source, unknown_provenance and incomplete are proposed project states. Only fresh verified candidates qualify for required build checks. Show runtime as pending unless independently recorded.
- **Project modes:** use schema-v1 extracted source for approved layouts today. A future schema may add mode = extracted-source or changeset with base filename, expected SHA-256 and external distribution policy. Do not add unsupported fields to v1. Public checks may validate permitted change-set metadata without private inputs. Reserve full application for trusted, authorized environments.
- **Proposed operations:** vpx_project_init, vpx_project_status, vpx_project_create_working_copy, vpx_project_plan_import, vpx_project_select_changes, vpx_project_apply_import, vpx_project_verify_import and vpx_project_export_changeset. Reuse existing project, comparison, batch and merge services. Names are provisional.
- **Review policy:** short-lived branches, protected main, specialist approval for affected domains, scoped PRs and squash merges. Rebuild the integrated revision. Keep local settings, ROMs, restricted assets and secrets outside version control. Do not run unknown table scripts in CI.

## Community preview execution order

Use the [post-PR 18 gap assessment and PR paths](COMMUNITY_PIPELINE.md) and [individual Codex prompts](COMMUNITY_PIPELINE_PROMPTS.md) for the next implementation cycle. Start with the P1 headless service, then P2 reusable workflow, P3 template adoption and P4/P4a live example comparison. P5/P5a deliver editor import. P6/P6a separate release preparation from approval. P7 extends the fixture and rehearses collaboration. Keep GT IDs as the acceptance contract across all three repositories.

## Suggested MCP increments

1. Initialization, build provenance, stale detection and deployment evidence exist in MCP (GT-01–03, CI-01–04). Generated negative fixtures and broad test discovery cover the local GT-05–06 increment.
2. Preservation classification and compatibility evidence (GT-04, GT-07 and CI-05–08). Keep player evidence separate from detector coverage.
3. Extend the generated headless comparison rehearsal (GT-15–19) to reviewed table pull requests with independent engine trust.
4. Fingerprinted editor copies, selective import and portable export (GT-22–27).
5. End-to-end collaboration tests against pinned template and example revisions (GT-28–34).

Work on the starter and reference repositories can proceed alongside these increments. Keep release gates independent of the number of tools or completed work packages.

## Initial implementation evidence — 19 December 2026

| Revision | Verified locally with VPXTool 0.40.6 on Windows |
| --- | --- |
| [Template 0fae259](https://github.com/ajbergh/vpx-table-template/commit/0fae259094aef76eaf074eb22169ee1cd079695b) | Absent-source validation, first extraction of a generated table, clean assembly, VPX verification and matching receipt. |
| [Example 06347b7](https://github.com/ajbergh/vpx-example-table/commit/06347b7324430bd9b81e288359d40afb76abcb0f) | Generated 1072 source, inventory, assembly, VPX verification and matching receipt. No third-party game content. |

Both committed workflows passed local actionlint. Separate negative tests with the same pipeline script rejected missing source during build, an existing extraction directory, an existing build, valid JSON with changed bytes and invalid game data. Repeated local assemblies yielded different output hashes. Investigate serialization variability under GT-04 before claiming byte reproducibility. A receipt identifies an individual build only.

The standalone scripts assume fixed source/build paths, a hard-link capable filesystem and the pinned tool. The MCP Windows job rehearses both pinned companion revisions. Companion release-archive verification and branch policy still need separate evidence. GT-07 evidence is tied to the exact tested source revision and release executable digest; CI-06 does not infer a player's compatibility from saved file layout.
