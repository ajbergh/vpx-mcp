# Community Pipeline Release Candidate

**20 December 2026 · Post-PR #23 assessment**  
[Codex prompts by phase](ROADMAP_PROMPTS.md) · [Previous roadmap through PR #23](ROADMAP-PR1-23.md) · [GT requirements](GITHUB_PIPELINE.md) · [Compatibility requirements](COMPATIBILITY.md)

**Start with [Phase 1](ROADMAP_PROMPTS.md#phase-1).** A change confined to `fixtures/engineering-lab` must produce a review of that exact project at both Git revisions. Today the reusable PR review targets the root table while release packaging targets the nested Lab. Fix that mismatch before treating the workflow as a release gate.

The goal is for three contributors to change physics, lighting and scoring independently, see what changed in GitHub, test an authorized candidate and combine their work into one reviewed release. Success requires a tester to obtain and verify the actual package.

## Self-contained VPXTool integration

- [x] **Embedded VPXTool 0.40.6:** vendored the upstream VPXTool source into `vpx-mcp`, exposed its CLI modes from the single binary, and replaced the separate `VPXTOOL_PATH` process boundary with an embedded self-dispatch backend.
- [x] **Removed external installer/runtime requirement:** client examples, setup diagnostics, project/release workflows and local smoke defaults now use the built `vpx-mcp` executable only. Provenance records bind embedded VPXTool work to the engine binary digest.

**Implementation evidence (local, hosted promotion pending):** the merged binary reports `vpxtool git:v0.40.6`; the Rust unit and integration suites pass; Python policy tests pass; the full MCP smoke suite, reviewed editor import, table review and dry-run release rehearsals pass without an external VPXTool. Main-branch CI and release packaging are self-contained. Reusable workflows temporarily retain the verified standalone installer only while their immutable pre-embedding engine pin remains in force; provenance records the actual standalone or embedded VPXTool digest. A hosted run and promoted downstream engine pins remain pending.

## Assessment

| Repository at review | Verified baseline | Remaining gap |
| --- | --- | --- |
| [vpx-mcp 46f58f8](https://github.com/ajbergh/vpx-mcp/tree/46f58f8008ff0e11357298bd49fc5c140fe26cfe) · [CI passed](https://github.com/ajbergh/vpx-mcp/actions/runs/50702837482) | P1 headless review, P2 reusable CI, P5 reviewed editor import and P6 release automation landed. | Nested revision evidence, explicit review contexts and promotion of tested tool combinations. |
| [vpx-table-template 2ef5931](https://github.com/ajbergh/vpx-table-template/tree/2ef5931ff8076ca0c6f5f2e7480d827a0668fbae) · [CI passed](https://github.com/ajbergh/vpx-table-template/actions/runs/50705513284) | P3 starter and P6a opt-in release policy landed. | P5a editor wrappers and fresh contributor walkthrough. |
| [vpx-example-table 7345945](https://github.com/ajbergh/vpx-example-table/tree/7345945080385fdd058bc2daeb22a10d0b840f70) · [CI passed](https://github.com/ajbergh/vpx-example-table/actions/runs/50711540235) | P4 reference pipeline, P4a friction PR and P7 original Engineering Lab structure, scoring and generated media landed. | Lab-specific PR evidence, downloadable candidate, gameplay sign-off and hosted dry run. |

The assessment recorded 46 local Python passes (31 MCP, 7 template, 8 example), generated 1072 and 1080 rehearsals, sidecar drift and all four compatibility outcomes. The local example checkout was the P7 feature head. Hosted main checks above are separate evidence. The review used existing binaries and did not run a new full Rust build or launch a player.

- **The comparison works.** [Example PR #2](https://github.com/ajbergh/vpx-example-table/pull/2) demonstrated friction 0.075 → 0.120 (+60%). Keep this as a regression control. The [hosted job](https://github.com/ajbergh/vpx-example-table/actions/runs/50688036301) passed under advisory policy. The recorded review outcome was `incomplete_evidence`.
- **A green job can still be ineligible for distribution.** The pinned reviewer lacks application and preferences roots for full script search. The generated rehearsals report incomplete evidence. The reviewed runs produced review artifacts and skipped candidate upload. Keep integrity failures blocking and missing deployment evidence visible.
- **The Lab has a coverage gap.** Its [dedicated tests](https://github.com/ajbergh/vpx-example-table/blob/7345945080385fdd058bc2daeb22a10d0b840f70/tests/test_engineering_lab.py#L302) acknowledge a null revision for a nested project. Compare [validation](https://github.com/ajbergh/vpx-example-table/blob/7345945080385fdd058bc2daeb22a10d0b840f70/.github/workflows/validate.yml) with [release selection](https://github.com/ajbergh/vpx-example-table/blob/7345945080385fdd058bc2daeb22a10d0b840f70/.github/workflows/release.yml). Dedicated structural tests cannot substitute for the Lab base/head diff.
- **Tool promotion is outstanding.** Validation pins workflow 0a12ab0 and engine e0ff076. The release workflow at 46f58f8 also uses the P1 engine. An updated server on main does not automatically update these consumers.
- **Release evidence is partial.** The [P7 tests](https://github.com/ajbergh/vpx-example-table/actions/runs/50710470014) exercised packaging and denial checks. A complete hosted dispatch, independent download, manual gameplay and public release remain unverified.

## Delivery sequence

RC IDs are stable. GitHub assigns PR numbers. Each phase links to executable prompts with suggested branches, dependencies and negative tests. Work in separate PRs for each repository. All RC items start open. Check them only with a merged revision and relevant test evidence.

### Phase 1

**Review the right project** · [Codex handoff](ROADMAP_PROMPTS.md#phase-1) · MCP first

- [ ] **RC-01 P0** Bind the verified repository commit, normalized project path and project inputs to each receipt. Support root and nested layouts. Reject mismatched revisions, traversal, link escapes and ambiguous ancestry.
- [ ] **RC-02 P0** Discover the root 1072, isolated 1080 and Engineering Lab projects through a bounded, versioned workspace contract. Preserve single-project behavior.
- [ ] **RC-03 P0** Select affected projects using both revisions. Handle shared files, additions, deletions, moves and ambiguous mappings. Verify all affected projects independently and consolidate the results.

**Phase 1 implementation evidence (pending merge):** PR [#25](https://github.com/ajbergh/vpx-mcp/pull/25) adds exact checkout-bound project identity, normalized project paths, nested and linked metadata rejection, bounded base/head workspace project selection, and independent multi-project review aggregation. Synthetic fixtures cover Lab-only and shared changes, missing projects, nested metadata, traversal/link rejection, and bounded discovery. Observed locally: 32 MCP Python tests passed, 248 Rust tests passed with 6 ignored, the release build passed, and the 3 Engineering Lab tests passed. Hosted workflow [50726962273](https://github.com/ajbergh/vpx-mcp/actions/runs/50726962273) passed Python, formatting, locked Rust tests/check/build, pinned VPXTool protocol smoke, companion rehearsals, headless review, editor import, dry-run release, and revision comparison. The merged RC status remains pending.

Exit when a Lab-only change reports the exact base and head, the root control remains unchanged, and a shared change exercises every affected project. Prove locally now and confirm hosted adoption in Phase 3.

### Phase 2

**Define review and candidate eligibility** · [Codex handoff](ROADMAP_PROMPTS.md#phase-2) · MCP after Phase 1

- [ ] **RC-04 P0** Separate source, clean build, deployment and release evidence. Model a bounded self-contained package. Mark unobserved cabinet inputs explicitly. Never treat missing mandatory roots as verified.
- [ ] **RC-05 P0** Demonstrate a legitimate `review_ready` result for a complete generated package in its declared context. Report what that result permits. A source-only pass cannot authorize distribution.
- [ ] **RC-06 P0** Enforce integrity and required coverage separately from advisory heuristics. Test stale data, incomplete search, scope drift, uncovered changes and disabled detectors. Preserve all existing denials.

**Phase 2 implementation evidence (pending merge):** PR [#26](https://github.com/ajbergh/vpx-mcp/pull/26) separates source, build, deployment and release contexts in the Rust CLI/report and reusable CI workflow. It binds actual application/preferences root aliases into compatibility analysis and preserves mandatory evidence/external inputs in sanitized reports. Source-only and incomplete deployment profiles cannot authorize candidate upload. Synthetic policy tests preserve fork and advisory denials. Local validation: 248 Rust tests passed with 6 ignored, 33 MCP Python tests passed, 3 Engineering Lab tests passed, and the release build passed. Hosted run [50738305516](https://github.com/ajbergh/vpx-mcp/actions/runs/50738305516) passed.

Exit when the same build can pass its source check and fail an incomplete deployment check, and only the fully eligible package can advance to candidate authorization.

### Phase 3

**Promote one tested toolchain and deliver a candidate** · [Codex handoff](ROADMAP_PROMPTS.md#phase-3) · MCP → template → example

 Version an immutable bundle of engine, validation and release workflow revisions, tool digests, catalog and supported receipt schemas. Verify the combination before promotion.
- [ ] **RC-08 P1** Automate reviewed downstream pin-update PRs with regression evidence, no self-approval and a documented rollback to the previous bundle.
- [ ] **RC-09 P0** Route Lab validation and release to the same project. Demonstrate authorized short-lived candidate packaging. Reject forks, absent permission, private content, incomplete reviews and digest mismatches.
- [ ] **RC-10 P0** Have an independent tester download, extract and verify the permitted candidate and evidence. Record run, project, revision, digest and tester result.

**Phase 3 MCP implementation evidence (merged bundle and follow-up):** PR [#27](https://github.com/ajbergh/vpx-mcp/pull/27) merged bundle commit `6927183`; PR [#28](https://github.com/ajbergh/vpx-mcp/pull/28) merged follow-up `8113841`, with engine source `a1e36d9`. PR [#29](https://github.com/ajbergh/vpx-mcp/pull/29) merged at `82fdb42` and advanced the bundle/workflow reference to `8113841`. PR [#30](https://github.com/ajbergh/vpx-mcp/pull/30) is merged at `d964c7e`; its hosted run [50963904825](https://github.com/ajbergh/vpx-mcp/actions/runs/50963904825) passed. The promotion verifier accepted a version-2 candidate using `d964c7e` for both workflows, preserving engine `a1e36d9`, tool/catalog/schema digests and rollback to bundle version 1 at `8113841`; automatic approval and publication remain disabled. The bundle update and rollback-version validation are in this review branch; the promotion PR must merge before template and example pins move. Template PR [#3](https://github.com/ajbergh/vpx-table-template/pull/3) and example PR [#4](https://github.com/ajbergh/vpx-example-table/pull/4) remain open and pinned to `8113841`. Example hosted runs [50967141714](https://github.com/ajbergh/vpx-example-table/actions/runs/50967141714) and [50967148105](https://github.com/ajbergh/vpx-example-table/actions/runs/50967148105) passed all jobs, but its inspected report [50965774341](https://github.com/ajbergh/vpx-example-table/actions/runs/50965774341) remained `incomplete_evidence` with three unknowns; candidate upload was skipped. RC-09 therefore remains incomplete, and RC-10 remains open for independent tester evidence.

**Bundle v2 promotion review:** MCP PR [#31](https://github.com/ajbergh/vpx-mcp/pull/31) pins both workflow references to merged commit `d964c7e`, increments the bundle to version 2 and records version 1 at `8113841` as the rollback identity. Hosted run [50972413126](https://github.com/ajbergh/vpx-mcp/actions/runs/50972413126) passed all workflow stages; 37 local Python tests and the clean-checkout promotion verification also passed. The PR remains open, so the template and example continue to use the approved version-1 pin.

The package includes the VPX, permitted companions, Markdown and JSON reviews, compatibility, provenance and deployment records, PLAYTEST.md and SHA256SUMS.txt. Keep integrity, permission to distribute and gameplay sign-off separate.

### Phase 4

**Complete the contributor workflow** · [Codex handoff](ROADMAP_PROMPTS.md#phase-4) · template and example after RC-07

- [ ] **RC-13 P0** Complete P5a with thin wrappers for setup, build, edit preparation, reviewed import and validation. Reuse native services and preserve existing inputs.
- [ ] **RC-14 P1** Produce the same local review as CI from one command, with comparable scope and target settings.
- [ ] **RC-15 P1** Walk through a fresh clone, branch, editor save, selective import and PR using GitHub Desktop.
- [ ] **RC-16 P1** Consolidate multi-project PR summaries. Show before/after values, scope, new/existing/resolved/unassessed findings, coverage gaps and artifact eligibility.
- [ ] **RC-17 P1** Provide tester instructions for digest checks, isolated setup, manual observations and rollback.
- [ ] **RC-18 P2** Derive dashboard status and badges from actual evidence. Distinguish pending playtests from passing builds.

Exit when a contributor can retain lighting edits, exclude unintended friction changes and submit a clean PR without editing JSON. Record a real walkthrough separately from simulated saves.

### Phase 5

**Prove specialist collaboration** · [Codex handoff](ROADMAP_PROMPTS.md#phase-5) · example after Phases 3–4

- [ ] **RC-19 P0** Record manual [Engineering Lab playtesting](https://github.com/ajbergh/vpx-example-table/blob/main/fixtures/engineering-lab/PLAYTEST.md) against an exact candidate. Check launch, ball lifecycle, flippers, ramps, collisions, scoop, scoring, light states, sound and reset.
- [ ] **RC-20 P0** Open an isolated physics PR with expected property values and a targeted playtest.
- [ ] **RC-21 P0** Open an independent GI lighting PR with protected physics and script checks.
- [ ] **RC-22 P0** Open an independent scoring-script PR with effective-script verification.
- [ ] **RC-23 P1** Keep the three PRs open against one baseline. Rehearse combination, a deliberate conflict, missing-reference refusal and asset optimization in disposable fixtures. Verify the integrated candidate against the approved union.

Follow the [demo specifications](https://github.com/ajbergh/vpx-example-table/blob/main/fixtures/engineering-lab/DEMO_BRANCHES.md). Record actual player results separately from automated expectations. Keep unresolved playability issues visible.

### Phase 6

**Rehearse the release and obtain approval** · [Codex handoff](ROADMAP_PROMPTS.md#phase-6) · example with MCP release automation

- [ ] **RC-11 P0** Run hosted release validation with publication disabled against an approved merged Lab revision. This plumbing check can start after Phase 3.
- [ ] **RC-12 P1** Rehearse a versioned prerelease, rights and credit checks, archive verification and rollback. Match the real manifest version. Never reuse a tag.
- [ ] **RC-24 P0** Repeat on the integrated revision after RC-23. Reconcile the tested candidate and release digest. Require new evidence for a changed artifact. Record explicit approval before any actual publication.

Exit with a verified downloadable package, manual results, rights inventory, release notes, evidence manifest, checksums and tested recovery. A dry run alone does not complete RC-24.

## Tracking and scope

For every closed RC item link the PR, merged SHA, tested project path, target, workflow, artifact digest where relevant, and remaining uncertainty. Cross-link companion PRs. Do not commit private inventories, backups or restricted content. Reserve release approval for a maintainer independent of PR-provided data.

### Compatibility delivery track

Keep [compatibility requirements](COMPATIBILITY.md), [detector coverage](VPXCOMPAT_REFACTOR.md) and [the matrix](COMPATIBILITY_MATRIX.md) as supporting specifications. Defer broad detector expansion, SQLite, VPS matching, archive scanning, automatic runtime execution and visual polish until the review loop proves a specific need. R26 and the [stable release criteria](TABLE_ENGINEERING.md) remain separate.

### Remaining Table Engineering plan items

Earlier R, GT, CI and P identifiers remain valid evidence references. See [the previous roadmap and REL-03 benchmark](ROADMAP-PR1-23.md#remaining-table-engineering-plan-items), [preview assessment](COMMUNITY_PIPELINE.md) and [preview prompts](COMMUNITY_PIPELINE_PROMPTS.md). Use the RC phases above to select new work.
