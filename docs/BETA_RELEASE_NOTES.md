# VPX MCP — Public Beta 1

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes.

## Highlights

- 129 tools: 122 read-only and seven write-capable tools with independent write gates.
- 217 supported numeric, typed and reference object fields; 17 creatable object types.
- Native static inspection, script and reference diagnostics, mesh complexity and consistency auditing.
- Reviewed geometry, materials, collections, media, OBJ and restricted glTF/GLB authoring.
- Dependency-aware sequential changes, verified backups and recovery.
- Versioned project workflows, portable change sets, conservative contribution merges, explicit-reference planar alignment, reviewed primitive/hit-target center translation and planar reflection for supported shapes.
- Read-only asset duplicate/orphan, static physics and timer event-candidate audits; VPX 10.8 desktop lighting analysis with unvalidated within-table median proposals; exact screenshot metrics with matching metadata; setup preview and table-project starter.

## Installation

Download the Windows x64 archive, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. A compatible VPXTool executable is a separate prerequisite (pinned tested revision documented). This beta currently provides a Windows x64 package only; Linux and macOS are not currently covered by CI or packaged releases. The package is unsigned.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox. Linux/macOS CI and package validation remain deferred; the 1.0 representative-table and client compatibility gates are still open.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
