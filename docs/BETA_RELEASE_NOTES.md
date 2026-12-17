# VPX MCP — Public Beta 1

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes.

## Highlights

- 103 tools: 100 read-only and three opt-in write tools.
- 213 supported numeric, typed and reference object fields; 16 creatable object types.
- Native static inspection, script and reference diagnostics, mesh complexity and consistency auditing.
- Reviewed geometry, materials, collections, media, OBJ and restricted glTF/GLB authoring.
- Dependency-aware sequential changes, verified backups and recovery.

## Installation

Download the archive matching your operating system and CPU, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. A compatible VPXTool executable is a separate prerequisite (pinned tested revision documented). Windows x64, Linux x64, Apple Silicon macOS and Intel macOS archives are provided. Packages are unsigned and not notarized.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
