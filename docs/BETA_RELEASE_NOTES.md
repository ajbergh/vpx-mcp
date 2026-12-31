# VPX MCP — Public Beta 6 (0.3.0-beta.2)

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes. This beta rolls up every change since the published `0.3.0-beta.1`.

## Highlights

- **164 MCP tools (153 read-only, eleven write-capable).**
- **VPX Studio multi-agent workflow (MA-01–MA-10, PRs #149–#158, ledger #160):**
  - Generated practice-table baseline, versioned workspace snapshots, durable leases/fencing/submissions, deterministic component assembly and atomic candidate publication.
  - Five-role specialist pilot with conflict recovery and a consolidated completion ledger (`internal/studio/COMPLETION.md`).
  - Synthetic visual registration, original playfield texture embedding, insert/GI masks, landmark checks and geometry-aware bake invalidation (`--studio visual-check`).
  - Candidate/script-bound practice runtime receipts with planned-input exclusion, observation ordering and separate synthetic, injected and replay labels (`--studio runtime-check`).
  - Bounded targeted repair over a durable ledger with disposable staged builds, rollback, best-candidate retention and fail-closed restart (`--studio repair`).
  - Read-only `vpx_project_studio` MCP status, snapshot/task paging and proposal validation under `VPX_PROJECTS_ROOT`.
  - Paired 1/2/4-worker benchmark planner and fail-closed timing-claim validation (`scripts/studio_benchmark.py`).
  - Live visual captures, opted-in player evidence and real comparative worker trials remain pending operator gates.
- **White-wood 0.2 functional follow-ups (WF-01–WF-11):** capture framing/timing/output paths, static geometry preflight and spatial queries (`vpx_query_nearby_objects`, `vpx_report_collisions`), expanded VBScript compile preflight, deterministic player-session observations/assertions/background mode/NVRAM fixtures and the isolated `--runtime-pool`.
- **White-wood OI review follow-ups (OI-01–OI-41):** stricter capture output path/atomic-write controls, geometry containment and Z-overlap handling, structured verify/dispatch help and exit codes, script-lint/assemble hardening, runtime observation/NVRAM/background fixes and pool/path confinement.
- **White-wood build follow-ups (WW-01–WW-14):** headless capture discovery, environment-aware capabilities/concurrency, embedded table-command polish, extracted-tree validation and reviewed bulk assembly (`vpx_apply_assemble_tree`), structured MCP results with automatic lint, expanded script lint, structured game-item listing and round-trip reporting, player-session sidecar/diagnostic hooks.
- **Next-update report fixes (NU-01–NU-14):** paged script reading/export, player-session reliability diagnostics, consistent table-path resolution, external controller profiles/device inventories, class-aware script lint with baselines and sidecar-safety/documentation updates.
- **CI workflow (PR #159):** parallel companion-engine build and artifact handoff to the rehearsal job, plus main-push deduplication when a matching PR run passed.

## Installation

Download the Windows x64 archive `vpx-mcp-0.3.0-beta.2-windows-x64.zip`, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. The executable includes the vendored VPXTool 0.40.6 build. This beta currently provides a Windows x64 package only; Linux and macOS are not currently covered by CI or packaged releases. The package is unsigned.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox. The autonomous-build roadmap is partially delivered: runtime player execution, runtime-driven repair/orchestration, donor/parts integration, connected-lane graph, full trough/lock/multi-ball lifecycle, cross-module event-owner audit and the manual-driven pilots remain open or blocked on external inputs; see docs/ROADMAP-STATUS.md. VPX Studio supplies synthetic/static or staged engineering evidence only; real player receipts, rendered visual captures and paired benchmark trials remain pending. Linux/macOS CI and package validation remain deferred; the 1.0 representative-table and client compatibility gates are still open.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
