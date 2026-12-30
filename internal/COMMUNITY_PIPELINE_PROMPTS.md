# Codex prompts for the Community Pipeline Public Preview

> **Historical preview plan.** For current work use the [release candidate roadmap](ROADMAP.md) and [phase prompts](ROADMAP_PROMPTS.md).

[Delivery order, branch map and acceptance evidence](COMMUNITY_PIPELINE.md) · [GT backlog](GITHUB_PIPELINE.md)

Paste one block into Codex in the named checkout. Each block is self-contained. Use the reviewed planning branch if the roadmap has not landed on main yet. Check prerequisites against current GitHub state. An implementation PR can require multiple commits. Keep evidence and authorization decisions separate from automated checks.

## P1

**vpx-vpx-mcp** · `feature/headless-table-review` · GT-02–03, GT-15, GT-18–19, CI-14

```text
Work in https://github.com/ajbergh/vpx-mcp. Deliver P1 (GT-02–03, GT-15, GT-18–19, CI-14) on feature/headless-table-review.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Trace tests/compatibility_pipeline.py, tests/project_pipeline_smoke.py, src/main.rs, src/server.rs, src/project.rs, src/editor_review.rs, src/coverage_diff.rs, src/compatibility_finding_diff.rs and schemas/. Inspect the companion scripts/pipeline.py receipt.

Extract production Rust orchestration shared by MCP and a headless table-review command. Provide build/check entry points for one project and compare two clean roots with explicit target, JSON and Markdown destinations. Do not hardcode example paths, revisions, table names or synthetic findings. Retain the pinned regression rehearsal separately.

Specify canonical receipt and review schemas plus golden vectors. Distinguish both legacy v1 producers and reject ambiguous, stale and altered records. Verify source, manifest, revision, tool, output and effective-script identities separately. Include native setting_changes from the vpx_compare_native implementation alongside coverage, paginated objects, fields, assets, dependencies and effective scripts. Distinguish scope drift, unknowns and truncated evidence. Report stable policy outcomes and exit codes. Never classify a finding as resolved after losing coverage.

Prove friction 0.075 to 0.120 renders as +60% with unrounded JSON values, even with zero new compatibility findings. Test identical source with distinct binary hashes, zero baseline, missing build, malformed input, sidecar-only drift, wrong producer, pagination and partial coverage. Supply a reproducible CLI example and safe sample summary.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P2

**vpx-vpx-mcp** · `feature/reusable-table-ci` · GT-16–20, CI-14

```text
Work in https://github.com/ajbergh/vpx-mcp. Deliver P2 (GT-16–20, CI-14) on feature/reusable-table-ci.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P1 is merged and a verifiable engine build exists. Inspect .github/workflows/ci.yml, scripts/vpxtool-pin.json and tests/compatibility_pipeline.py. Add .github/workflows/vpx-table-ci.yml using workflow_call. Preserve engine CI and the fixed-pair rehearsal; VPXTool is embedded in the engine binary.

Define a small typed caller contract for project path, player profile, policy and report outputs. Resolve actual pull_request base/head SHAs including forks. Identify the merge ref separately. Handle push and dispatch explicitly. Reject missing or substituted revisions. Rebuild both clean trees using the same trusted P1 binary and rules. Verify engine and VPXTool against trusted external pins. Pin actions by full SHA. Never run actions, hooks, dependency installers or scripts from table checkouts. Use ephemeral runners, contents: read, no secrets and no persisted credentials. Prevent PR changes from authorizing artifacts or weakening required checks. Document required repository protection outside YAML.

Render a sanitized job summary and JSON. Deny candidate upload by default. When trusted policy permits, attach the documented short-lived candidate package with hashes. Test missing pins, bad digests, missing base, fork policy, stale source, blocked publication and a positive generated fixture. Run actionlint and verify job behavior on GitHub where available. Document the immutable caller pin needed by P3.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P3

**vpx-vpx-table-template** · `feature/community-starter` · GT-08–13

```text
Work in https://github.com/ajbergh/vpx-table-template. Deliver P3 (GT-08–13) on feature/community-starter.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P2 is merged. Read the pinned workflow contract and inspect .github/workflows/validate.yml, scripts/pipeline.py, vpx-project.toml, .gitattributes and .gitignore. Adopt the reusable workflow by verified full commit SHA. Do not copy engine logic or trust project-provided binaries.

Provide one Windows prerequisite/setup command and thin local build and validation wrappers using the same verified engine as CI. Handle a new checkout with no src/table, first extraction, refusal of an existing destination, a populated checkout and stale build detection. Preserve legacy receipt handling explicitly. Separate generated bootstrap smoke from a required real project build.

Document GitHub Desktop cloning, branch and PR steps, optional AI use, CODEOWNERS, LFS and missing payloads, credits, distribution policy and rollback. Check template designation and required check settings if accessible. Record any administrator work without changing permissions. Test in a fresh Windows copy and lint workflows. Provide the exact template and engine pins for P4.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P4

**vpx-vpx-example-table** · `feature/reference-pipeline` · GT-14, GT-17–20, CI-23

```text
Work in https://github.com/ajbergh/vpx-example-table. Deliver P4 (GT-14, GT-17–20, CI-23) on feature/reference-pipeline.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisites: P2 and P3 merged. Inspect the existing 1072 source, vpx-project.toml, scripts/pipeline.py and .github/workflows/validate.yml. Adopt reviewed starter changes and the pinned reusable workflow. Retain the blank 1072 baseline and the 0.075 friction control. Add a separate generated 1080 fixture with reproducible creation instructions, no commercial content and explicit target profile.

Exercise both clean builds, verified receipts, deployment identity, sanitized comparisons and allowed test artifacts. Include automated negative cases for invalid game data, stale source, wrong base, unknown coverage and changed sidecar. Preserve the original fixture for P4a. Do not mix a persistent physics edit into this tooling PR. Record actual hosted run URLs and exact revisions, distinguish static from manual evidence and document how a second tester obtains the candidate.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P4a

**vpx-vpx-example-table** · `demo/friction-review` · GT-17–20, CI-23

```text
Work in https://github.com/ajbergh/vpx-example-table. Deliver P4a (GT-17–20, CI-23) on demo/friction-review.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Start only after P4 is merged. Confirm the tracked 1072 fixture still has friction 0.075. Change only that numeric value to 0.120 in src/table/gamedata.json. Preserve formatting, line endings and all other bytes. Do not edit workflows, scripts, reports or roadmap files. Put the test narrative in the PR body.

Verify the Git diff is exactly one source line. Run the supported clean local review, then open the real PR and inspect the hosted report. Require correct base/head SHAs, independent receipts, explicit friction 0.075 to 0.120 (+60%), physics scope, compatibility deltas and coverage gaps. Check the authorized candidate checksum if available. Record the job URL, result and any missing evidence. If the workflow fails, report the responsible upstream change separately. Do not alter the demonstration to force a pass.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P5

**vpx-vpx-mcp** · `feature/reviewed-editor-import` · GT-22–27, CI-03–04, CI-24

```text
Work in https://github.com/ajbergh/vpx-mcp. Deliver P5 (GT-22–27, CI-03–04, CI-24) on feature/reviewed-editor-import.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P1. Inspect src/editor_review.rs, src/changeset.rs, src/merge_analysis.rs, project staging, typed edit plans and transaction recovery. Preserve existing review APIs. Implement a fingerprinted disposable editor working copy, separate saved input, scope classification, selective approval, portable export for supported operations and independent candidate verification. Expose shared services through the client and headless interfaces required by the starter.

Revalidate the base and effective script before application. Present unknown records, sidecar shadowing and unsupported selections. Never silently drop native differences or broaden write permission. Publish only reviewed changes to a fresh destination. Preserve no-clobber behavior, cancellation, backups and recovery.

Use generated fixtures to simulate a lighting-only save containing unintended friction changes. Prove the rebuilt candidate retains intended lighting, original physics and unrelated content. Test rename ambiguity, stale approval, unsupported fields, replay, cancellation, rollback and verified normalization. Provide wrapper contracts for P5a. Do not launch VPX during automated tests.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P5a

**vpx-vpx-table-template** · `feature/editor-workflow` · GT-09–12, GT-22–27

```text
Work in https://github.com/ajbergh/vpx-table-template. Deliver P5a (GT-09–12, GT-22–27) on feature/editor-workflow.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P5 merged with a verified engine build. Pin it and add thin PowerShell commands for setup, edit, import-changes and validate, matching the actual CLI. Prepare the working copy outside tracked source. Tell the user where to open it manually. Never launch VPX automatically or replace existing work.

Document a GitHub Desktop walkthrough from clean checkout to reviewed PR. Show explicit approval, excluded changes, unresolved drift, safe retry and recovery. Test with a disposable generated fixture containing approved GI edits and accidental physics changes. Confirm no original files were overwritten and the proposed Git diff contains only reviewed source changes. Add a regression for cancellation and changed base. Include an adoption diff for the example repo in the PR description.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P6

**vpx-vpx-mcp** · `feature/table-release-workflow` · GT-20–21, GT-33

```text
Work in https://github.com/ajbergh/vpx-mcp. Deliver P6 (GT-20–21, GT-33) on feature/table-release-workflow.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisites: P2 and P4a evidence. Inspect the existing engine release workflow and keep it separate. Add reusable table release automation with a dry-run default and versioned release manifest. Build from a verified approved merged revision in a clean environment. Bind version, commit, input and output hashes, toolchain, rules, effective script, credits, rights, dependencies, compatibility, manual evidence and known limitations. Package only allowlisted authorized files. Generate checksums and verify the extracted package.

Keep validation read-only. Require independent approval for publication scoped to the exact artifact. Handle changed rebuild hashes through fresh review or proven equivalence. Refuse unmerged inputs, reused tags, missing rights, stale sign-off and tampering. Document recovery and rollback. Test success and denial with generated fixtures, actionlint and a dry-run package. Do not create tags, publish releases or change repository permissions.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P6a

**vpx-vpx-table-template** · `feature/table-release-policy` · GT-20–21, GT-33–34

```text
Work in https://github.com/ajbergh/vpx-table-template. Deliver P6a (GT-20–21, GT-33–34) on feature/table-release-policy.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P6 merged. Add a pinned opt-in caller for the table release workflow, example rights and dependency declarations, credit and release note templates, digest-bound tester sign-off and rollback instructions. Keep distribution disabled by default. A fork or PR-controlled setting cannot grant publication access.

Exercise a generated dry run. Verify the package file list, checksum file, player target, candidate digest and build and deployment records. Test missing authorization, private dependencies, mismatched approval and duplicate versions. Document where GitHub environment protections and release privileges must be configured. Run actionlint. Do not change settings, create a release or publish table data.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

## P7

**vpx-vpx-example-table** · `feature/engineering-lab` · GT-14, GT-28–34, CI-23

```text
Work in https://github.com/ajbergh/vpx-example-table. Deliver P7 (GT-14, GT-28–34, CI-23) on feature/engineering-lab.
Read applicable AGENTS.md, CONTRIBUTING.md and the current roadmap. Fetch main and inspect existing work before editing. Preserve uncommitted user changes. Resume the matching branch or create it from current main. Read https://github.com/ajbergh/vpx-mcp/blob/main/docs/COMMUNITY_PIPELINE.md and the linked GT backlog and verify prerequisites. If a required dependency is unavailable, report it precisely rather than inventing a pin.

Prerequisite: P4. Integrate P5a and P6a only after their reviewed versions are available. Preserve the minimal 1072 baseline and isolated 1080 fixture. Establish a separate original Engineering Lab fixture with a clear source and rights inventory. Use original geometry, basic scoring and simple generated sounds. No commercial game, copied assets or ROM dependencies.

Scope the first PR to a buildable original playfield and verifiable fixture baseline. Target two flippers, bumpers, slingshots, ramps, kickers, targets, spinner, gates, GI, inserts and flashers as supported. Track unfinished elements explicitly. Provide a manual gameplay checklist for launch, drain, scoring and controls. Do not claim playability until tested.

Document the next isolated demonstration branches for physics, lighting, script, intentional conflict, missing reference, asset optimization and combined release rehearsal. Pin one common base, specify expected findings, negative outcomes and manual sign-off. Use generated tests for failures, never merge deliberately broken fixtures into production source. Keep publication disabled.

Use generated or authorized inputs only. Never execute table scripts, commit personal data or publish a release. Run relevant local checks and workflow tests. Update affected docs and local roadmap evidence. Implement and test the changes, push focused commits and open or update one PR against main. Inspect CI, fix in-scope failures and report the PR URL, commits, tests actually run, skipped checks and remaining gaps. Do not merge.
```

