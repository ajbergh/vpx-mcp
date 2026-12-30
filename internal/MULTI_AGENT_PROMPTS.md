# VPX Studio autonomous Codex prompts

[Roadmap and phase gates](MULTI_AGENT_ROADMAP.md) · [Contribution rules](../CONTRIBUTING.md) · [Development and testing](DEVELOPMENT.md)

Run from an ajbergh/vpx-mcp checkout in a Codex host with subagents enabled. Paste the master prompt once for the full track. For a focused run, paste one phase prompt instead. Each prompt instructs the Director to read the shared execution contract below. These are implementation instructions for future sessions. Committing this document starts no background jobs.

## Master prompt

```text
Act as the VPX Studio engineering Director for ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and all of internal/MULTI_AGENT_PROMPTS.md. Apply the execution contract in that file. Implement MA-01 through MA-10 autonomously, starting at the first unmet gate. Do real engineering work, tests, commits and PRs. Do not stop after planning or after the first PR.

Spawn actual subagents now for the first ready phase using its role assignments below. Run independent assignments concurrently and give each worker a disjoint scope. As slots free up, launch the next ready work. After MA-02 overlap MA-03 with MA-04. After MA-05 overlap MA-06 with MA-07. Use one global worker pool across phases. You own integration, shared files, CI and progress tracking. Apply each phase prompt as a work order without its single-phase stopping rule.

Use focused branches and PRs. Squash-merge passing implementation PRs where authorized and permitted by repository rules. Refresh main, verify the result and continue. When a live-only gate is unavailable, record it accurately and continue all independent engineering. Stop only at verified completion or when no authorized useful work remains. Return a concise phase ledger, benchmark results, remaining live checks and exact resume instructions.
```

## Execution contract

1. **Reconcile first.** Read applicable AGENTS.md files, CONTRIBUTING.md, SECURITY.md, internal/DEVELOPMENT.md, the latest field reports and both multi-agent documents. Inspect Git status, upstream main, open PRs, merged changes, tests and current tool interfaces. Preserve unrelated work. Reuse existing functionality. A checkbox or prior agent summary alone is insufficient evidence.
2. **Allocate workers.** Start with three concurrent subagents or the lower available limit. Use actual host delegation. Keep one Director. No recursive spawning. Give workers a pinned base, explicit paths or isolated worktrees, exact deliverable and acceptance tests. Agree on interfaces first. Queue excess roles. When delegation is unavailable, implement safe tasks sequentially and label the run serial. Never count it as parallel evidence.
3. **Avoid collisions.** The Director owns shared registries, entry points, Cargo metadata, CI, documentation indexes, integration commits and GitHub operations. Workers return patches or isolated commits, tests and risks. Never run competing Git operations in a shared checkout. Use separate output roots and serialize desktop access. Preserve user changes and never commit local binaries, private assets, captures, credentials or run state.
4. **Work continuously.** While workers run, implement integration seams, review prior output or prepare tests. Use the existing Rust and CLI architecture. Avoid adding provider SDKs for the pilot. Respect rooted paths, bounded results, opt-in writes, approvals, backup and recovery rules. Keep player execution explicitly opt-in and local. Do not change security settings to pass a test.
5. **Verify.** Run focused tests during development and repository-required checks before merging. Follow current setup for pinned VPXTool. Baseline checks include cargo test --locked, cargo clippy --locked --all-targets, cargo build --release --locked, Python harness tests and release smoke per internal/DEVELOPMENT.md. Inspect the current workflow for additional gates. Have a worker independently review the integrated diff, especially stale writes and false evidence. Fix failures and rerun affected checks.
6. **Deliver.** Use one focused branch per phase such as studio/ma-03-coordination. Push reviewed commits, open or update the PR and monitor checks on its latest SHA. Resolve conflicts against current main and retest. Squash-merge only when authorized, required reviews and checks pass and no blocking findings remain. Never bypass branch protections or force-push main. If merge is blocked, keep the PR reviewable and advance independent work. No release or deployment.
7. **Checkpoint.** Put phase ID, base and tested SHAs, files, commands, outcomes, evidence class, gate status, blockers and next ready tasks in the PR body or local ignored handoff when offline. Mark engineering and live evidence separately. If the same blocker recurs twice, capture a minimal reproducer and switch to independent work. Never weaken acceptance criteria to finish.
8. **Finish.** For a single phase, stop at its verified boundary and report the next ready phase. For the full run, continue through all ready phases without routine approval pauses. Report actual elapsed time and worker use where observable. If no measured benchmark exists, say so.

## Worker dispatch template

```text
You are the {role} subagent for {phase} at {base SHA}. Read the roadmap phase and execution contract. Your writable scope is {paths or isolated worktree}. Inputs and agreed interface are {inputs}. Deliver {artifact} and prove {acceptance cases}. Implement and run focused tests now. Report conflicting assumptions to the Director without editing another worker's files. Do not delegate, push, merge, launch a player or modify shared registries. Return changed paths, patch or local commit, commands and results, unresolved risks and the exact integration step.
```

## Phase prompts

### MA-01 — Baseline and roles

```text
Implement MA-01 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Inventory current design, assembly, runtime and receipt support against #148 and later changes.
B. Build the original minimal practice fixture and single-agent procedure.
C. Write role cards, benchmark controls and expected outcomes.
Director: Reconcile the capability matrix with executable evidence. Freeze tolerances and a reproducible baseline before optimization. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-02 — Project snapshot

```text
Implement MA-02 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Define versioned manifest types and compatibility policy.
B. Implement rooted snapshot loading and canonical digests.
C. Build round-trip and hostile-path fixtures plus Windows name-collision tests.
Director: Wire the loader to the fixture. Verify stable normalized output and zero partial writes on rejection. Publish the frozen proposal interface for MA-03 and MA-04. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-03 — Task coordination

```text
Implement MA-03 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Implement dependency scheduling, cycle detection and blocked reasons.
B. Implement atomic leases, fencing and idempotent submission storage.
C. Build concurrent race, interruption, stale token and replay tests.
Director: Prove exactly one owner wins and disjoint edits remain valid. Coordinate with MA-04 through the frozen interface only. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-04 — Candidate assembly

```text
Implement MA-04 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Implement stable component reduction and reference checks.
B. Adapt existing design compilation and build receipts to fresh run roots.
C. Add permutation, duplicate event, clearance and failed-publish tests.
Director: Integrate against MA-02 fixture proposals first. Verify normalized equivalence and preservation of the previous good candidate. Rerun with real MA-03 submissions when available. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-05 — Parallel pilot

```text
Implement MA-05 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Build the ramp and publish the clearance envelope.
B. Build flippers and physics with the swept-area contract.
C. Prepare independent QA scenarios and a deliberate geometric collision.
Director: As slots open, spawn separate insert and GI specialists for the placeholder banks and zones. Integrate the five roles. Demonstrate overlap, reject the collision, issue a corrected layout revision and retain unaffected work. Record timestamps and candidate checks. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-06 — Visual production

```text
Implement MA-06 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Create original artwork and registration landmarks.
B. Implement insert masks, lamp bindings and lit versus unlit checks.
C. Implement two GI zones and geometry-aware bake invalidation.
Director: Spawn a fresh visual reviewer after integration. Detect the seeded shift and missing zone, repair both and rerun comparisons. Separate synthetic from player captures. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-07 — Runtime evidence

```text
Implement MA-07 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Build bounded local player scenarios for both flippers and ramp traversal.
B. Implement observation classification and receipt binding.
C. Add stub traces for motion, missed return, absent evidence and timeouts.
Director: Verify that sent keys alone cannot pass a test. Run real sessions only with existing explicit opt-in and suitable local resources. Record pending live gates and preserve diagnostic labels. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-08 — Repair loop

```text
Implement MA-08 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Implement finding ownership and dependency invalidation.
B. Implement attempt budgets, best-candidate retention and rollback.
C. Seed fixable and impossible cases plus restart and regression tests.
Director: Demonstrate targeted repair followed by full validation. Prove deterministic termination under both retry limits and recovery after interruption. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-09 — Operator interface

```text
Implement MA-09 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Implement typed read-only status and proposal inspection.
B. Audit and implement only supported guarded mutations behind existing controls.
C. Add protocol smoke, denial, payload and recovery cases.
Director: Register supported tools centrally. Update inventory, allowlists, docs and a clean-checkout runbook. Verify read-only behavior and that MCP cannot start the player. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

### MA-10 — Benchmark and decision

```text
Implement MA-10 in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and apply the execution contract in internal/MULTI_AGENT_PROMPTS.md. Verify prerequisites and spawn these subagents concurrently with separate scopes:
A. Prepare paired trial scheduling and sanitized timing collection.
B. Independently audit frozen quality gates and evidence parity.
C. Build the summary report and cost, queue and retry breakdown.
Director: Run the real one-, two- and four-worker trials as resources permit. Include the same ramp change in each. Publish raw sanitized measurements and apply the roadmap threshold. Identify incomplete configurations. Never substitute simulated workers for real speedup data. Complete the phase gate, tests, review, PR and checkpoint under the contract.
```

## Resume after interruption

```text
Resume the VPX Studio track in ajbergh/vpx-mcp. Read internal/MULTI_AGENT_ROADMAP.md and internal/MULTI_AGENT_PROMPTS.md. Apply the execution contract. Spawn one read-only subagent to reconcile merged and open PRs with phase gates and another to check test evidence and pending live validations. Inspect local worktrees and uncommitted changes yourself. Reconcile their findings against current main, preserve unfinished work, reclaim only demonstrably expired tasks and avoid duplicate PRs. Continue the master prompt at the earliest unmet gate. Run all independent ready work in parallel and report any remaining blockers with exact evidence.
```
