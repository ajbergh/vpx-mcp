# VPX MCP — Public Beta 4 (0.2.0-beta.2)

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes. This beta rolls up every change since the published `0.2.0-beta.1`.

## Highlights

- 159 tools: 149 read-only and ten write-capable tools with independent write gates.
- Emulator-system conversion workflow (R1–R4, C4, C6, C7, C9, C10): tolerant `GameData` residual reads, controller description, script device-symbol table, object index, image export, whole-script replacement from a file, script structure diff, device inventory/map planning and audit, controller profiles, conversion audit, labelled backups, conversion environment in `--doctor`, opt-in player session/log/window capture and receipt hand-off.
- Windows-dialect script lint (`vpx_audit_script_dialect`, `--script-lint`) with ten cited rules, including `script.core-vbs-collision` for `core.vbs`/`spike2.vbs`/`VPMKeys.vbs` declarations; VPW table-convention audit (`vpx_audit_table_conventions`, `--table-conventions`).
- Field-report follow-ups (FR-01–FR-16): player-log patterns/columns/session windows, graceful player close, NVRAM before/after digests, `postmessage` key delivery, sidecar-script warnings, `importvbs` readback, per-surface write-gate wording, `extract` default-directory warning, packaged CLI reference, plain-shell `--doctor` hint, script renumbering plan (`vpx_plan_script_renumber`, `--script-renumber plan`, `--script-edit plan|apply`), read-only CFB stream inventory (`vpx_list_streams`, `ls --streams`), `ls` layout wording and emulator facts in controller profiles. FR-17 (headless emulator probe) remains deferred.
- Deep-review fixes across player runtime, script lint, sidecar handling, stream-inventory response budgets, script renumbering, controller-profile audits, path confinement and documentation.
- Embedded Visual Pinball 10.9 reference (`vpx_read_vpinball_reference`), player support policy anchored on Visual Pinball 10.9 build 7328 or newer, from-scratch authoring command line, reviewed geometry/material/media/mesh authoring, dependency-aware sequential changes, verified backups and recovery, versioned project workflows and portable change sets, and the refreshed documentation set.

## Installation

Download the Windows x64 archive `vpx-mcp-0.2.0-beta.2-windows-x64.zip`, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. The executable includes the vendored VPXTool 0.40.6 build. This beta currently provides a Windows x64 package only; Linux and macOS are not currently covered by CI or packaged releases. The package is unsigned.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox. Linux/macOS CI and package validation remain deferred; the 1.0 representative-table and client compatibility gates are still open.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
