# Codex prompts for the Community Pipeline Release Candidate

[Active roadmap](ROADMAP.md) · [Development guide](DEVELOPMENT.md) · [Earlier preview prompts](COMMUNITY_PIPELINE_PROMPTS.md)

Paste one block at a time into VS Code. Open all three repositories for cross-repository phases. The branches are suggestions. PR numbers are assigned by GitHub. If a phase spans repositories, land dependencies through review before promoting their immutable revisions. A completed implementation and an observed acceptance result are separate milestones.

## Phase 1

**Nested provenance and project selection** · [RC-01–03](ROADMAP_PROMPTS.md#phase-1)

```text
Deliver Phase 1 (RC-01–03) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-mcp.
Suggested branches in the same order: feature/rc-nested-project-review.
Read vpx-mcp/docs/ROADMAP.md Phase 1, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Start from the post-#23 main or its successor. Inspect src/project_provenance.rs, src/project.rs, src/table_review.rs, scripts/vpx_table_ci.py, scripts/vpx_table_release.py, both reusable table workflows and existing schemas. Compare with vpx-example-table/tests/test_engineering_lab.py and the validation and release callers. Reproduce the null nested revision before fixing it.

Pass an explicit trusted checkout boundary into revision resolution. Track repository SHA and normalized relative project path independently of project source and manifest hashes. Preserve root projects and standalone local checks. Reject wrong revision, unrelated or nested Git metadata, root escapes, links and ambiguous project ownership. Never assign a guessed revision. Keep release and review selection consistent.

Define a bounded workspace mapping and affected-project selection based on both trees. A PR cannot omit an existing check by changing its own mapping. Handle shared assets, docs, renames, deletions, new projects and unknown paths with documented conservative fallbacks. Compare each selected project independently. Aggregate results without hiding failures.

Use synthetic nested Git fixtures for root 1072, generated 1080 and Lab. Show old failure and fixed base/head receipts, a Lab-only change, a shared edit, missing project and escape rejection. Preserve the pinned two-revision control. Report the interface and caller changes required for Phase 3. Do not repin consumers in this PR.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run cargo fmt --all -- --check, cargo check --locked, cargo test --locked, cargo build --release --locked, Python test discovery and the relevant pinned smoke tests in docs/DEVELOPMENT.md. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

## Phase 2

**Review contexts and mandatory evidence** · [RC-04–06](ROADMAP_PROMPTS.md#phase-2)

```text
Deliver Phase 2 (RC-04–06) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-mcp.
Suggested branches in the same order: feature/rc-review-contexts.
Read vpx-mcp/docs/ROADMAP.md Phase 2, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Require Phase 1 revision evidence. Trace src/table_review.rs, effective-script search and coverage, scripts/vpx_table_ci.py and the candidate policy tests. Reproduce incomplete_evidence on the generated control where application and preference search roots are absent.

Specify source, build, deployment and release contexts in the engine, CLI, schema, receipt and reusable workflow. Define mandatory evidence per context, which external inputs are intentionally outside a package, and how no-override claims are proven. Preserve backward-compatible conservative defaults. A source-only success must never qualify for candidate publication. Never create empty substitute directories to manufacture coverage.

Test the same binary with a complete declared package profile and an incomplete cabinet profile. Verify a legitimate review_ready result only in the satisfied context. Exercise inaccessible roots, shadowed edits, missing controls, sidecar-only drift, truncated evidence, stale receipt, changed rules, scope drift and new findings. Keep skipped coverage unassessed. Ensure integrity failures fail required checks even under advisory review. Preserve independent maintainer authorization and fork denial.

Provide a decision table and golden JSON/Markdown output. Include exact commands reproducing the positive and negative cases without credentials or runtime execution.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run cargo fmt --all -- --check, cargo check --locked, cargo test --locked, cargo build --release --locked, Python test discovery and the relevant pinned smoke tests in docs/DEVELOPMENT.md. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

## Phase 3

**Bundle promotion and candidate download** · [RC-07–10](ROADMAP_PROMPTS.md#phase-3)

```text
Deliver Phase 3 (RC-07–10) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-mcp → vpx-table-template → vpx-example-table.
Suggested branches in the same order: feature/rc-engineering-bundle, feature/rc-promote-bundle, feature/rc-lab-review.
Read vpx-mcp/docs/ROADMAP.md Phase 3, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Work in a multi-root checkout. Require the Phase 1 and 2 changes to be merged and verified. Use the three listed branches in repository order, one PR per repo. Never invent a future pin or treat an open prerequisite as merged.

In MCP, inspect scripts/vpx-table-ci-pins.json and the two reusable workflows. Define a versioned, trusted bundle with engine, validation and release references, catalog, schema compatibility, lockfile and tool identities. Test digest mismatches, incompatible versions, mixed revisions and rollback. Provide a repeatable promotion command or reviewed update-PR workflow. No automatic approval, publication or self-referential pin.

In the template, consume the approved immutable bundle and verify clean setup, stale evidence and rollback. In the example, adopt the reviewed pins, target fixtures/engineering-lab for both review and release and keep both controls. Replace the expected null nested revision with the exact checkout SHA. Demonstrate scoped selection with a Lab-only edit. Record which projects were exercised.

Exercise denial first for forks, unknown rights, missing approval and incomplete evidence. For explicitly permitted generated material, test a short-lived candidate with VPX, review reports, compatibility, provenance, deployment, playtest and checksums. Never change repository authorization settings to force a pass. Verify downloads in isolation and leave RC-10 open until an independent tester supplies evidence. Record the precise handoff if a promotion depends on a merge.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run the affected repositories’ documented tests, Python discovery and applicable pinned integration checks. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

## Phase 4

**Editor contribution and reviewer experience** · [RC-13–18](ROADMAP_PROMPTS.md#phase-4)

```text
Deliver Phase 4 (RC-13–18) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-table-template → vpx-example-table.
Suggested branches in the same order: feature/rc-editor-workflow, feature/rc-editor-rehearsal.
Read vpx-mcp/docs/ROADMAP.md Phase 4, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Confirm RC-07 pins expose P5 editor import. Inspect scripts/setup.ps1, scripts/pipeline.py and the pinned MCP CLI and editor smoke tests. Implement thin PowerShell entry points for setup, build, edit, import-changes, validate and review, using the supported contracts. Prepare a disposable working copy and explain how to open it manually. Never launch a player or overwrite original inputs.

Make review selection explicit. Preview the exact source diff, reject a changed base, support cancellation, surface unknown records and verify the rebuilt candidate against approved intent. Test a simulated GI edit with accidental friction drift. Confirm approved lighting survives while physics is preserved. Include an external override case. Compare local output with the same pinned CI review.

Document a GitHub Desktop walkthrough, tester download and checksum verification, isolated playtest and rollback. Show exact property changes, scope, coverage and artifact eligibility in concise PR summaries. Use only real evidence for dashboard badges. If shared rendering requires MCP changes, send a separate engine PR and wait for verified promotion before consuming it.

Port the approved starter workflow to the example in a separate PR. Record simulated testing and the actual human walkthrough separately. Leave unobserved human steps pending.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run the affected repositories’ documented tests, Python discovery and applicable pinned integration checks. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

## Phase 5

**Engineering Lab collaboration trial** · [RC-19–23](ROADMAP_PROMPTS.md#phase-5)

```text
Deliver Phase 5 (RC-19–23) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-example-table.
Suggested branches in the same order: demo/lab-physics, demo/lab-lighting, demo/lab-script.
Read vpx-mcp/docs/ROADMAP.md Phase 5, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Read fixtures/engineering-lab/DEMO_BRANCHES.md and PLAYTEST.md. Confirm Phase 3 and 4 adoption. Record the approved base SHA, candidate hash and deployment identity. Prepare the manual playtest handoff. Do not launch the table or invent human results. Track launch, plunge, ball lifecycle, flippers, ramps, scoop, scoring, audio, lighting and reset. Keep sign-off pending if evidence is missing.

Use isolated worktrees for the three listed branches from the same exact main SHA. Open one narrowly scoped PR per branch and keep all three open. Make a supported physics adjustment, a GI-only adjustment and an original scoring change respectively. Specify expected before/after values and protected domains in each PR. Avoid unrelated edits or shared roadmap churn across the three diffs.

Verify the hosted project selection, scope, semantic delta, script origin, coverage, receipts and permitted artifact for each. Rehearse the combined candidate in a disposable integration workspace without merging the PRs. Compare the result against the union of approved changes. Test a competing scalar value, a missing reference, a wrong base and an asset optimization using disposable controls. Never commit deliberately broken project content to main.

Report three PR URLs, common SHA, candidate digests, conflicts, remaining manual checks and the integration result. Keep evidence updates separate from isolated demo diffs.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run the affected repositories’ documented tests, Python discovery and applicable pinned integration checks. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

## Phase 6

**Hosted release rehearsal and sign-off** · [RC-11–12 and RC-24](ROADMAP_PROMPTS.md#phase-6)

```text
Deliver Phase 6 (RC-11–12 and RC-24) of the VPX Community Pipeline Release Candidate.
GitHub owner: ajbergh. Repositories in order: vpx-example-table.
Suggested branches in the same order: feature/rc-release-rehearsal.
Read vpx-mcp/docs/ROADMAP.md Phase 6, the linked acceptance criteria, and the applicable AGENTS.md and CONTRIBUTING.md in each checkout. Fetch main, inspect local status, prior PRs and existing work. Preserve unrelated changes. Resume matching branches or branch from current main. Verify prerequisites and implement outstanding work without duplicating merged features.

Inspect the pinned reusable release workflow, .github/workflows/release.yml, fixtures/engineering-lab/release/table-release.json, CREDITS.md, DISTRIBUTION.md and PLAYTEST.md. Require an approved merged revision with non-null nested provenance. A Phase 3 dry run may test wiring. Only a post-RC-23 integrated revision qualifies for final sign-off.

Confirm the actual dispatch contract. Run an authorized hosted validation with publication explicitly disabled. Verify that the run cannot tag or publish. If permissions or evidence are missing, identify the exact blocker. Use the manifest version and avoid existing tags. Do not alter permissions. If fixes are necessary, use the listed branch and rerun only after the approved fix is merged.

Independently verify the downloaded dry-run package against the expected project, commit, tool bundle, player profile, source inventory, table digest, selected script, checksums, file allowlist, credits and rights. Verify release notes, known issues and rollback in a disposable directory. Test denial for stale approval, mismatched digest and unauthorized inputs. Reconcile rebuilt bytes with tester sign-off. A different artifact requires renewed review.

Record workflow URL, revision, manifest version, evidence and remaining uncertainty in a documentation PR. Keep RC-24 open until separate maintainer approval and publication evidence exist. Do not publish, tag, approve, or merge.

Use generated or explicitly authorized inputs only. Keep private content and absolute machine paths out of reports. Never run table scripts, weaken safety checks, change global settings, merge or publish. Run the affected repositories’ documented tests, Python discovery and applicable pinned integration checks. Lint changed workflows. Update applicable roadmap evidence without claiming unobserved results. Push focused commits, open or update scoped PRs, inspect CI and fix in-scope failures. Report commits, PR and run URLs, observed results, skipped checks and the next dependency. Do not create empty PRs.
```

