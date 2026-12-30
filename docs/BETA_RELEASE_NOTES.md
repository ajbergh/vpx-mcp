# VPX MCP — Public Beta 5 (0.3.0-beta.1)

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes. This beta rolls up every change since the published `0.2.0-beta.2`.

## Highlights

- **Autonomous design and whitewood compiler (PRs #112–#117, #120–#126, #129, #137, #139):** new typed device recipes for pop bumpers, spinners, flat/wire ramps, subways with exit kickers, slingshots, drop targets, rollovers, target banks, lane-change inserts, playfield lights, flashers, GI groups, troughs and rubber slingshots; rule-driven scoring/lighting colour defaults; state groups; `--design-plan` assembles validated design directories with landmark anchors; `--design-check` validates hardware/layout/mechanism/scenario sidecars; `--design-compile` compiles designs into 1072/1080 candidates with ownership manifests.
- **Manual evidence and input packs (PR #113):** `--manual-extract`, `--evidence-reconcile`, `--input-pack-check` and `--evidence-register` validate external-worker facts, cross-check sources and bind digest inputs.
- **Typed rules and design integration (PRs #120, #128, #130–#132, #135):** `--rules-compile` emits a deterministic typed rules module; `--design-compile --rules` appends it with conflict auditing; generated scripts wire `RulesInit`, matched-handler `RulesOnEvent` dispatch, `RulesNewBall`/`RulesBallServed`/`RulesBallDrained` hooks and an audited `RulesTimer`.
- **Controller binding codegen and validation (PRs #117, #133):** `--controller-codegen` emits switch/coil/lamp helper bindings; `--adapter-out` derives a controller-adapter manifest and validates it with synthetic mock replay.
- **Sanitized build receipts (PR #127):** `--build-receipt` normalizes and links input/design/candidate digests, stage results, runtime evidence and remaining unknowns.
- **Layout-gate improvements (PRs #116, #123, #134):** bounds checks for lights/flashers/troughs, migration of multi-target layouts, and structural adjacency filtering for connected walls and lane hardware.
- **Documentation and workflow (PRs #118, #119, #138, #140):** autonomous build roadmap/status ledgers and a doc-only PR merge policy with an auto-label workflow.

The MCP tool count remains 159 tools (149 read-only and ten write-capable); the new design, rules, evidence and controller commands are CLI surfaces.

## Installation

Download the Windows x64 archive `vpx-mcp-0.3.0-beta.1-windows-x64.zip`, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. The executable includes the vendored VPXTool 0.40.6 build. This beta currently provides a Windows x64 package only; Linux and macOS are not currently covered by CI or packaged releases. The package is unsigned.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox. The autonomous-build roadmap is partially delivered: runtime player execution, runtime-driven repair/orchestration, donor/parts integration, connected-lane graph, full trough/lock/multi-ball lifecycle, cross-module event-owner audit and the manual-driven pilots remain open or blocked on external inputs; see docs/ROADMAP-STATUS.md. Linux/macOS CI and package validation remain deferred; the 1.0 representative-table and client compatibility gates are still open.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
