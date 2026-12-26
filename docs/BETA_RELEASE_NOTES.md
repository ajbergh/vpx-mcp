# VPX MCP — Public Beta 3 (0.2.0-beta.1)

VPX MCP is a local Model Context Protocol server for Visual Pinball X. Connect Codex, VS Code or Claude Desktop to inspect trusted tables, diagnose static issues and preview reviewed changes. This beta rolls up every change since the published `0.1.0-beta.1`; the intermediate `0.1.0-beta.2` version was superseded before publication.

## Highlights

- 145 tools: 135 read-only and ten write-capable tools with independent write gates.
- Embedded Visual Pinball 10.9 reference (`vpx_read_vpinball_reference`), derived from the upstream `vpinball/vpinball` docs: physics profiles and values, nudging and plunger input, lights and HDR, stereo/VR/mobile, scripting and the VPM core scripts, the script API surface, the VPZ pack format and the 10.9 release digest.
- Player support policy anchored on Visual Pinball 10.9 build 7328 or newer, with `controller.vbs` resolved from the player's scripts folder.
- From-scratch authoring command line: typed machine designs compiled into fresh 1072/1080 tables with ownership manifests, layout clearance checks, allowlisted repair, hardware manifest checks, pinned VPW catalog placement, headless Blender asset jobs, PhotoCraft photo recipes and CinemaGI baked-light plans.
- Native static inspection, script and reference diagnostics, mesh complexity and consistency auditing; reviewed geometry, materials, collections, media, OBJ and restricted glTF/GLB authoring.
- Dependency-aware sequential changes, verified backups and recovery; versioned project workflows, portable change sets, conservative contribution merges, explicit-reference planar alignment and center-anchor transforms.
- Documentation: a guided tutorial, task prompts with limits, requirements, companion MCPs, CLI and environment reference, troubleshooting, FAQ, glossary and a rebuilt documentation index, plus a redesigned landing page and SVG banner.

## Installation

Download the Windows x64 archive `vpx-mcp-0.2.0-beta.1-windows-x64.zip`, compare SHA-256 against SHA256SUMS.txt, and extract. Read docs/BETA_INSTALL.md in the archive. The executable includes the vendored VPXTool 0.40.6 build. This beta currently provides a Windows x64 package only; Linux and macOS are not currently covered by CI or packaged releases. The package is unsigned. The currently published prerelease is `0.1.0-beta.1` until this version is tagged.

## Important limitations

This is a developer prerelease. Source writes are experimental and disabled by default. Use trusted copies, explicit review and independent backups. No gameplay or universal real-table compatibility certification. No automatic execution of VPX or table scripts. Unsupported records and unresolved dependencies can be refused. Static checks are not a security sandbox. Linux/macOS CI and package validation remain deferred; the 1.0 representative-table and client compatibility gates are still open.

See SECURITY.md and the included docs for boundaries and recovery. Report sanitized bugs via GitHub Issues; never upload restricted VPX tables, ROMs, assets, credentials or private reports.
