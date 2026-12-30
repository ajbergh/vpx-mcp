# Community Pipeline Public Preview

> **Historical preview plan.** For current work use the [release candidate roadmap](ROADMAP.md) and [phase prompts](ROADMAP_PROMPTS.md).

[Engineering roadmap](ROADMAP.md) · [GT acceptance criteria](GITHUB_PIPELINE.md) · [Codex prompts](COMMUNITY_PIPELINE_PROMPTS.md) · [Compatibility tracker](VPXCOMPAT_REFACTOR.md)

**Decision, 20 December 2026.** Prioritize a real table contribution from checkout to reviewed release. Start with a one-field physics PR. A reviewer should see the exact change, inspect the evidence and download a permitted candidate built from the reviewed revision. Keep the pinned MCP rehearsal as a regression suite. Expand the scanner when this workflow exposes a concrete coverage gap.

## Evidence after PR 18

| Reviewed revision | Hosted evidence | Scope |
| --- | --- | --- |
| [MCP cbfbea1](https://github.com/ajbergh/vpx-mcp/commit/cbfbea1664b0f5d4613bc3ec517e5d96ae2786a2) | [PR 18](https://github.com/ajbergh/vpx-mcp/actions/runs/50629964228) and [main](https://github.com/ajbergh/vpx-mcp/actions/runs/50652178749) passed | Windows build, Rust tests, protocol smoke, pinned companion builds, compatibility evidence and engine artifact |
| [Template bf646a0](https://github.com/ajbergh/vpx-table-template/tree/bf646a045bde545161563a32981365df4e122e52) | [Main passed](https://github.com/ajbergh/vpx-table-template/actions/runs/50514727760) | Python starter, generated input, VPXTool verification and local receipt |
| [Example 37b20ec](https://github.com/ajbergh/vpx-example-table/tree/37b20ecf81736ba455fe67ad38b0dfea15c7707c) | [Main passed](https://github.com/ajbergh/vpx-example-table/actions/runs/50514729231) | Clean build of minimal extracted 1072 source and local receipt |

PRs 12–18 delivered project and script identity, preservation classification, compatibility rules, player-build evidence, finding diffs, publication hardening and native analysis. The reviewed server registers 137 tools. The scanner tracks 19 version deltas plus 22 other checks, with only two explicit player-build rules. The [tracker](VPXCOMPAT_REFACTOR.md) recorded 9 implemented, 8 partial and 7 open requirements. The [matrix](../docs/COMPATIBILITY_MATRIX.md) documents generated Windows 1072 and 1080 coverage. Neither the counts nor the older packaged evidence certify this revision on a cabinet.

The local review used the existing release executable and pinned VPXTool 0.40.6. Thirteen Python tests, the project smoke test and the compatibility rehearsal passed. No independent Rust rebuild or player execution was part of the review. The two pinned revisions in [the rehearsal](../tests/compatibility_pipeline.py) differ only in ROADMAP.md. The overlay and dynamic scenarios inject synthetic sidecars.

| Local scenario | New | Existing | Resolved | Unassessed | Checks with coverage gaps |
| --- | ---: | ---: | ---: | ---: | ---: |
| Clean | 0 | 4 | 0 | 0 | 2/41 |
| Overlay | 1 | 5 | 1 | 0 | 2/41 |
| Dynamic | 0 | 4 | 1 | 1 | 4/41 |

### First acceptance test

In an isolated clone of the example at 37b20ec, change only `src/table/gamedata.json` friction from **0.075 to 0.120 (+60%)**. Build both revisions independently with the same trusted tools. The local review supplied this temporary revision pair to the rehearsal in memory. Both receipts verified. Coverage showed one changed native stream and the clean compatibility comparison still had zero new findings. A separate `vpx_compare_native` call returned the actual friction values.

A zero regression count can coexist with a significant intentional physics change. Surface both. Require a Markdown property row, raw values and units where known in JSON, a physics scope classification and targeted manual checks for ball travel, stalls and flipper response. Round for display only. Handle a zero baseline without division. A docs-only control must never invent a physics change based on differing binary hashes.

## Gap assessment

| Gap | Current limit | Evidence needed to close |
| --- | --- | --- |
| Revision selection | The P2 branch implementation resolves exact `pull_request` base/head SHAs including forks, records the merge-ref SHA separately, resolves push `before`/`after`, and requires explicit dispatch revisions. | Hosted caller evidence must prove these identities remain exact and repeat after integration. |
| Companion adoption | The P2 branch implementation adds a reusable `workflow_call` and requires the caller to pin its complete workflow commit SHA. | Adopt it independently in the starter and example, and report the verified engine, VPXTool, rules and target identities. |
| Review detail | The current summary omits decoded changes. Selected fields, dependency comparisons, pagination and off-scope review remain incomplete. | One report separates change inventory, compatibility deltas, unknowns, partial coverage and review policy. |
| Test distribution | Sanitized report upload is enabled; candidate upload defaults to deny and is blocked for forks or non-ready outcomes. | Exercise explicit repository authorization, checksum verification and manual testing on an approved generated or authorized project. |
| Reference project | Minimal blank 1072 fixture supports structural checks only. | Retain it, add generated 1080 coverage and grow a separate original playable fixture with meaningful contributions. |
| Editor workflow | P5 branch `feature/reviewed-editor-import` implements disposable fingerprinted working copies, base/effective-script revalidation, selective subsystem/object/field approval, `ImportChangeSet` export, single-use no-clobber application, independent candidate verification, and rollback (`--editor-import` CLI and `vpx_project_*` MCP tools). | P5a must adopt these contracts in `vpx-table-template` PowerShell wrappers and walkthroughs; hosted P5 CI validation pending PR review. |
| Receipt interoperability | The Python companion pipelines and earlier Rust builds have distinct schema-v1 receipts. | P1 adds canonical schema-v2 `vpx-mcp` build receipts and producer-aware rejection of both legacy records, ambiguous records and altered evidence. P2 adds a sanitized CI projection of the local review report; hosted consumer adoption and external trust pins still need hosted evidence. |
| Release governance | Existing release automation packages the engine. P6 adds separate reusable table release automation (`.github/workflows/vpx-table-release.yml` + `scripts/vpx_table_release.py` + `schemas/table-release-v1.schema.json`) with dry-run defaults, merged-commit & unused-tag gates, allowlisted packaging, checksum extraction verification, and artifact/equivalence-bound external approval. | P6a caller adoption in `vpx-table-template` and hosted caller validation remain open. |

## Delivery order and pull request paths

Use these stable IDs in PR titles. GitHub assigns numbers independently in each repository. The original proposed MCP #19–22 map to P1, P2, P5 and P6. This documentation PR may occupy the next number. Use separate PRs for each repository.

| Order | Repository and suggested branch | Scope and exit condition | Depends on |
| --- | --- | --- | --- |
| [P1](COMMUNITY_PIPELINE_PROMPTS.md#p1) | vpx-mcp · `feature/headless-table-review` | GT-02–03, GT-15, GT-18–19, CI-14. One Rust service and headless command produce verified builds, canonical evidence and the friction report. | Current main |
| [P2](COMMUNITY_PIPELINE_PROMPTS.md#p2) | vpx-mcp · `feature/reusable-table-ci` | GT-16–20. Reusable read-only workflow, trusted tool pins, event revisions, guarded candidate upload. | P1 and verified engine build |
| [P3](COMMUNITY_PIPELINE_PROMPTS.md#p3) | vpx-table-template · `feature/community-starter` | GT-08–13. Thin wrappers, GitHub Desktop and agent guidance, LFS and permissions policy, pinned workflow. | P2 immutable revision |
| [P4](COMMUNITY_PIPELINE_PROMPTS.md#p4) | vpx-example-table · `feature/reference-pipeline` | GT-14, GT-17–20, CI-23. Adopt the template, keep 1072 and add an isolated 1080 fixture. | P3 |
| [P4a](COMMUNITY_PIPELINE_PROMPTS.md#p4a) | vpx-example-table · `demo/friction-review` | First real one-field PR. Capture the hosted comparison and authorized test package. | P4 merged |
| [P5](COMMUNITY_PIPELINE_PROMPTS.md#p5) | vpx-mcp · `feature/reviewed-editor-import` | GT-22–27. Fingerprinted working copy, staged selection and verified replay. | P1, exercise against P4 |
| [P5a](COMMUNITY_PIPELINE_PROMPTS.md#p5a) | vpx-table-template · `feature/editor-workflow` | GT-09–12, GT-22–27. Expose setup, edit, import and validate commands with human review. | P5 verified engine |
| [P6](COMMUNITY_PIPELINE_PROMPTS.md#p6) | vpx-mcp · `feature/table-release-workflow` | GT-20–21, GT-33. Separate reviewed release workflow with dry-run defaults and digest-bound approval. | P2, P4a |
| [P6a](COMMUNITY_PIPELINE_PROMPTS.md#p6a) | vpx-table-template · `feature/table-release-policy` | Opt-in release caller and maintainer guidance. | P6 immutable revision |
| [P7](COMMUNITY_PIPELINE_PROMPTS.md#p7) | vpx-example-table · `feature/engineering-lab` | GT-14, GT-28–34, CI-23. Original playable fixture, specialist PRs and release rehearsal. | P4, P5a and P6a for full rehearsal |

P5 and P6 can proceed independently once their prerequisites land. The first useful checkpoint is P4a. Avoid expanding library indexing, VPS matching, archive scanning or automatic remediation ahead of a working review loop. R26 remains deferred. A manual launch on an authorized tester’s machine is separate from CI.

## Shared contracts

- **One engine.** Reuse Rust services from MCP and CLI. Keep repository wrappers small. Proposed `vpx-mcp table-review` accepts clean base and candidate roots, explicit profile and output paths. Support standalone build/check. Record stable exit behavior for success, policy failure, incomplete mandatory evidence and execution errors.
- **Evidence.** Reuse current contracts where compatible. `schemas/build-receipt-v2.schema.json` and `schemas/table-review-v1.schema.json` define canonical build and review outputs. P1 golden vectors cover canonical receipt bytes and the unrounded friction calculation. The Python flat v1 receipt and old MCP nested v1 receipt remain distinct and are rejected by the canonical checker. A sidecar change can alter effective-script/deployment identity independently of the binary.
- **Trust.** Pin workflow and actions to reviewed full SHAs. Source engine and tool digests from trusted configuration independent of PR content. Verify before use. Treat both trees as data. Never execute contributor scripts, actions, hooks or table code. Use isolated ephemeral runners, read-only permissions, no persisted credentials or secrets and bounded output. Protect required checks from caller edits. Sanitize Markdown, paths and untrusted names.
- **Review.** Compare exact table settings, named objects, assets, script origins and dependencies. Show intended scope, incidental changes, unsupported records, truncation and runtime unknowns. Report new, existing, resolved and unassessed findings under matching rules. Lost coverage cannot resolve a finding. Begin advisory for heuristics. Fail required integrity checks on invalid or stale evidence.
- **Distribution.** Default to sanitized reports. For authorized material include a candidate VPX, review.md, review.json, compatibility.json, provenance.json, deployment.json, PLAYTEST.md and SHA256SUMS.txt. Limit retention. No raw private scripts, personal paths, ROMs or unauthorized assets. Approval must originate outside PR-controlled files. Recheck the exact merged artifact before release. If its digest changes, require fresh testing or explicit reviewed equivalence.

## P2 reusable workflow contract

The `feature/reusable-table-ci` implementation adds `.github/workflows/vpx-table-ci.yml` as a Windows `workflow_call` workflow. Its typed inputs identify the project path, VPX target, player profile, policy, expected scope, report destinations and optional dispatch revisions; workflow outputs expose the sanitized policy outcome and whether candidate packaging was authorized. Pull requests use the event's actual base/head repositories and SHAs (including fork heads); the tested merge-ref SHA is recorded separately. Pushes require a non-zero `before` SHA and a matching `after`/run SHA. Dispatch requires explicit base/head inputs, with head equal to the run SHA; dispatch has no verified merge ref and reports none. Other event kinds and substituted revisions fail closed.

The called workflow is checked out from `job.workflow_repository` at `job.workflow_sha`; its own resolver requires `job.workflow_ref` to end in that same full SHA. Callers must therefore use an immutable P2 commit, never a branch or mutable tag. P3 should use:

```yaml
uses: ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml@<reviewed-40-character-commit-sha>
with:
  project-path: path/to/project
  target: "10.9"
  profile-id: windows-7328
  player-build: 7328
  platform: windows
  review-policy: advisory
```

The pin file fixes the P1 engine repository/revision, Cargo.lock digest, Rust/Cargo toolchain, compatibility catalog, and embedded VPXTool source identity. The public Actions artifact endpoint requires authentication, so this workflow builds the exact trusted P1 source once rather than fetching the prior CI binary. Both clean project checkouts are processed by that same binary and its embedded VPXTool backend. It records the actual engine binary digest for the run; the source-build pin is not a claim that independent release binaries are byte-for-byte reproducible. The trusted workflow supplies a generated empty community replacement index pinned by SHA-256 for review/release compatibility analysis, so compatibility coverage is complete when no local replacement mapping exists.

Every action uses a full commit SHA. Checkouts disable persisted credentials; the ephemeral runner has `contents: read`, uses no caller-provided secrets, and exposes no write permission. The GitHub-provided token is read-only and used only by checkout actions. Only the pinned workflow/engine code is executed; candidate checkouts are treated as data and their scripts, hooks, actions and dependency installers are never run. Sanitized report JSON and Markdown are constrained to exact filenames under `reports/` and uploaded for seven days. Candidate packages contain the candidate VPX, sanitized reports, provenance/deployment summaries, a manual test plan and SHA256SUMS; upload is opt-in via the caller repository variable `VPX_TABLE_CANDIDATE_ARTIFACT_POLICY=allow`, only for non-fork `review_ready` results, and retained for three days. Forks, other outcomes and the default `deny` setting block candidate upload.

These YAML controls are not a substitute for repository governance. Maintainers must protect the default branch, require review of caller workflow and policy changes, bind the required `table-review` check to GitHub Actions, and restrict who can change `VPX_TABLE_CANDIDATE_ARTIFACT_POLICY`. Where available, require the workflow from the protected base branch as a ruleset-required workflow. Do not let a PR weaken or remove its own required check. The workflow output remains advisory unless `review-policy: require-ready` is selected; keep that choice aligned with the repository's protected-check policy.

### Deployment package roots (v1 and v2)

A deployment or release review uses a `deployment-package.json` beneath the configured head project. Version 1 binds `project_path`, `head_sha`, `profile` and one `application`/`preferences` root set (paths `application` and `preferences` under the package) and supplies those roots to both base and candidate analysis. Version 2 (`schemas/deployment-package-v2.schema.json`) adds required `base_sha`, optional explicit `head_sha` (the exact checked-out head revision is always verified and recorded in the report, avoiding a self-referential commit hash in a committed manifest), and separate `roots.base` / `roots.head` declarations; each side declares its own normalized `application` and `preferences` paths relative to the package (for example `base/application` and `head/application`) with inventory digests. The workflow verifies both sides' inventories, passes distinct base/candidate root paths to the engine, and checks each side's selected script evidence against its own side's roots. Root paths cannot escape the package or traverse links/junctions; missing, changed, stale or digest-mismatched roots fail closed. Release validation verifies manifest integrity and both inventories but binds its candidate effective-script evidence to the head roots.

## P6 reusable table release contract

The `feature/table-release-workflow` implementation keeps `.github/workflows/release.yml` (engine releases) completely separate and adds `.github/workflows/vpx-table-release.yml` as a Windows `workflow_call` workflow for table repositories. Callers must pin the full 40-character commit SHA of `vpx-table-release.yml` and pass `project-path`, `release-version`, `target`, `profile-id`, `player-build`, `platform`, and optional `release-manifest` (default `release/table-release.json`), `default-branch` (`main`), `approved-revision`, and `publish` (default `false`, dry-run).

Validation runs with `permissions: contents: read`. It refuses `pull_request` events, unmerged commits (`git merge-base --is-ancestor`), dirty checkouts, reused tags or existing GitHub releases, missing `rights` flags, unauthorized/forbidden files, and stale `manual_evidence` sign-offs. It rebuilds cleanly using the trusted P1 pins (`scripts/vpx-table-ci-pins.json`), binds `schemas/table-release-v1.schema.json` (version, commit, source/manifest/script/output/extracted-tree/receipt hashes, toolchain, rules catalog, effective script, credits, rights, dependencies, compatibility, manual evidence, known limitations, and packaged files), packages only allowlisted files + `SHA256SUMS.txt`, and extracts & verifies the archive. Publication (`publish: true`) requires both `VPX_TABLE_RELEASE_POLICY=allow` and `VPX_TABLE_RELEASE_APPROVAL` matching the exact commit, source, manifest, script, and either the exact `output_sha256` or explicitly authorized `approved_extracted_tree_sha256` equivalence. Never reuse tags; roll back defective releases by reverting on the default branch and releasing a new patch version.

## Preview sign-off

- [ ] Create a table repo from the starter and run one setup command in a clean Windows checkout.
- [ ] Build a working copy, edit it in VPX Editor and import only reviewed changes.
- [ ] Open a real table PR. Record its URL, base, head, tested merge revision if any, trusted workflow and tool digests.
- [ ] Show independently verified builds, exact friction delta, compatibility changes, coverage gaps and negative controls.
- [ ] Download the allowed candidate as a second tester, verify checksums and record build, deployment profile, player version, observations and unresolved limitations.
- [ ] Rehearse independent physics, lighting and scripting contributions, a conflicting edit, a broken reference and an asset optimization. Revalidate the combined revision.
- [ ] Rehearse approved release packaging, manifest validation and rollback without publishing. Require separate authorization for production publication.

Update this checklist with links to reviewed evidence. Keep [the existing 1.0 gates](TABLE_ENGINEERING.md) independent of preview sign-off.
