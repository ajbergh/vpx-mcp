# Companion MCP servers and tools

VPX MCP is deliberately self-contained: it inspects, plans and reviews tables
by itself and never launches another program except where a specialised
workflow needs one. Other tools in the pinball and AI ecosystem — a photo
editor, Blender, an editor bridge, document and video helpers — can sit **beside
it in the same AI client** or **behind its command line**. This page explains
how they fit together, how to install them and what to watch out for.

Nothing described here is bundled, downloaded or started automatically by the
MCP server. Every companion keeps its own licence, its own installer and its
own trust boundary.

## How the pieces fit

| Companion | Stands alone as its own MCP server? | Does VPX MCP drive it? | Used for |
| --- | --- | --- | --- |
| [PhotoCraft](https://github.com/storytold/photocraft/blob/main/docs/mcp.md) | Yes (`photocraft-cli mcp`) | Yes, headless: `--photocraft-recipe` starts `photocraft-cli mcp --headless` itself | Headless photo editing of playfield masters and reference art, with a receipt |
| [Blender](https://www.blender.org/) | No (it is the renderer and modeler) | Yes, headless: `--blender-jobs` runs `blender --background --factory-startup --python job.py` | Generating plastic, wire and neutral-proxy meshes with validation and asset receipts |
| [`sandraschi/blender-mcp`](https://github.com/sandraschi/blender-mcp) | Yes (`blender-mcp-server`) | No — you use it in your client beside VPX MCP | Interactive scene inspection and previews while you design parts |
| [VPX Editor MCP](https://github.com/jsm174/vpx-editor#ai-assistants-mcp) | Yes (desktop editor bridge) | No | Editor-side edits, screenshots and boot tests on a disposable candidate |
| [Docling MCP](https://github.com/docling-project/docling-mcp) | Yes (or library) | No | Turning a table manual PDF into structured text for lamp/switch lists |
| [video-understanding-mcp](https://github.com/kwacky1/video-understanding-mcp) + [FFmpeg](https://ffmpeg.org/documentation.html) | Optional | No | Sampling gameplay video for look comparisons |

The two rows VPX MCP drives itself are the **only** external programs it starts,
and only when you invoke those command-line flags: `--photocraft-recipe` speaks
MCP to PhotoCraft as a client, `--blender-jobs` runs Blender scripts headlessly.

## Installing companions in your MCP client

Every stdio MCP server is added the same way as VPX MCP: give the client an
executable, arguments and its own environment block. The three client formats
already used by this repository are in [examples/](../examples/):

- **Codex** (`~/.codex/config.toml`): a `[mcp_servers.<name>]` table per server.
- **VS Code** (`.vscode/mcp.json`): a `"servers"` object.
- **Claude Desktop** (`claude_desktop_config.json`): an `"mcpServers"` object.

Multiple servers live side by side; each gets its own command and environment.
For VPX MCP itself, `python scripts/preview_setup.py --client codex|vscode
--server <exe> --tables-root <dir> [--config <file>] [--verify-server]` prints a
valid configuration without writing it.

General rules that keep a multi-server setup predictable:

1. **One executable per entry.** Point at the real executable, not a shell
   wrapper, so the client can restart and diagnose it.
2. **Give each server only the roots it needs.** PhotoCraft gets a read root
   and a fresh write root; Blender MCP needs no table access at all.
3. **Restart or reconnect the client** after changing a configuration.
4. **Keep the private stuff private.** Tables, ROMs, manuals, video frames and
   personal paths stay on your machine and out of reports and commits.

## PhotoCraft (headless photo editing)

PhotoCraft's CLI exposes an MCP server and a headless automation mode.
`--photocraft-recipe` uses the headless mode, so you do not have to configure
PhotoCraft in your client to use it; its own MCP server is there for
interactive work if you want it.

**Install (Windows, tested with 0.24.6):** the PhotoCraft releases ship
`photocraft-cli` for macOS and, on Windows, inside the portable bundle
`photocraft-<version>-windows-x64-portable.zip` (the bundle contains
`photocraft-cli.exe`). Verify the download against the release
`SHA256SUMS.txt` and extract `photocraft-cli.exe` (for example to
`%USERPROFILE%\.local\bin\photocraft-cli.exe`). From a PhotoCraft source
checkout: `cargo install --path apps/photocraft-cli --locked`.

**Pointing VPX MCP at it:** pass `--photocraft <exe>`, or set
`VPX_PHOTOCRAFT_EXE` (or `PHOTOCRAFT_CLI`) in the environment of the process
that runs `--photocraft-recipe`. A missing or unusable path is reported as
`missing_photocraft`.

**Run a recipe** (see [examples/photocraft/README.md](../examples/photocraft/README.md)):

```powershell
$env:VPX_PHOTOCRAFT_EXE = "$env:USERPROFILE\.local\bin\photocraft-cli.exe"
.\target\release\vpx-mcp.exe --photocraft-recipe `
  --request examples\photocraft\playfield-preview.json `
  --read-root D:\art\playfield-masters `
  --out-root "$env:TEMP\art\playfield-preview-1"
```

What it does: opens one master below the read root, checks every recipe command
against the engine's own catalogue **with the document open**, runs the batch,
exports one derived PNG/JPEG into a fresh write root, decodes and hashes it, and
hashes the master again (`input_unchanged`). The master is never written.

Using PhotoCraft interactively from your client is independent of VPX MCP: add
`photocraft-cli mcp` as its own server entry following PhotoCraft's MCP
documentation and give it your own roots.

## Blender

### Headless jobs (recommended for repeatable assets)

`--blender-jobs` needs only Blender itself. Pass `--blender <path>` or set
`VPX_BLENDER_EXE` (or `BLENDER_EXECUTABLE`). Three job kinds are built in:
`plastic_extrusion` (2D contour + thickness + optional UV scale), `wire_sweep`
(3D centreline + radius + sides) and `neutral_proxy` (a box standing in for an
optional visual). The coordinator writes a deterministic `job.py` into a fresh
run folder, runs Blender with `--background --factory-startup`, validates the
resulting mesh (budgets, bounds/origin expectations, winding by signed volume,
UV seams and degenerate texture triangles) and writes an asset receipt. Job
kinds, validation and measured results are in
[Development § Blender background jobs](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#blender-background-jobs-phase-09);
three example requests live in [examples/blender/](../examples/blender/).

### Interactive previews with `sandraschi/blender-mcp`

This third-party MCP server (MIT) lets your client inspect and arrange a Blender
scene while you work; it is not needed for the headless jobs.

**Install** (pinned to a verified commit; requires [`uv`](https://docs.astral.sh/uv/)):

```powershell
uv tool install "git+https://github.com/sandraschi/blender-mcp@bc42b4b721f5b23e96d4f80d42c4b2e45bde1420"
```

**Configure:** set `BLENDER_EXECUTABLE` to your `blender.exe` (the same variable
the VPX MCP job runner reads) and point your client at `blender-mcp-server`.
Verified over stdio in December 2026: 72 tools, `blender_status` reports the
Blender version, and `blender_jobs submit` exported OBJ and GLB from a headless
session.

**Pitfall:** the PyPI name `blender-mcp` currently resolves to a different,
add-on-based project that announces itself as `mcp-for-blender`. Install from
the pinned git commit above instead.

**Safety:** a Blender bridge can run Python inside Blender. Run it on a
disposable scene, with telemetry or online services off, and keep it out of
untrusted projects.

## VPX Editor MCP

[jsm174/vpx-editor](https://github.com/jsm174/vpx-editor#ai-assistants-mcp)
exposes its own desktop MCP server (see its
[MCP getting started](https://github.com/jsm174/vpx-editor/blob/main/docs/mcp/getting-started.md)).
It advertises starter tables, object and mesh editing, screenshots and boot
tests. It is not installed or verified by this repository; attach it only to a
disposable candidate, keep headless CI independent of a desktop session, and
review every mutation it makes.

## Optional document and video helpers

- [Docling MCP](https://github.com/docling-project/docling-mcp) converts manual
  PDF pages to structured data for lamp, switch and coil tables — always check
  the drawings visually and cross-check counts.
- [FFmpeg](https://ffmpeg.org/documentation.html) probes and samples gameplay
  video for look comparisons; [video-understanding-mcp](https://github.com/kwacky1/video-understanding-mcp)
  is an optional local MCP front end for the same material.
- Both feed the baked-light method described in [CinemaGI](CINEMAGI.md), which
  also names the VLM Blender add-on and LuxCore used for the renders.

## Trust and troubleshooting

- Companions run with **your** permissions and mostly without a sandbox. Install
  tools you trust, from their official sources, and pin versions where they
  change often.
- Give each companion its own folders. VPX MCP's roots (`VPX_TABLES_ROOT`,
  `VPX_OUTPUT_ROOT`, `VPX_ASSETS_ROOT`, `VPX_PROJECTS_ROOT`) already refuse
  overlap for write workflows.
- When a VPX MCP command reports a missing companion, check the flag first, then
  the environment variable, then that the file is an executable (not a shortcut
  or a directory). See [Troubleshooting § Companion tools](TROUBLESHOOTING.md#companion-tools).
