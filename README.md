# VPX MCP

**Inspect, troubleshoot and author Visual Pinball tables with your AI coding assistant.**

VPX MCP is an independent, local [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server for Visual Pinball X (.vpx) files. Connect it to Codex, VS Code or Claude Desktop and give your assistant structured tools for understanding a table, diagnosing problems, reviewing changes and building new table components.

Written in Rust, it combines native [VPin](https://github.com/francisdb/vpin) parsing and selective binary editing with a narrowly allowlisted [VPXTool](https://github.com/francisdb/vpxtool) command adapter. It does not depend on a particular table generator or asset extraction project.

**Read-only by default.** Editing is optional, explicitly enabled and reviewed. Existing source replacement requires verified backups. The server never launches Visual Pinball or executes embedded VBScript.

## What can I do with it?

| Area | Capabilities |
| --- | --- |
| Explore a table | Browse objects, images, sounds, materials, collections, script and global settings; inspect geometry and embedded 3D meshes. |
| Diagnose problems | Find missing or ambiguous stored references, inspect event-handler candidates, run static/AST audits and check MAC integrity. |
| Compare revisions | Compare raw streams, named objects/assets, selected object fields and script fingerprints. |
| Tune a table | Preview 149 numeric object properties, 29 Boolean flags, five RGB colors, one integer timer field, seven global properties and 35 object reference fields. |
| Build table components | Create 17 supported object types; append, duplicate and conservatively remove tail TextBoxes; duplicate configured objects; rename eligible unreferenced items; edit six kinds of control-point geometry; and insert/delete points. |
| Manage assets | Insert and replace PNG/JPEG/PCM WAV media, assign textures/materials/surfaces, create legacy or modern materials, edit collections, and conservatively remove final material/collection entries. |
| Work with 3D models | Inspect and import static OBJ and restricted glTF/GLB geometry, install or replace primitive meshes, audit table-wide mesh complexity, preview exact mesh deduplication, diagnose topology and export paginated OBJ text. |
| Check player compatibility | Run 41 static compatibility checks against explicit player profiles, compare two revisions, resolve a player's effective script and compare saved finding snapshots. |
| Learn the engine | Ask the built-in Visual Pinball 10.9 reference about physics profiles, gate defaults, lights, HDR, the script API and file formats — no table needed. |
| Build from scratch (CLI) | Compile a typed machine design into a 1072/1080 table, check layout clearance and the shot graph, propose allowlisted repairs, place VPW parts, generate Blender assets, run PhotoCraft photo recipes and generate CinemaGI baked-light bind blocks. |
| Automate larger changes | Review independent batches or dependency-aware sequences of 2–8 operations; publish one verified result. |
| Recover | Inspect source backup history and restore an eligible prior revision with explicit confirmation. |
| Organize projects | Discover and validate versioned project manifests; run static CI checks; extract, assemble and review round trips in a separate, confined workspace. |

[What can I do with VPX MCP?](docs/WHAT_CAN_I_DO.md) turns each area into a
sample prompt, the tools or commands behind it, and its limits.

The current working tree exposes **145 MCP tools, including 135 read-only and ten write-capable tools**. Initialize a project, extract authorized source and assemble a candidate with a source-bound build receipt. These project writes require `VPX_ENABLE_PROJECT_WRITES=1`. Use `vpx_project_check` for the static build gate, `vpx_resolve_active_script` to inventory player-specific script overrides, `vpx_project_deployment_status` to verify deployment evidence independently, `vpx_compare_player_versions` for source-reviewed build evidence, and `vpx_compare_compatibility_findings` to compare supplied finding snapshots with matching profile, engine, catalog and configuration identities. Incomplete coverage cannot be treated as a fix. Use `vpx_analyze_compatibility` for 41 static checks, evidence and playtests, `vpx_list_compatibility_rules` for the inventory and `vpx_compare_table_compatibility` for two revisions. [Headless scan example](docs/HOW_TO.md#scan-compatibility-offline). Static inspection cannot establish gameplay support. [Build and deployment guide](docs/HOW_TO.md#check-build-and-deployment-evidence)

For automation without an AI client, `vpx-mcp --compare-compatibility-findings` reads a bounded snapshot request from stdin and writes one versioned JSON report (including Markdown). It performs comparison only; it does not build tables or execute detectors.

`vpx_audit_performance` reports source-bound static mesh and media size summaries with explicit assumptions and cross-domain resource profiles, not runtime FPS or memory. `vpx_audit_assets` reports exact stored payload duplicates and reference candidates; sound candidates use literal `PlaySound`/`StopSound` evidence and may miss dynamic use. Schema-v3 asset-audit output includes bounded direct metadata observations, finite material parameter ranges, bounded PNG/JPEG payload validation with stored-dimension mismatch evidence, and a bounded plain-PCM parameter/payload check; these are structural checks, not quality verdicts, and no deletion is recommended. `vpx_analyze_physics` summarizes stored settings/material/object coverage and literal framework-name candidates, without claiming integration or gameplay. Schema-v4 `vpx_analyze_lighting` reports VPX 10.8 desktop light state, unvalidated within-table median proposals, primitive/flasher rendering configuration counts and unresolved stored image/material links grouped by source type and relation; these are metadata inventories, not renderer results, and lighting proposals need human review and visual validation. Dynamic/script references are outside the missing-link counts. `vpx_audit_timers` reports stored timer intervals and lexical event-handler candidates without claiming execution. `vpx_compare_screenshots` reports exact pixel metrics only for matching caller-supplied camera/render/lighting metadata and dimensions; it does not claim perceptual equivalence. `vpx_audit_cabinet_dependencies` correlates static script integration evidence with known files under optional configured installation roots without executing or changing them. `vpx_plan_group_transform` provides reviewed planar transforms and explicit-reference alignment for selected wall, ramp, rubber, shaped playfield-light and supported flasher geometry, plus translation, rotation, scaling and alignment of supported center-only anchors; it produces a normal authoring-sequence plan and never writes the source. Selected object-field comparisons include per-domain change summaries as well as paginated field details. Change sets and reviewed merge plans are revalidated and applied only to new, non-existing outputs under `VPX_OUTPUT_ROOT`, with `VPX_ENABLE_WRITES=1`, exact content IDs and explicit confirmation. Two contributions can be analyzed against their exact shared base before merge planning. `vpx_read_vpinball_reference` reads or searches an embedded Visual Pinball 10.9 reference (flavours, file layout, physics profile, nudging and plunger input, lights, HDR, stereo/VR, scripting and the VPM core scripts, the script API surface, the VPZ pack format, the 10.9 digest) derived from the upstream [vpinball/vpinball docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs); it takes no table path and uses no network. See [capability and format matrix](docs/CAPABILITIES.md) and the [complete tool reference](docs/TOOL_REFERENCE.md).

The schema-v3 performance audit ranks up to 64 mesh-preview candidates by exact unused decoded vertex-buffer bytes and groups mesh, image and sound stored/estimated resource measures with separate caveats. Measures use different bases; this is not a combined savings score or runtime prediction. The schema-v4 lighting audit groups unresolved stored image/material links by source type and relation, in addition to aggregate counts.

Group transforms also support canonical invisible polygon triggers and update their stored center with the control-point mean; noncanonical trigger records are refused.

## Public beta

`v0.1.0-beta.1` is published as a prerelease from commit `144ea0e`; `main` now carries `v0.1.0-beta.2`, whose release gates are in the [release checklist](docs/RELEASING.md). Download the Windows x64 archive from [GitHub Releases](https://github.com/ajbergh/vpx-mcp/releases), verify its SHA-256 against `SHA256SUMS.txt` and follow the [beta installation guide](docs/BETA_INSTALL.md). Source writes are experimental; use trusted disposable copies and leave writes disabled initially. Generated CI fixtures do not certify gameplay or universal table compatibility.

## Quick start

Build and run the server with Git, current stable Rust (edition 2024), a local stdio-capable MCP client and a private directory containing trusted VPX copies. CI currently covers Windows. The test harnesses require Python. The full list of platform, toolchain and optional companion requirements is in [Requirements](docs/REQUIREMENTS.md).

### 1. Build the server

```sh
git clone https://github.com/ajbergh/vpx-mcp.git
cd vpx-mcp
cargo build --release --locked
```

On Windows, you can run `scripts\build.bat` instead; it builds the release executable at `target\release\vpx-mcp.exe`.

The executable is `target/release/vpx-mcp.exe` on Windows and `target/release/vpx-mcp` elsewhere.

The `vpx-mcp` executable includes the vendored VPXTool 0.40.6 build. List its commands with `vpx-mcp help`. [Vendored source and license](vendor/vpxtool/UPSTREAM.md).

### 2. Connect your MCP client

For Codex, add this entry to your MCP configuration (Windows paths shown; replace them with actual absolute paths):

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'

[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
```

On Windows, `scripts/preview_setup.py` previews Codex CLI TOML or VS Code JSON configuration without writing it. It validates the supplied server and table-root paths; `--verify-server` additionally runs the server's read-only `--doctor` check. For example:

```powershell
python scripts\preview_setup.py --client codex --server 'C:\Tools\vpx-mcp.exe' --tables-root 'D:\VPX\Tables' --verify-server
```

An optional `--config` path is parsed to detect an existing VPX entry; configuration contents are not printed or modified. Release archives include the utility under `scripts\preview_setup.py`. It does not install a client or publish configuration.

Restart or reconnect the client. See [Getting started](docs/GETTING_STARTED.md) for Windows/macOS/Linux setup, VS Code and Claude Desktop examples, configuration options and connection troubleshooting. New here? The [tutorial](docs/TUTORIAL.md) walks through a first inspection, audit and reviewed change in about an hour.

### 3. Try an inspection prompt

> Use the VPX MCP tools to list my tables. Summarize Development.vpx, list its flippers and identify missing stored references and script audit findings. Do not modify any files.

Prefer the structured native tools for analysis. All table paths passed to tools are relative to `VPX_TABLES_ROOT`.

The starter for a new table repository is in [`examples/table-project-template/`](examples/table-project-template/); it contains no table assets and requires project-specific review before use.

### 4. When ready, plan a change

Ask the assistant to inspect the target, obtain its current fingerprint, generate a change plan and validate it. Review the exact plan before any application. You can publish a separate edited copy using the local operator CLI, or opt in to MCP source editing with a dedicated backup root.

Start with the [step-by-step how-to guide](docs/HOW_TO.md). For enabling writes, applying plans and recovering from interruptions, follow [Reviewed writes and recovery](docs/WRITES_AND_RECOVERY.md).

## Documentation

| Guide | Start here for |
| --- | --- |
| [Tutorial](docs/TUTORIAL.md) | Guided first session: connect, inspect, audit, one reviewed change, CLI builders |
| [Getting started](docs/GETTING_STARTED.md) | Install, build, configure clients and verify connectivity |
| [Requirements](docs/REQUIREMENTS.md) | Operating systems, toolchains, clients, players and optional companions |
| [What can I do?](docs/WHAT_CAN_I_DO.md) | Tasks, sample prompts, the tools behind them and their limits |
| [How-to guide](docs/HOW_TO.md) | Inspection, editing, table construction, media, mesh and sequence recipes |
| [Capabilities](docs/CAPABILITIES.md) | Supported object types, field allowlists, format restrictions and limits |
| [Tool reference](docs/TOOL_REFERENCE.md) | All 145 tools and input conventions |
| [Reviewed writes and recovery](docs/WRITES_AND_RECOVERY.md) | Copy-only approval, opt-in source editing, backups and restore |
| [CLI and environment reference](docs/CLI_REFERENCE.md) | Every command-line tool, exit code and environment variable |
| [Companion MCPs and tools](docs/COMPANION_MCPS.md) | PhotoCraft, Blender and editor MCP servers: install, configure, trust |
| [Compatibility](docs/COMPATIBILITY.md) and [matrix](docs/COMPATIBILITY_MATRIX.md) | Rules, evidence and tested player/build/platform coverage |
| [Visual Pinball 10.9 reference](docs/vpinball/README.md) | Engine reference served by `vpx_read_vpinball_reference` |
| [CinemaGI](docs/CINEMAGI.md) | Baked-light method, bind generation and host-script hooks |
| [Table engineering](docs/TABLE_ENGINEERING.md) | From-scratch approach, milestones and acceptance evidence |
| [Development and testing](docs/DEVELOPMENT.md) | Architecture, tests, benchmarks and contributing |
| [Troubleshooting](docs/TROUBLESHOOTING.md), [FAQ](docs/FAQ.md), [Glossary](docs/GLOSSARY.md) | Symptoms and fixes, common questions, terminology |
| [Roadmap](docs/ROADMAP.md) | Post-PR #36 assessment, outstanding RC-01–24 work and acceptance evidence |
| [Codex prompts](docs/ROADMAP_PROMPTS.md) | Implementation handoffs for each of the six phases |
| [Security policy](SECURITY.md) | Trust boundaries and reporting vulnerabilities |

See also the [documentation index](docs/README.md) and the checked-in [client configurations](examples/).

## Current status and limitations

`main` carries `v0.1.0-beta.2`; `v0.1.0-beta.1` is the published prerelease. The
server registers **145 tools** (135 read-only, ten write-capable), embeds VPXTool
0.40.6 and validates 41 static compatibility rules. The from-scratch track
(phases 01–11 in the [progress record](docs/VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md))
has landed as typed command-line builders — design compiler, playable strip,
runtime-control records, receipts, evidence intake, layout/clearance, controller
adapter, automated repair plans, VPW parts, Blender jobs, PhotoCraft recipes,
CinemaGI lighting plans — plus the built-in Visual Pinball 10.9 reference. CI
runs on Windows only; Linux and macOS runners are disabled, so Windows CI does
not validate those platforms.

Authoring is deliberately limited to supported native records and formats
(principally 1072 and 1080). Removing or duplicating objects and changing
collections has conservative dependency restrictions; dependency-cascading
renaming and non-tail deletion are not implemented. Static validation is not
runtime or gameplay certification. The [compatibility matrix](docs/COMPATIBILITY_MATRIX.md)
covers generated 1072/1080 structural checks and explicit 2051/7328 static
profiles; 1081–1089 and newer layouts, the 25-table evidence target,
representative-table performance and human playtest acceptance remain open
release gates. Read-only and copy-only regressions currently cover three
supplied VPX 10.9 examples. Use trusted files, isolated working copies and your
own local backups.

## Upstream and license

VPX MCP is independent of Visual Pinball, VPin and VPXTool. The project uses the [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk) and upstream VPin/VPXTool; upstream projects retain their own licenses. See [Visual Pinball](https://github.com/vpinball/vpinball) for the runtime/editor.

Released source is licensed under [MIT](LICENSE). Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).
