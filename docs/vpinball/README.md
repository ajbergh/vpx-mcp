# Visual Pinball 10.9 reference (vpx-mcp knowledge base)

This folder is vpx-mcp's own reference for how Visual Pinball X **10.9** works.
It is written for agents and maintainers working on tables through the MCP
server, and it is the text the `vpx_read_vpinball_reference` tool serves.

## Sources and provenance

Everything here is derived from the upstream documentation folder
[`vpinball/vpinball/docs`](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs)
at commit **`e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779`** (25 December 2026):

| Upstream file | Used for |
|---|---|
| `README.md`, `Build Differences.md`, `FileLayout.md` | overview: flavours, layout, settings |
| `Command Line.md`, `CommandLineParameters.txt`, `RegistryKeys.txt`, `Hotkeys.txt` | overview: command line and ini-only keys |
| `LiveUI.md`, `Frontend.md`, `View Setup.md` | overview: editors, frontend, views |
| `Lights.md`, `Stereo.md`, `VR.md`, `Mobile.md`, `Upgrading Table 10.8.md`, `Upgrading Table 10.9.0.md` | rendering: lights, stereo, VR/AR, mobile |
| `PhysicValues.txt`, `PhysicsPM5.txt`, `Accelerometer Velocity Input Tech Note.md` / `User Guide.md`, `Plunger Velocity Input Tech Note.md` / `User Guide.md`, `Open Pinball Device User Guide.md`, `Latency.md` | physics: profiles, values, nudging, plunger, latency |
| `Script API Reference.md`, `CommandReference.txt`, `Scripts.txt`, `Changelog_Scripts.txt` | scripting: script model, VPM core scripts, API surface |
| `VPZ File Format.md` | formats: VPZ pack, sidecars, meshes |
| `Changelog.txt` | changelog: the 10.9.0 release digest |

`upstream.json` records the complete upstream `docs/` listing at that commit
(40 entries: 21 markdown, 10 text, two PDFs, two `.vpx` calibration tables, two
`.mat` and two `.vpp` physics presets and the `img/` folder) with each entry's
name, kind, size, git blob id and URL.

### Why the upstream text is not copied

The Visual Pinball documentation is not published under a licence this
repository can adopt. Upstream `docs/license.txt` keeps unmarked files under the
old MAME-like licence (no commercial redistribution; modified redistributions
must ship the complete source) and marks newer sources GPLv3+. vpx-mcp is MIT
and ships this reference inside its binary, so the chapters here are **our own
summaries**: facts, numbers, names and API surface, with links to the upstream
documents for the full text. `api.md` and `upstream.json` are machine-generated
from the pinned commit and likewise carry only factual data (element / property
/ parameter names, types, sizes, blob ids).

## Chapters

| Chapter | Covers |
|---|---|
| [overview.md](overview.md) | flavours and builds, version identity, file layout, settings, command line, capture spec, frontend, Live UI, in-game UI, hotkeys, view setup |
| [physics.md](physics.md) | units and engine, physics profile 10.8 vs 10.9 and the conversion wizard, recommended values, nudging and plumb, plunger input, Open Pinball Device, latency |
| [rendering.md](rendering.md) | lights and lightmaps, fading, shadows, light radius, reflection probes, flashers and displays, tonemapping/HDR/AA, stereo, VR/AR, mobile |
| [scripting.md](scripting.md) | script model, events, globals, materials/sound/DMD from script, VPM core scripts, 10.9 script-facing changes |
| [api.md](api.md) | generated API surface: 21 sections, 553 properties with types and access, 75 method signatures (from `Script API Reference.md` at the pinned commit) |
| [formats.md](formats.md) | `.vpx`, VPZ pack layout, sidecars, meshes, cache and companion folders |
| [changelog.md](changelog.md) | the 10.9.0 release digest: breaking changes, features, fixes, script changes |

## Generated files and refresh

`api.md` and `upstream.json` are produced by `scripts/vpinball_docs.py`:

```powershell
python scripts/vpinball_docs.py --source <local copy of upstream docs/> --write
python scripts/vpinball_docs.py --source <local copy of upstream docs/> --check
```

Without `--source` the script downloads the pinned text documents from
`raw.githubusercontent.com` at the pinned commit. To move to a newer upstream
commit: update `UPSTREAM_COMMIT`, `UPSTREAM_DATE` and `UPSTREAM_ENTRIES` in the
script from the GitHub contents listing, regenerate, then review the hand-written
chapters against the upstream changes.

## How the MCP exposes it

- Tool: `vpx_read_vpinball_reference` (read-only, `inspect` profile). Request:
  `{ "query": "shadow radius" }` searches every chapter case-insensitively and
  returns ranked hits (chapter, line, heading, snippet, `next_line`);
  `{ "chapter": "physics", "start_line": 1, "limit": 200 }` reads a chapter.
  The response names the pinned upstream commit.
- The chapters are embedded in the `vpx-mcp` binary at build time; the tool needs
  no network, no table and no files at run time.
- The tool returns **this folder's** text (our summaries), not the upstream
  documents.

## What this reference is not

It is not the upstream text and it is not a renderer, a physics oracle or a
runtime: numbers marked as starting values in the upstream documents remain
starting values, and anything about a specific table still has to be checked
against that table and the running player.
