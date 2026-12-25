# Community Pipeline Release Candidate

**23 December 2026 · Review through MCP PR #36**  
[Next Codex prompts](ROADMAP_PROMPTS.md) · [Previous RC plan](ROADMAP-PR24-36.md) · [Previous prompts](ROADMAP_PROMPTS-PR24-36.md) · [Earlier engineering record](ROADMAP-PR1-23.md)

**Start with [Phase 1 — correct multi-project review](ROADMAP_PROMPTS.md#phase-1).** The hosted workflow now reaches Engineering Lab. It still cannot demonstrate an eligible, downloadable Lab candidate. Fix how reports and packages select their project, then prove a complete deployment review before asking a tester to play the table.

## What changed

| Main branch reviewed | Hosted evidence | What it proves |
| --- | --- | --- |
| [vpx-mcp 144ea0e](https://github.com/ajbergh/vpx-mcp/tree/144ea0e1f3b54b51854caf355b2a287a4bf033b0) | [Build and smoke passed](https://github.com/ajbergh/vpx-mcp/actions/runs/51398806858) | 144-tool handshake, reviewed editor import, headless comparison, companion fixtures and dry-run release tests. |
| [vpx-table-template 5b372f5](https://github.com/ajbergh/vpx-table-template/tree/5b372f52d4afb9bad33cb843cb137e210defb0fc) | [Bootstrap passed](https://github.com/ajbergh/vpx-table-template/actions/runs/51383628106) | The generated starter passed. The table-review job was skipped for the empty template. |
| [vpx-example-table 18c0ad0](https://github.com/ajbergh/vpx-example-table/tree/18c0ad088814f0937b2c670b556a05da2f448acb) | [Reference and advisory review passed](https://github.com/ajbergh/vpx-example-table/actions/runs/51386098636) | All three projects appear in the review. Upload of a candidate and strict policy enforcement were skipped. |

- [#25](https://github.com/ajbergh/vpx-mcp/pull/25) adds checkout-bound nested provenance and affected-project selection. [#26](https://github.com/ajbergh/vpx-mcp/pull/26) adds review contexts and eligibility checks. Keep those features and regression fixtures.
- PRs #27–31 introduced bundles, separated workflow and engine revisions and fixed root checkout handling. [#32](https://github.com/ajbergh/vpx-mcp/pull/32) embeds VPXTool 0.40.6. PRs #33–35 promoted the self-contained path and rehearsed the companion pins. [#36](https://github.com/ajbergh/vpx-mcp/pull/36) replaces Chrono with Jiff in the embedded code.
- [Bundle v3](../scripts/vpx-table-bundle.json) selects workflow revision `9c23e99` and engine `69af750`. The two companion repos consume the workflow pin. MCP main has advanced beyond that engine. Test the next promotion explicitly. Use the single executable and verify its embedded backend identity. Do not require a separate VPXTool installation for v3.
- The local review ran Python discovery on all three matching checkouts. MCP passed 44 tests, the template passed 6 and the example passed 8. Two tool-dependent tests skipped and the local reference script stopped because the pinned tool checkout was absent. On the hosted runner the [example job](https://github.com/ajbergh/vpx-example-table/actions/runs/51386098636/job/158768197082) passed nine tests and its generated reference checks. No new local Rust build, gameplay test or release was performed in this assessment.

## What the latest report actually says

The [example run](https://github.com/ajbergh/vpx-example-table/actions/runs/51386098636) compared `851e825` to `18c0ad0` with Windows build 7328. Its [short-lived review archive](https://github.com/ajbergh/vpx-example-table/actions/runs/51386098636/artifacts/17686216762) was downloaded and its GitHub SHA-256 verified. It contained only table-review.json and table-review.md. Keep this summary after artifact expiry.

| Reviewed project | Outcome | Candidate VPX hash prefix |
| --- | --- | --- |
| Root 1072 | incomplete_evidence | a52661c2c08e |
| fixtures/engineering-lab | incomplete_evidence | ae8d2bc32b60 |
| fixtures/generated-1080 | incomplete_evidence | c035d902944c |

The source review used advisory policy and exit code 3. Its summary showed zero new and two existing findings, no scope drift and three unknowns. Effective-script search coverage was incomplete. Do not interpret these counts as a verified workspace total. The package profile flag alone cannot authorize a source review. The tested revisions were a pin update, not an isolated Lab physics contribution.

### Two defects to reproduce first

1. [Aggregation](https://github.com/ajbergh/vpx-mcp/blob/144ea0e1f3b54b51854caf355b2a287a4bf033b0/scripts/vpx_table_ci.py#L1154) shallow-copies the first sanitized report, then changes its nested policy. A local probe with stubbed sanitized inputs reproduced a ready first result becoming incomplete when a second project was incomplete. Other summary fields still describe the first project. Compute an independent workspace result and preserve every per-project result.
2. [Packaging](https://github.com/ajbergh/vpx-mcp/blob/144ea0e1f3b54b51854caf355b2a287a4bf033b0/scripts/vpx_table_ci.py#L1386) uses the configured head project with the aggregate candidate digest inherited from the first report. The inspected artifact has the root first and a different Lab digest. This is a code-path risk. Upload was skipped, so a failed or incorrect publication was not observed. Match the verified revision and normalized path explicitly and refuse absent or ambiguous targets.

Phase 1 regression tests reproduced both defects before production changes. `test_workspace_aggregation_preserves_project_results_and_is_order_independent` failed because the aggregate remained schema v1 and aliased the first project's policy; `test_candidate_project_selection_is_exact_and_rejects_missing_duplicate_or_stale` failed because no project-identity selector existed. A third failing control, `test_root_project_change_isolated_and_removed_or_moved_projects_fail_closed`, showed that a root-table-only change selected all three projects. After the changes, all three regressions pass on generated inputs. Follow-up branch review found that Rust emits an empty project path for a checkout-root project; the workflow now canonicalizes that receipt identity to `.`. `test_empty_rust_root_receipt_path_normalizes_and_selects_root` covers aggregation and candidate selection with that producer-shaped input.

### Phase 1 implementation evidence — local and repository CI, not caller-hosted

- The reusable workflow now emits workspace schema v2 with sorted per-project schema-v1 evidence, preserved per-project outcomes/exit codes, deterministic workspace policy, target/profile-specific totals, and explicit configured-project authorization. The Rust compare output remains schema v1, so single-project Rust consumers are unchanged.
- Candidate selection requires one normalized configured project in the affected set, matching the verified head revision and manifest/output digests. Workspace and project decisions, context, authorization and candidate identities are linked before report files are written. Fork, external artifact policy and review context gates remain required.
- Markdown is rendered from sanitized reports only. It includes per-project outcomes, exact setting values, no-change rows, coverage loss and machine-readable counts; raw engine Markdown and private evidence detail are not published.
- Local checks after root-path normalization: `test_vpx_table_ci.py` (23 tests), full Python discovery (50 tests), `actionlint`, and generated `table_review_smoke.py` passed. The companion pipeline integration smoke passed for the starter and example checkouts after isolated setup from the starter's pinned bundle; both pipelines, receipt checks, and source-drift rejection passed. The temporary tool cache was removed. PR #38's [hosted Build and smoke test](https://github.com/ajbergh/vpx-mcp/actions/runs/51425441987) passed the Rust checks and repository integration smokes on the earlier code commit `ec5b630`; that run does not include this follow-up fix. This is repository CI, not the promoted consumer caller; no real candidate upload was attempted and no human gameplay or rights result is claimed.
- Hosted follow-up remains a dependency: after the workflow/schema change is promoted into an immutable bundle, update the promoted caller at `vpx-example-table/.github/workflows/validate.yml` and run Lab-only and shared-change controls. Confirm distinct root/Lab/1080 results and the Lab candidate digest; keep external artifact authorization unchanged. This follow-up is not evidence until hosted runs exist.

### Phase 2 implementation evidence — local generated package; not caller-hosted

- The generated CLI smoke now runs source, build, deployment and release review contexts against one build per base/head project. Source-only and build-only evidence remain ineligible; empty deployment roots and an unapproved release are denied. A self-contained generated package with distinct, nonempty application/preferences inventories and a table-name script selected by the resolver reaches `review_ready`. The smoke checks the JSON decisions, selected origin/digest/byte count and both inventories, plus the Markdown outcome and exact friction delta. Generated scripts are never executed; no upload or gameplay result is claimed.
- The workflow helper accepts one version-1 `deployment-package.json` beneath the configured head project. Its exact inputs are `project-path`, `review-context: deployment`, `deployment-package-path`, `target`, and the complete profile tuple (`profile-id`, `player-build`, `platform`). The manifest binds normalized project path, exact head SHA, profile, and exactly two bounded roots named `application` and `preferences`, each with an inventory digest. Selected origin, search step, relative file, exact script digest and byte count, root inventories, policy and profile are rechecked before report files are written. Sanitized JSON/Markdown preserve machine-readable authorization and manifest/inventory digests while omitting package paths, raw scripts and raw engine Markdown. Candidate artifact policy remains an independent authorization gate.
- The shared gate is conservative: only observed, nonempty application and preferences inventories plus a selected package-root table-name script can satisfy deployment completeness. Unconfigured, missing, inaccessible, empty, ambiguous, changed, stale, malformed or digest-mismatched evidence cannot authorize a candidate. Structural validation runs in advisory mode too. Release publication additionally requires complete compatibility and effective-script evidence, rights/metadata, and approval; a dry-run is not publication.
- The current workflow contract has one head-bound package and supplies its verified roots to both base and candidate analysis. Phase 3's separate base/head roots requirement is therefore still open: extend the versioned package/workflow contract before claiming that consumer case is covered. Phase 3 must also promote an immutable successor bundle, update the example caller, and run hosted Lab-only/shared controls. The pinned caller still consumes bundle v3 and its source-context call has no configured runtime roots.
- **Phase 3 decision table / minimum hosted matrix:**

  | Case | Required evidence | Expected decision |
  | --- | --- | --- |
  | Source-only / clean build only | No deployment package and no complete runtime comparison | `incomplete_evidence`; candidate unauthorized |
  | Complete deployment control | Head-bound manifest v1, exact profile/revision/project, both bounded nonempty roots, exact selected script identity, complete mandatory evidence, no scope drift/new mandatory finding/truncation | `review_ready`; package may proceed only if fork and artifact-policy gates also allow |
  | Missing or observed-empty root; unresolved or ambiguous script | Root inventory or selected identity incomplete | Deny candidate before package output |
  | Stale revision/profile/project, changed inventory/script, wrong digest, traversal/link, or duplicate target | Manifest/package verification mismatch | Structural failure before report/package output |
  | Fork or artifact policy deny | Otherwise valid deployment evidence | No candidate artifact |
  | Release without all approval/rights/compatibility evidence | Deployment package may be complete, release gate is not | Publication denied; dry-run remains non-authorizing |

- Local regressions cover package binding/tampering, stale or mixed profile, missing roots, exact selected script bytes, sanitized JSON/Markdown, advisory structural failures, fork and artifact gates, and release completeness. Keep the hosted cases above distinct from this generated fixture evidence; no real package upload has been attempted.
- Latest local checks: workflow/release helper tests (37), full Python discovery (57), Rust tests with `--locked` (255 passed, 8 ignored), locked release build, `cargo fmt --all -- --check`, `actionlint` on both changed workflows, Python compilation, schema JSON parsing, and the generated four-context CLI smoke all passed. No hosted caller run, real upload, human approval or gameplay test occurred; a JSON Schema semantic validator was unavailable in this environment.
- The repository's [Build and smoke test](https://github.com/ajbergh/vpx-mcp/actions/runs/51537893980) passed on implementation commit `ba995963ba2f16fe6b8a14969410eb3971314c21`, including locked Rust checks, release build, companion pipeline rehearsals and the headless review/release smokes. This is repository CI evidence, not a promoted caller run or a real candidate upload; no human approval or gameplay result is claimed.

### Phase 3 implementation evidence — downstream promotion merged

- MCP PR #40 merged by squash at `ed521f7bd8162b51f358064acda4ba3549545d82`. The merge did not retain proposed workflow source commit `879e53b3b46943261065155a52dde620e1638c0b` as an ancestor, and the merged `scripts/vpx_table_ci.py` content differs from that source. The fail-closed promotion guard correctly refuses v4; no consumer was pinned to it.
- Follow-up bundle v5 retargets validation and release workflows to merged source `ed521f7bd8162b51f358064acda4ba3549545d82`, retaining merged engine `474fa586d427daefc10017d04de59c21765e6e56`, normalized `Cargo.lock` digest `6b918d401829de9d86efab4720e00bffe099a445eaecd645591e7f403ea30c94`, and verified embedded VPXTool 0.40.6 source identity `e2f628b7f3cc645802a0c0b5843966ed9ac654c42f6ed3e694e54f9f8a4fd448`. Its rollback intentionally skips unusable v4 and targets consumer-current v3, preserving the v2 external-backend record farther down the chain.
- Candidate packaging rechecks the verified head SHA, candidate output and manifest digests, selected project, workspace and project decisions, profile, context, and authorization before creating package files. It includes both build receipts, the project-provided `PLAYTEST.md`, checksum instructions, a run-linked tester handoff and recovery guidance. Generated negative tests confirm mismatched workspace identities and stale report revisions are denied before package output. These are generated fixtures, not a real upload.
- The promotion helper verifies the clean merged-source checkout and embedded binary before preparing a consumer update. It now binds each `trusted-pipeline.json` revision to exactly one corresponding reusable-workflow caller and prepares the three-file change together; missing, duplicate, mixed, stale or mismatched caller pins are refused before writes. Consumer origin and current `origin/main` are checked exactly. Automatic approval, merge and publication remain disabled.
- A template promotion plan was generated against the v5 candidate and clean detached MCP source `ed521f7`; it targeted both workflow callers and both trusted pins. Template PR [#6](https://github.com/ajbergh/vpx-table-template/pull/6) merged at `8986221b5378387c4f82d75d189f970dccd0caf1`, then example PR [#8](https://github.com/ajbergh/vpx-example-table/pull/8) merged at `5f6298cb37c25eec219bd4638e448f2ec06100ba`.
- Candidate packaging now accepts only workspace schemas 1/2 and project schema 1. Unsupported/missing versions and attempts to attach a separate project decision to a legacy single-project report fail before output creation; generated regression tests cover the denials.
- Local follow-up checks: all 62 Python tests, `actionlint`, Python compilation and `git diff --check` passed. The retargeted v5 bundle and existing release binary passed bundle and embedded-provenance verification against a clean detached checkout at `ed521f7`. The template bootstrap and populated example passed, and hosted Lab-only/shared controls were tested. No smoke executed table scripts or uploaded an artifact.
- MCP PR #40's [Build and smoke check](https://github.com/ajbergh/vpx-mcp/actions/runs/51627037982) passed on reviewed head `f6fea979f8783e8408617fdaaf92fa5c97668a6e`; PR #40 is merged at `ed521f7`. This is repository CI evidence, not a promoted consumer caller run, candidate upload, or tester verification.
- No hosted promoted-caller run, candidate download, independent checksum verification, or human playtest has occurred. RC-10 remains open; no artifact link or human result is claimed.

### Phase 4 editor workflow evidence

- Template PR [#9](https://github.com/ajbergh/vpx-table-template/pull/9) implemented the P4 thin wrapper flow and merged at `c8187086ee9acfd0adbc2ad132bd01aeb6619927`. Example PR [#10](https://github.com/ajbergh/vpx-example-table/pull/10) ports the wrappers with explicit root, Engineering Lab and 1080 project/profile handling. The native P1 `--editor-import` CLI remains the source of working-copy creation, planning, changeset export, application and independent verification; setup uses only the embedded VPXTool.
- Local and hosted generated evidence is structural only: 12 template tests, clean setup rebuild, `actionlint`, 13 example tests, setup retry, reference rehearsal and hosted PR/push checks passed. No real VPX Editor save, GI-only/friction-exclusion human edit, gameplay test or independent walkthrough was performed.
- RC-13–18 remain partially or fully evidenced according to the ledger below. RC-15 and RC-19-style manual evidence remain open until a real authored walkthrough and playtest are recorded.

## RC ledger

**Delivered** means the specified engineering capability has implementation and test evidence. **Partial** means a remaining acceptance condition is listed. **Open** includes work without sufficient proof. No numerical readiness estimate substitutes for acceptance.

| Item | Status | Evidence or outstanding requirement |
| --- | --- | --- |
| RC-01 | Delivered | Nested receipts bind checkout revision and project path. Retain negative ancestry and escape tests. |
| RC-02 | Delivered | Bounded project discovery supports the three layouts. Preserve single-project use. |
| RC-03 | Delivered | Schema-v2 project isolation, root/Lab/1080 selection and deterministic aggregation passed local and hosted promoted-caller controls; the shared report selected root/Lab/1080 and Lab-only selected only Lab. |
| RC-04 | Delivered | Source, build, deployment and release contexts exist. Preserve their distinct evidence requirements. |
| RC-05 | Partial | A generated, complete deployment package now reaches review_ready in the actual CLI smoke; demonstrate it on the Lab through the promoted hosted caller. |
| RC-06 | Partial | Local generated denials cover missing/empty roots, stale or mismatched package evidence, advisory structural failures, fork and release gates. Demonstrate mandatory failures and advisory warnings separately in hosted consumer checks. |
| RC-07 | Delivered | MCP PR #41, template PR #6 and example PR #8 merged the corrected v5 bundle, workflow source `ed521f7`, engine `474fa586`, embedded VPXTool and downstream pins. |
| RC-08 | Delivered | The [promotion helper](../scripts/promote_table_bundle.py) plus template bootstrap and populated example verification validate tracked content, clean merged source, embedded binary and strict caller/trusted-pin combinations. |
| RC-09 | Partial | Local and hosted caller selection/package binding is implemented and fail-closed. A real authorized deployment-context upload remains unproven; source-context reports are not candidate authorization. |
| RC-10 | Open | Independent download, file list, checksum and tester record. |
| RC-11 | Open | Hosted release workflow dispatch against an approved merged Lab revision, publication disabled. |
| RC-12 | Open | Versioned prerelease rehearsal, duplicate-tag refusal and demonstrated rollback. |
| RC-13 | Partial | P5a prepare/plan/export/apply/verify/status wrappers exist in template PR #9 and example PR #10, using the native embedded VPXTool CLI. Merge and a real human editor save remain outstanding. |
| RC-14 | Delivered | The P1 engine has headless review and editor-import services; template/example `review` wrappers match project, target, profile, scope and result inputs in local/hosted generated checks. |
| RC-15 | Open | Record a fresh GitHub Desktop contribution with an actual editor save and review. |
| RC-16 | Delivered | Sanitized Markdown and schema-v2 JSON include per-project decisions, exact settings, per-profile/workspace totals, unknowns, truncation and lost coverage; hosted shared and Lab-only caller runs preserve machine-readable evidence. |
| RC-17 | Partial | The generated package includes run/artifact identity, checksum and recovery guidance. Validate it on an actual downloaded candidate and record recovery steps with an independent tester. |
| RC-18 | Open | Evidence-linked project dashboard. Distinguish build, review, artifact, gameplay and release states. |
| RC-19 | Open | Manual Lab playtest on a digest-bound candidate. Structural tests are insufficient. |
| RC-20 | Open | Lab physics contribution. The earlier root friction change is a control only. |
| RC-21 | Open | Independent Lab lighting contribution with protected physics and script checks. |
| RC-22 | Open | Independent scoring contribution with effective-script evidence. |
| RC-23 | Partial | Local conflict and negative fixtures exist. Demonstrate the reviewed union of three simultaneous PRs. |
| RC-24 | Open | Integrated approved release, matching evidence, independent sign-off and recovery. |

## Next six phases

| Order and prompt | Repository and proposed branch | Acceptance checkpoint |
| --- | --- | --- |
| [1. Correct project selection](ROADMAP_PROMPTS.md#phase-1) | MCP · `fix/rc-project-report-isolation` | RC-03, RC-09, RC-16. Mixed outcomes stay independent, project order cannot change totals or the selected candidate, and no fallback selects a different table. |
| [2. Prove eligibility](ROADMAP_PROMPTS.md#phase-2) | MCP · `feature/rc-deployment-evidence` | RC-04–06. Generated complete/incomplete decisions are locally verified; the hosted caller and separate base/head roots remain pending. |
| [3. Promote and deliver](ROADMAP_PROMPTS.md#phase-3) | MCP → template → example · separate `feature/rc-candidate-promotion` branches | RC-07–10, RC-17. Verify a new immutable bundle, promote by reviewed PRs, test hosted selection and obtain a second tester’s checksum confirmation. |
| [4. Complete the editor path](ROADMAP_PROMPTS.md#phase-4) | Template → example · `feature/rc-editor-workflow` | RC-13–18. Demonstrate a clean clone, one-command review, selective editor import and a human walkthrough. Begin wrappers in parallel once the CLI contract is stable. |
| [5. Collaborate on the Lab](ROADMAP_PROMPTS.md#phase-5) | Example · three `demo/lab-*` branches | RC-19–23. Test the baseline, compare independent changes from a common SHA and verify their combined candidate. |
| [6. Rehearse the release](ROADMAP_PROMPTS.md#phase-6) | Example · `feature/rc-release-evidence` | RC-11–12, RC-24. Dry-run plumbing may start after Phase 3. Final approval requires the integrated revision and tested artifact. |

**First public-preview checkpoint:** a real Lab-only PR shows the exact change and the correct Lab identities, produces an authorized tester download, and a second person verifies the checksum. Keep editor, gameplay and publication sign-offs separate. A successful release helper unit test does not close RC-11.

### Evidence to retain

Record RC ID, repo and PR, immutable base and head, normalized project path, tested merge revision, bundle and engine digests, player profile, run URL, policy outcome, artifact digest, reviewer and remaining unknowns. Keep a sanitized summary after temporary artifacts expire. Never publish personal inventories, private scripts or unapproved media. Require fresh evidence when candidate bytes change. A dry run never authorizes publication.

### Compatibility delivery track

Keep [GT requirements](GITHUB_PIPELINE.md), [compatibility requirements](COMPATIBILITY.md), [the detector ledger](VPXCOMPAT_REFACTOR.md) and [the coverage matrix](COMPATIBILITY_MATRIX.md) as supporting contracts. Defer broad detector expansion, SQLite, VPS matching, ZIP indexing and automatic remediation until a concrete review gap warrants them. Preserve R26 runtime isolation and separate [1.0 release criteria](TABLE_ENGINEERING.md).

### Remaining Table Engineering plan items

See [the previous RC assessment](ROADMAP-PR24-36.md), [earlier engineering evidence including REL-03](ROADMAP-PR1-23.md#remaining-table-engineering-plan-items) and [the original preview](COMMUNITY_PIPELINE.md). Historical branch states and old pin instructions are snapshots. Use this ledger to choose work.
