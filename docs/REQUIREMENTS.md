# Requirements

What you need to build, run and test VPX MCP, and what each optional extra
unlocks. Nothing here is downloaded automatically by the server: it makes no
network calls.

## Minimum to use the MCP server

| Item | Requirement | Notes |
| --- | --- | --- |
| Operating system | Windows 10/11 x64 for the published package and CI; Linux and macOS build from source | CI runs on `windows-latest` only; Linux/macOS are not covered by CI or packaged releases. |
| Server executable | A release archive (Windows x64) or your own build | `vpx-mcp.exe` / `vpx-mcp`; the vendored VPXTool 0.40.6 library is embedded. |
| MCP client | Any client that launches local **stdio** servers and supports typed tool calls | Codex CLI, VS Code, Claude Desktop examples in [examples/](../examples/) and [Getting started](GETTING_STARTED.md). No HTTP port is opened. |
| A table root | An existing private directory with trusted `.vpx` copies | `VPX_TABLES_ROOT`; everything the server reads sits below it. |
| Disk space | Space for the tables plus any outputs and backups you create | Project workspaces, outputs and backups must live in separate roots. |

The server needs no Visual Pinball installation, no ROM, no GPU and no Python
at run time.

## Minimum to build from source and run the tests

| Item | Requirement | Used for |
| --- | --- | --- |
| Git | Any current version | Cloning the repository; the release packaging tests also create temporary Git fixtures. |
| Rust | Current stable toolchain via [rustup](https://rustup.rs/), edition 2024 | `cargo build --release --locked`, `cargo test --locked`. CI used 1.100.1 for the companion engine and current stable for the server. On Windows use the MSVC toolchain; install Visual Studio Build Tools with C++ support if the linker is missing. |
| Python | 3.12 or newer, standard library only | Test harnesses, `scripts/preview_setup.py`, `scripts/tool_inventory.py`, `scripts/vpinball_docs.py`, `scripts/release_package.py`. CI uses 3.12. |
| Go | 1.24 (CI only) | `actionlint` validation of workflow files in CI. Not needed locally unless you edit workflows. |

Build and test commands are in [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#build-and-test).
The repository does not require Node.js, a database or a network connection
for its tests; only `scripts/vpinball_docs.py` without `--source` downloads
the pinned upstream documents.

## Optional: real player evidence

| Item | Requirement | Used for |
| --- | --- | --- |
| Visual Pinball | 10.9, **build 7328 or newer** (desktop build) | Recording or replaying a real player session with `--runtime-receipt` and `--runtime-control`. Newer builds are accepted; older ones are reported as unsupported. |
| PinMAME + ROM set | A licensed or user-owned ROM set, kept private | Running a ROM-driven table in your own player session. Never bundled, never fetched by these tools. |
| A display and input devices | A desktop session you are willing to drive manually | The repository never launches the player by itself. |

The recorded example session is in
[examples/runtime/strip-boot-and-input/](../examples/runtime/strip-boot-and-input/).
Runtime receipts are evidence you collected; static tools cannot create them.

## Optional: companion tools and MCP servers

None of these are required for the MCP server. They unlock specific command-line
workflows and adjacent MCP capabilities; installation details are in
[Companion MCPs and tools](COMPANION_MCPS.md).

| Companion | Minimum for | Used by |
| --- | --- | --- |
| [PhotoCraft](https://github.com/storytold/photocraft) CLI (`photocraft-cli`) | 0.24.6 (tested) | `--photocraft-recipe`; set `VPX_PHOTOCRAFT_EXE` (or `PHOTOCRAFT_CLI`) or pass `--photocraft`. |
| [Blender](https://www.blender.org/) | 5.x (jobs tested with 5.3.1) | `--blender-jobs`; set `VPX_BLENDER_EXE` (or `BLENDER_EXECUTABLE`) or pass `--blender`. An RTX-class GPU is only needed for Cycles/LuxCore baking, not for the geometry jobs. |
| [`sandraschi/blender-mcp`](https://github.com/sandraschi/blender-mcp) | Pinned git commit, installed with `uv` | Interactive Blender previews from an MCP client (`blender-mcp-server`). |
| [VPX Editor MCP](https://github.com/jsm174/vpx-editor#ai-assistants-mcp) | Its own desktop prerequisites | Optional editor-session MCP beside VPX MCP; see the [roadmap notes](https://github.com/ajbergh/vpx-mcp/blob/main/internal/VPX-FROM-SCRATCH-2026-12-24.md#4-external-tools-and-integration-decisions). |
| A local VPW Example & Resource Table package | Unpacked locally | `VPX_VPW_RESOURCES_ROOT` for `--design-compile` profiles `vpw-basic`/`vpw-modules` and `--vpw-resources-doctor`. |

## Optional: working on the documentation

- `scripts/vpinball_docs.py --check` needs a local copy of the upstream
  `vpinball/vpinball` `docs/` folder at the pinned commit, or network access to
  download the pinned text documents.
- `scripts/tool_inventory.py` needs a built server executable (it runs the
  binary, lists its tools and reconciles the counts in README, CAPABILITIES and
  TOOL_REFERENCE).

## Environment and permissions

- Run the server as your own user with read access to `VPX_TABLES_ROOT`.
- Write flags (`VPX_ENABLE_WRITES`, `VPX_ENABLE_MCP_WRITES` +
  `VPX_ENABLE_SOURCE_WRITES`, `VPX_ENABLE_PROJECT_WRITES`) must be set
  explicitly per process; see [Reviewed writes and recovery](WRITES_AND_RECOVERY.md).
- Keep `VPX_OUTPUT_ROOT` disjoint from the table, asset and project roots.
- The server is local-only: do not expose it or its write permissions to remote
  or untrusted clients.

The full list of environment variables and command-line flags is in the
[CLI and environment reference](CLI_REFERENCE.md).
