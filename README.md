<p align="center">
  <img src="docs/assets/banner.svg" alt="VPX MCP — Inspect, troubleshoot, and author Visual Pinball (.vpx) tables with your AI coding assistant" width="100%" />
</p>

<p align="center">
  <strong>Turn your AI coding assistant into a Visual Pinball X table engineer.</strong><br />
  Inspect, diagnose, compare, and author <code>.vpx</code> tables locally — in native Rust, with zero runtime execution.
</p>

<p align="center">
  <a href="docs/GETTING_STARTED.md">Get Started</a> ·
  <a href="docs/TUTORIAL.md">Tutorial</a> ·
  <a href="docs/WHAT_CAN_I_DO.md">What Can I Do?</a> ·
  <a href="docs/TOOL_REFERENCE.md">Tool Reference</a> ·
  <a href="https://github.com/ajbergh/vpx-mcp/releases">Releases</a>
</p>

---

## Why VPX MCP?

**VPX MCP** is an independent, local [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server built in Rust for Visual Pinball X (`.vpx`) files. Connect it to **Codex**, **VS Code**, or **Claude Desktop** to unlock **164 MCP tools, including 153 read-only and eleven write-capable tools**—powered by native [VPin](https://github.com/francisdb/vpin) parsing and a vendored [VPXTool](https://github.com/francisdb/vpxtool) adapter.

- **Safe by default** — Strictly read-only out of the box. Every edit is opt-in, plan-reviewed, and backup-protected; the default server never launches Visual Pinball or executes VBScript. Three gated headless-simulation runtime MCP tools are absent unless both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set, and their output is engine/simulation evidence only. ([Security & writes →](docs/WRITES_AND_RECOVERY.md))
- **Built for real tables** — Native binary parsing and selective editing with zero dependency on external table generators or extractors. ([Capabilities & format matrix →](docs/CAPABILITIES.md))
- **Engine-aware out of the box** — Ships with an embedded Visual Pinball 10.9 reference covering physics, lighting, HDR, scripting, and file formats—no table file or network required. ([Engine reference →](docs/vpinball/README.md))
- **From quick audits to full builds** — Run static compatibility checks, diff revisions, tune properties, manage 3D meshes and media, or compile tables from scratch via CLI. ([See sample prompts →](docs/WHAT_CAN_I_DO.md))

## What you can do

| Workflow | Highlights | Learn more |
| --- | --- | --- |
| **Explore & audit** | Browse objects, scripts, materials, lighting, physics, timers, and embedded 3D meshes; catch broken references and static script issues. | [What can I do?](docs/WHAT_CAN_I_DO.md) · [How-to](docs/HOW_TO.md) |
| **Compare & review** | Diff raw streams, named objects, assets, object fields, screenshots, and script fingerprints across revisions. | [How-to guide](docs/HOW_TO.md) · [Capabilities](docs/CAPABILITIES.md) |
| **Author & tune safely** | Preview and apply reviewed edits across properties, geometry, control points, group transforms, media, materials, collections, and 3D meshes. | [Capabilities](docs/CAPABILITIES.md) · [Writes & recovery](docs/WRITES_AND_RECOVERY.md) |
| **Check player compatibility** | Run static compatibility checks across player profiles, resolve active scripts, and compare saved finding snapshots in MCP or headless CI. | [Compatibility](docs/COMPATIBILITY.md) · [Matrix](docs/COMPATIBILITY_MATRIX.md) |
| **Organize table projects** | Validate versioned table manifests, run static CI gates, stage extract/assemble round trips, and review editor saves in isolated workspaces. | [How-to guide](docs/HOW_TO.md#check-build-and-deployment-evidence) · [Template](examples/table-project-template/) |
| **Build from scratch (CLI)** | Compile typed machine designs, check layout clearance and shot graphs, place VPW parts, and drive Blender, PhotoCraft, and CinemaGI pipelines. | [CLI reference](docs/CLI_REFERENCE.md) · [CinemaGI](docs/CINEMAGI.md) · [Companions](docs/COMPANION_MCPS.md) |
| **Learn Visual Pinball 10.9** | Query the built-in engine, physics, rendering, and script API reference directly from your assistant. | [VP 10.9 reference](docs/vpinball/README.md) |

## Quick start

> **Public beta:** Prefer a prebuilt binary? Download the Windows x64 release from [GitHub Releases](https://github.com/ajbergh/vpx-mcp/releases) and follow the [beta installation guide](docs/BETA_INSTALL.md).

### 1. Build the server

```sh
git clone https://github.com/ajbergh/vpx-mcp.git
cd vpx-mcp
cargo build --release --locked
```

See [Requirements](docs/REQUIREMENTS.md) and [Getting started](docs/GETTING_STARTED.md) for Windows (`scripts\build.bat`), macOS, Linux, and [vendored VPXTool](vendor/vpxtool/UPSTREAM.md) details.

### 2. Connect your AI client

Add VPX MCP to your client configuration (Codex example shown; see [Getting started](docs/GETTING_STARTED.md) for VS Code, Claude Desktop, and the `scripts/preview_setup.py` helper):

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'

[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
```

### 3. Ask your first question

> Use the VPX MCP tools to list my tables. Summarize `Development.vpx`, list its flippers, and identify missing stored references and script audit findings. Do not modify any files.

Ready to go deeper? Take the guided [Tutorial](docs/TUTORIAL.md) or browse recipes in the [How-to guide](docs/HOW_TO.md).

## Documentation

All user documentation, limits, schemas, CLI flags, and compatibility details live in [`docs/`](docs/README.md):

| Guide | What's inside |
| --- | --- |
| [Tutorial](docs/TUTORIAL.md) | Guided first session: connect, inspect, audit, reviewed edit, and CLI builders |
| [Getting started](docs/GETTING_STARTED.md) | Install, build, configure Codex / VS Code / Claude Desktop, and verify setup |
| [What can I do?](docs/WHAT_CAN_I_DO.md) | Real-world tasks, copy-paste prompts, backing tools, and explicit limits |
| [How-to guide](docs/HOW_TO.md) | Step-by-step recipes for inspection, authoring, meshes, media, and CI scans |
| [Capabilities](docs/CAPABILITIES.md) | Supported object types, field allowlists, audit caveats, and format policy |
| [Tool reference](docs/TOOL_REFERENCE.md) | All 164 tools and input conventions |
| [Reviewed writes & recovery](docs/WRITES_AND_RECOVERY.md) | Copy-only approvals, opt-in source writes, backups, and restore flows |
| [CLI & environment reference](docs/CLI_REFERENCE.md) | Command-line tools, headless modes, exit codes, and environment variables |
| [Headless simulation roadmap](docs/HEADLESS_SIM_ROADMAP.md) · [MCP runbook](docs/HEADLESS_SIM_RUNBOOK.md) | Phase 1 `--headless-sim` CLI runner, Phase 2 `source: "headless_sim"` receipt validation and Phase 3 gated MCP runtime tools (`VPX_ENABLE_RUNTIME_MCP=1` + `VPX_ENABLE_HEADLESS_SIM=1`, absent by default; opt-in `vpxsim/1` parser and stub-engine tests); real-table runbook covers enabling the gates, `vpx_headless_sim_run` and `vpx_headless_sim_validate`; manual real-engine integration test remains open |
| [Compatibility](docs/COMPATIBILITY.md) & [Matrix](docs/COMPATIBILITY_MATRIX.md) | Rule catalog, player profiles, tested coverage, and evidence |
| [Visual Pinball 10.9 reference](docs/vpinball/README.md) | Built-in engine, physics, rendering, and script API documentation |
| [CinemaGI](docs/CINEMAGI.md) | Baked-light bind generation for supported tables |
| [Companion MCPs](docs/COMPANION_MCPS.md) | Integrating PhotoCraft, Blender, and editor MCP servers |
| [Requirements](docs/REQUIREMENTS.md) & [Beta install](docs/BETA_INSTALL.md) | Supported platforms, toolchains, and verified release installation |
| [Troubleshooting](docs/TROUBLESHOOTING.md), [FAQ](docs/FAQ.md) & [Glossary](docs/GLOSSARY.md) | Common issues, answers, and terminology |
| [Security policy](SECURITY.md) | Trust boundaries, threat model, and vulnerability reporting |

See also the full [documentation index](docs/README.md) and checked-in [client examples](examples/).

## Status & license

VPX MCP is currently in **public beta** (`v0.3.0-beta.2` on [GitHub Releases](https://github.com/ajbergh/vpx-mcp/releases)). Static checks do not certify runtime gameplay, and source writes remain experimental—always work on trusted disposable copies. See the [Beta release notes](docs/BETA_RELEASE_NOTES.md), [Capabilities](docs/CAPABILITIES.md), and [Compatibility matrix](docs/COMPATIBILITY_MATRIX.md) for current scope and known limitations.

VPX MCP is independent of [Visual Pinball](https://github.com/vpinball/vpinball), [VPin](https://github.com/francisdb/vpin), and [VPXTool](https://github.com/francisdb/vpxtool), and builds on the [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk). Released under the [MIT License](LICENSE). Contributions are welcome—see [CONTRIBUTING.md](https://github.com/ajbergh/vpx-mcp/blob/main/CONTRIBUTING.md).
