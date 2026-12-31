# VPX Studio multi-agent engineering roadmap

[Autonomous Codex prompts](MULTI_AGENT_PROMPTS.md) · [Engineering roadmap](ROADMAP.md) · [Field reports](NEXT_UPDATE_ROADMAP.md) · [Development guide](DEVELOPMENT.md)

Proposed track, 30 December 2026. Baseline [5d1d4d7](https://github.com/ajbergh/vpx-mcp/commit/5d1d4d7b0bb7f4f3d0589de67aa381fa8e0dd6fd) includes the white-wood follow-ups through #148. All MA phases start open. This plan supplements the existing release and field-report work. VPX Studio is a working name for the workflow within this repository.

## First outcome

Give Codex an original practice table with two flippers, one ramp feeding a return lane, three illuminated inserts, a simple playfield texture and two GI zones. Ask it to build the table, show what passed, change the ramp entrance and rebuild only affected work. Compare the result with a single-agent build of the same brief. Measure time to an accepted candidate, including integration, retries and human corrections.

Use generated assets for CI. A second, local profile may use an operator-supplied VPW Example & Resource Table with compatible nFozzy and Fleep modules. Inventory dependencies, pin local digests, preserve existing module ownership and report missing resources. Keep private assets, tables, ROMs, local paths and captures out of Git. No external service or real player is required for the portable fixture.

## Architecture and ownership

The host spawns specialists and controls model choice, parallelism and cost. Rust owns the project contract, validation, deterministic integration and receipts. Start with Codex and the existing [CLI](../docs/CLI_REFERENCE.md). Expose stable operations via typed MCP adapters after proving the workflow. Keep AI provider credentials and scheduling outside the MCP server. A separate orchestrator is optional after measurement.

| Role | Owns | Depends on or hands off |
| --- | --- | --- |
| Director and layout lead | Brief, calibrated coordinates, stable IDs, reserved areas, shared symbols and integration | Only writer of the assembled design, script and candidate |
| Ramp engineer | Centerline, width, heights, walls, guides and return | Publishes clearance envelope and shot endpoints |
| Physics and flipper engineer | Pivot, sweep, stops, rubbers, physics settings | Publishes swept areas and expected input response |
| Artwork artist | Original texture, registration marks and masks | Uses layout anchors and approved insert outlines |
| Insert engineer | Outlines, lamp IDs, colors and illumination states | Shares a single anchor map with artwork and script |
| GI and mesh specialists | Zones, materials, meshes and optional bake recipe | Preview early, finalize after geometry and texture digests settle |
| Mechanisms, script and sound specialists | Separate device definitions, event modules and sound bindings | Consume the symbol registry and report collisions |
| Independent QA | Scenarios, measurements, visual comparisons and findings | Reads immutable candidates, routes defects to component owners |

A role is a task profile with inputs, writable paths, allowed operations, outputs, checks and a stop condition. Multiple roles can share a worker slot. Never let specialists edit a shared VPX binary. A host without isolated worktrees can use distinct directories and a single integration writer.

### Proposed data flow

1. Freeze a revision containing units, origin, orientation, scale, bounds, coordinate transform, source provenance and reserved identifiers. Use the existing typed design wherever it represents the data.
2. Each task receives a base revision and digests for its actual inputs. Return a bounded proposal containing schema version, task and attempt IDs, owner, read dependencies, owned IDs, changes, asset digests, checks and unresolved assumptions. Use rooted relative paths.
3. Validate proposals in staging. Reject unauthorized writes, ambiguous IDs, conflicting references and changed inputs. Revalidate disjoint changes against the latest revision. A lease alone never authorizes a stale submission.
4. The Director publishes one revision atomically after validation. Compile into a fresh run root. Record normalized design, candidate and tool digests separately. Preserve the previous good revision on failure.
5. QA ties every finding to a candidate digest, scenario, expected and observed values, evidence class and owner. Invalidate dependent results when inputs change. Retain the build history locally.

Example: moving a ramp entrance invalidates its mesh, clearance checks, affected shadows and shot tests. It invalidates artwork only if an anchor or mask it reads changes. A collision with a flipper sweep blocks integration and goes to the layout lead. Neither specialist silently moves the other component.

## Delivery order

| Phase | Requires | Deliverable |
| --- | --- | --- |
| MA-01 | None | Reproducible baseline and role contracts |
| MA-02 | 01 | Versioned project snapshot |
| MA-03 | 02 | Concurrent task ownership and safe submission |
| MA-04 | 02 | Deterministic component assembly |
| MA-05 | 03, 04 | Parallel white-wood pilot |
| MA-06 | 05 | Artwork, inserts, GI and visual QA |
| MA-07 | 05 | Flipper and shot test evidence |
| MA-08 | 06, 07 | Bounded repair loop |
| MA-09 | 08 | MCP integration and operator workflow |
| MA-10 | 09 | Comparative benchmark and rollout decision |

Develop 03 and 04 concurrently, then 06 and 07 concurrently. Merge each pair separately and rerun integration after the first lands. Prototype interface fixtures early. Defer final rendering and real player tests until their inputs stabilize.

## MA-01 — Establish the experiment

Inventory implemented commands, schemas, trust boundaries and white-wood regressions against current main. Map gaps to issues or tests. Define role cards, the fixture brief, expected object IDs, numeric tolerances and the single-agent procedure before optimizing. Record host, hardware, tool versions, model, cache policy, time budget and manual interventions.

**Exit** — A fresh checkout can run the generated baseline or reproduce a specific missing capability with a failing-case regression fixture. Distinguish baseline gaps from an accepted playable build. Freeze the benchmark criteria.

## MA-02 — Define the workspace

Add a versioned project manifest referencing layout, components, assets, scenarios and local run roots. Reuse machine design and ownership types. Separate immutable inputs, per-attempt staging and published revisions. Define canonical ordering and how unsupported versions fail.

**Exit** — Round-trip the fixture twice with identical normalized digests. Reject escapes, unsafe links, case-folded duplicate names on Windows, missing assets, non-finite geometry and incompatible versions without partial output.

## MA-03 — Coordinate concurrent changes

Implement a dependency graph and durable task journal. Transition ready tasks through claimed, submitted, validated and integrated states. Provide blocked, rejected and expired outcomes. Use atomic claims, expiring leases, fencing tokens and idempotent submission IDs. Bound retries and reject dependency cycles.

**Exit** — Race two workers for the same component, expire the winner, reclaim it and reject the old token. Replay a submission without duplicating changes. Restart after interruption. Demonstrate disjoint work survives and changed dependencies trigger targeted reassignment.

## MA-04 — Assemble one candidate

Merge proposals in stable order into the typed machine design. Resolve names, asset references, event hooks, collections and script modules. Run applicable layout, shot, assembly and container checks at their supported stages. Preserve unknown or unsupported results explicitly. Reuse design compilation and build receipts.

**Exit** — Shuffled submissions yield equivalent normalized designs and inventories. Explain binary variance separately. Inject duplicate handlers, missing references, an impossible clearance and a failed compile. Each must preserve the prior good build and identify the offending components.

## MA-05 — Run the first specialist team

Use a Director and five roles spanning ramps, physics, inserts, GI and independent QA. Start with geometry and lighting placeholders on the generated fixture. In parallel, QA prepares the attack cases for stale input and overlapping geometry. Queue scarce slots. Record task start and end times and distinguish real agent execution from simulated CI workers.

**Exit** — Demonstrate overlapping work by at least two specialists, an integrated static candidate and a deliberate ramp-versus-flipper conflict resolved by an explicit layout revision. Show that an unrelated insert proposal survives. Produce a repeatable host runbook.

## MA-06 — Complete the visual pass

Run artwork, insert and GI specialists from the same registration map. Use original generated textures. Add optional Blender, PhotoCraft and CinemaGI adapters only where existing commands leave gaps. Lock camera, viewport, exposure and light state for comparisons. Compare landmarks and light masks separately from global image differences.

**Exit** — Detect a deliberately shifted insert and a missing GI zone against independent expectations, localize each finding and pass the corrected fixture. Record when only synthetic imagery was tested. Show that geometry changes invalidate stale bakes.

## MA-07 — Test flippers and shots

Use the opt-in local player-session CLI and existing runtime receipts. Keep real player execution outside MCP and hosted CI. Serialize access to a shared desktop. Record player version, test inputs, starting conditions, timing, observed flipper motion, ball paths and outcomes where available. Introduce missing observations through explicit local instrumentation on disposable copies.

**Exit** — CI covers absent observations, timeouts, input without motion, a missed return and a passing trace. Require independent observations for both flippers and ramp traversal before claiming real gameplay. Keep stub, injected diagnostic and verified player evidence distinct. Missing hardware leaves the live gate pending.

## MA-08 — Repair and retest

Route findings to the owning role. Reuse repair plans where supported. Rebuild the affected dependency closure, then run the full regression suite before promotion. Default to three attempts per finding and stop after two consecutive attempts without improvement. Limit wall time and resource consumption per run. Escalate shared layout changes to the Director.

**Exit** — Seed a correctable defect and an unsatisfiable constraint. Demonstrate targeted repair, regression rollback, bounded termination and safe restart. Preserve the best passing candidate and all unresolved findings.

## MA-09 — Stabilize the operator interface

Expose bounded project status, snapshot, task listing and proposal validation first. Add claim, submit and integration operations only through existing write controls where supported. Keep unsupported operations CLI-only. Update inventory, allowlists, docs, examples and protocol smoke coverage. Summarize outstanding dependencies, active owners and evidence in a status report.

**Exit** — Read-only mode cannot mutate state. Test stale approvals, outside-root access, oversized payloads and interrupted integration. A fresh operator can resume a project using documented commands without launching a player from MCP.

## MA-10 — Decide whether to scale

Compare one, two and four workers on the same frozen brief and change request. Run at least three paired trials per configuration, rotate order and hold environment and model policy constant. Report raw times, median elapsed time, spread, token or cost totals when available, retries, integration failures, manual minutes and quality gates. Count failed runs. Separate render and player queue time.

**Exit** — Publish a sanitized benchmark and recommendation. Proposed threshold for expanding concurrency is at least 1.5× median speedup with no lost quality gates or increased manual effort and within the declared budget. A negative result is valid. Keep the simpler configuration if gains disappear. Defer a standalone scheduler or dashboard until measured bottlenecks justify it.

## Completion record

The generated MA-01 fixture, reproducible procedure and frozen trial criteria are in the [baseline](studio/BASELINE.md), [capability inventory](studio/CAPABILITIES.md) and [experiment contract](studio/EXPERIMENT.md). The consolidated MA-06–MA-10 phase record is in the [Studio completion ledger](studio/COMPLETION.md).

For each phase record the PR, tested SHA, checks, evidence paths or sanitized summaries, limitations and remaining operator gates. Track engineering completion separately from live validation. Never promote a simulated pass to a playable-table claim. See the [companion prompts](MULTI_AGENT_PROMPTS.md) for execution and recovery.
