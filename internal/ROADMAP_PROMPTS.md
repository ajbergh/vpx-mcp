# Codex prompts for the next release-candidate cycle

[Current assessment and RC ledger](ROADMAP.md) · [Earlier prompts](ROADMAP_PROMPTS-PR24-36.md) · [Development guide](DEVELOPMENT.md)

Start with Phase 1. Paste one block into VS Code. For cross-repository phases open all three checkouts. After a prerequisite merges, resume the same block and recheck exact pins. If these docs are still under review, use the supplied phase text with the latest implementation on main.

## Phase 1

**Correct multi-project evidence and candidate identity** · [RC-03, RC-09, RC-16](ROADMAP.md)

```text
Deliver Phase 1 (RC-03, RC-09, RC-16) under GitHub owner ajbergh.
Repos in order: vpx-mcp.
Suggested branches: fix/rc-project-report-isolation.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Start with scripts/vpx_table_ci.py, tests/test_vpx_table_ci.py, the report schemas, src/table_review.rs and .github/workflows/vpx-table-ci.yml. Inspect the current equivalent of aggregate_project_reports and the candidate packaging path. Reproduce both findings in the roadmap with failing tests before editing production code.

1. Aggregate a ready root and incomplete Lab, then reverse input order. Preserve every input and per-project result including exit code. Make the overall verdict deterministic. Do not mutate the first project's nested policy. Independently compute documented totals for findings, modeled changes, scope drift, unknowns and truncation. Keep different target profiles distinct. Preserve single-project consumers or explicitly migrate versioned report readers.
2. Give root, Lab and 1080 different output hashes. Select the candidate only by the normalized configured project and exact verified head revision. Bind the correct digest, context, authorization, manifest, report and package. Make the workspace decision and project decision explicit. Preserve mandatory workspace failures. Never silently select the first project or a project outside the affected set.
3. Test Lab-only, shared, root-only, missing or duplicated target, stale revision, wrong digest, mixed profiles, reordered projects, removed or moved paths and traversal. Assert denial before output on all invalid cases. Keep fork, rights and policy checks intact.
4. Render a truthful Markdown summary with per-project outcomes and machine-readable evidence. Show an exact settings delta, no-change control and lost coverage. Keep raw private paths and script content out.

Run focused regression tests, full Python discovery, actionlint and affected integration smokes. For Rust changes also run formatting, locked checks, tests and release build. Document a hosted follow-up on the promoted caller. Do not claim a real upload from a synthetic test.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```

## Phase 2

**Prove complete package evidence without weakening policy** · [RC-04–06](ROADMAP.md)

```text
Deliver Phase 2 (RC-04–06) under GitHub owner ajbergh.
Repos in order: vpx-mcp.
Suggested branches: feature/rc-deployment-evidence.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Require the Phase 1 report contract. Inspect the actual pinned example caller, Rust script resolver, table_review policy, reusable workflow inputs, scripts/vpx_table_ci.py and scripts/vpx_table_release.py. Trace why the Windows 7328 source rehearsal reported incomplete effective-script coverage. Determine whether the release helper collects the same evidence. Keep static source analysis distinct from deployment readiness.

Use a real self-contained generated package layout with trusted, explicitly bounded application and preferences search roots. Model missing, unavailable and genuinely observed empty locations distinctly. Do not synthesize complete coverage by pointing the resolver at arbitrary empty directories. Verify selected script, origin, exact bytes, inventory, root policy and profile against the assembled package. Do not claim knowledge of an unobserved cabinet.

Run the actual CLI and workflow helper with one build in source, build, deployment and release contexts. Obtain review_ready for an eligible complete deployment. Prove source-only, stale sidecar, unresolved search, ambiguous script, missing root, truncated evidence, scope drift, new mandatory finding, unapproved release and fork cases cannot authorize a candidate. Report which requirements failed. Enforce structural failures in advisory mode. Preserve historical heuristic findings as advisory only when policy permits.

Add versioned fixtures, decision table, JSON and Markdown assertions. Run locked Rust checks and release smoke, Python discovery and actionlint. Provide the exact consumer inputs and test cases Phase 3 must exercise. Keep deployment approval separate from artifact permissions.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```

## Phase 3

**Promote a tested bundle and deliver the Lab candidate** · [RC-07–10, RC-17](ROADMAP.md)

```text
Deliver Phase 3 (RC-07–10, RC-17) under GitHub owner ajbergh.
Repos in order: vpx-mcp → vpx-table-template → vpx-example-table.
Suggested branches: feature/rc-candidate-promotion in each repo.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Read scripts/vpx-table-bundle.json, scripts/vpx-table-ci-pins.json, scripts/promote_table_bundle.py and both consumers' trusted-pipeline.json and workflows. Start from the current reviewed pin, not a guessed version. At the assessment, v3 used workflow 9c23e99 and engine 69af750. Verify whether newer changes are already promoted.

Require reviewed Phase 1 and 2 fixes. Build and validate an immutable successor bundle using a merged engine commit, verified embedded backend and lockfile, pinned workflows, rules, schemas and rollback reference. Keep engine and workflow revisions distinct. Test that promotion validates tracked content, refuses dirty or mismatched combinations and handles rollback across the external-to-embedded boundary. Add repeatable, reviewable downstream pin-update PR generation. Never self-approve.

Promote in order via separate PRs. Verify the template bootstrap AND a populated consumer. Only then pin the example to the merged template and workflows. Show Lab-only and shared change runs, preserving both control tables. Require an actual deployment-context report and independent authorization before upload. Verify fork, no-rights, missing scope, incomplete input and digest mismatch denials. Never change approval variables or substitute a source-only pass.

For authorized generated content, demonstrate a short-lived Lab package with VPX, permitted companions, reviews, deployment and build receipts, compatibility, PLAYTEST.md and checksums. Compare the downloaded VPX with the selected Lab digest. Supply the run and artifact link, expiry, checksum commands and recovery steps to an independent tester. Preserve a sanitized record. Leave RC-10 pending until a second person confirms their own verification. If a prerequisite PR awaits merge, finish the current repo's tests and prepare the exact handoff.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```

## Phase 4

**Complete P5a and reviewer-facing commands** · [RC-13–18](ROADMAP.md)

```text
Deliver Phase 4 (RC-13–18) under GitHub owner ajbergh.
Repos in order: vpx-table-template → vpx-example-table.
Suggested branches: feature/rc-editor-workflow in each repo.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Read the current bundle, scripts/setup.ps1, scripts/pipeline.py and pinned engine help. Inspect the MCP editor import and table review smokes. Reuse the native services. Confirm the exact embedded CLI is present before adding thin wrappers. Never install a separate VPXTool for an embedded bundle.

Offer a coherent Windows setup, build, edit preparation, import-changes, validate and one-command review flow. Support an explicit project path, root and Lab. Prepare a fingerprinted disposable working copy outside tracked source. Let a human open and save it separately in VPX Editor. Preview changes and allow explicit selection. Verify intended source diff, rejected changes, immutable baseline and independent rebuild.

Test with generated fixtures retaining GI changes while excluding friction drift. Include cancellation, stale approval, wrong base, accidental overwrite, unresolved records and VBS shadowing. Match the hosted project, profile, scope and result model. Keep evidence from different engine versions distinguishable. Run local regression tests, clean setup rehearsal and workflow lint.

Provide a fresh-clone GitHub Desktop walkthrough, checksum and recovery instructions, PR summaries and evidence-linked badges. Expose build, review, package, manual play and release states separately. Port reviewed wrappers to the example in a separate PR after merge. Keep the real author walkthrough open until someone records it. Identify any engine changes in a separate upstream PR.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```

## Phase 5

**Rehearse independent contributions and manual gameplay** · [RC-19–23](ROADMAP.md)

```text
Deliver Phase 5 (RC-19–23) under GitHub owner ajbergh.
Repos in order: vpx-example-table.
Suggested branches: demo/lab-physics, demo/lab-lighting, demo/lab-script.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Read fixtures/engineering-lab/DEMO_BRANCHES.md, PLAYTEST.md, the current manifest, rights and review policy. Verify Phase 3 candidate download evidence and the Phase 4 author workflow. Record the exact baseline commit, Lab digest, effective script and player profile. Prepare a human playtest covering startup, ball lifecycle, controls, ramp, drain, scoop, scoring, lighting, audio and reset. Do not execute table code or fabricate observations. Preserve explicit pending status for untested behavior.

Create or resume three independent worktrees from the same verified base. Make one scoped supported physics adjustment, one GI-only change and one original scoring change. Open three narrow PRs, keeping them open concurrently. Put test narrative in PR bodies so unrelated docs do not widen the Lab-only diffs. Never reuse the root friction demo as Lab proof.

For each PR, compare actual GitHub base/head receipts, changed fields, protected domains, inventory, unknowns, compatibility and candidate selection. Rehearse the union of approved edits in a disposable integration copy without merging PRs. Independently compare it with the intended union. Exercise a competing scalar value, missing reference, asset optimization, wrong base and shadowed script as negative or control cases. Do not commit broken fixtures into production source.

Return a comparison table with all three PR and workflow URLs, common SHA, candidate digests, manual results still needed and any discrepancy. Record durable sign-off separately after human review. No automatic approval or release.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```

## Phase 6

**Hosted dry run and release decision** · [RC-11–12, RC-24](ROADMAP.md)

```text
Deliver Phase 6 (RC-11–12, RC-24) under GitHub owner ajbergh.
Repos in order: vpx-example-table, with vpx-mcp only for separate upstream fixes.
Suggested branches: feature/rc-release-evidence.
Read applicable AGENTS.md, CONTRIBUTING.md, vpx-mcp/docs/ROADMAP.md and the relevant local roadmap. Fetch main, inspect open PRs and preserve local work. Verify prerequisites. Resume the matching branch or branch from current main. Implement remaining scope without duplicating merged work.

Read the exact pinned release workflow and scripts/vpx_table_release.py plus the example caller, release manifest, credits, rights, distribution, playtest and rollback documents. Verify the target is fixtures/engineering-lab at an approved merged SHA. Phase 3 is sufficient for plumbing tests. Require Phase 5 reviewed integration and manual evidence before final sign-off.

Inspect dispatch parameters and prove publication is disabled. Run an authorized hosted dry run only if permitted and the no-publication path is verified. Otherwise provide the exact missing prerequisite and test the safe local path. Do not alter repository permissions, authorize anything on behalf of a maintainer, create a tag or publish. Use the manifest version and confirm the intended tag is unused.

Download and independently check the dry-run archive, file allowlist, SHA256SUMS, credits, tool bundle, source tree, Git revision, deployment, effective scripts, dependencies, gameplay record and rights. Reconcile the exact candidate and final VPX digests. If rebuilt bytes differ, stop sign-off and request new evidence. Exercise stale approval, altered output, missing rights and reused-tag refusals in isolated tests. Restore the previous approved package into a separate directory to rehearse recovery.

Commit only sanitized evidence and runbook improvements. Separate any needed upstream fixes into their own PRs. Report run URL, expiry, verified digest, tested version, recovery result and open approvals. Leave RC-24 open until authorized publication and independent confirmation.

Use authorized generated fixtures, the verified bundle and clean workspaces. Never execute table scripts, commit private data, weaken required evidence, modify global settings, merge, tag or publish. Run appropriate repository checks. Update the relevant acceptance evidence without claiming human results. Push focused commits and open or update one PR per scoped change. Monitor checks and fix in-scope failures. Report tested SHAs, PRs, CI URLs, skipped steps, limitations and the next dependency.
```
