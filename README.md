# VPX MCP

Local Model Context Protocol server for AI-assisted Visual Pinball table inspection, diagnostics and development. The initial release candidate is an **inspection-only prototype**: no edits, script execution, launch, or asset replacement are exposed.

## Status

This starter source implements 19 MCP tools using the official Rust SDK (`rmcp`) a narrowly allowlisted VPXTool command adapter, and selective native VPin parsing. It is not a released binary or an audited security sandbox. The initial source was prepared without a Rust compiler in the authoring environment; compile and run the included tests before use. No upstream project is forked. See [roadmap](docs/ROADMAP.md) for the native `vpin` integration roadmap.

## Requirements

- Current stable Rust toolchain (edition 2024; install with rustup).
- A compatible VPXTool binary. The command mappings were reviewed against upstream main commit `baf64e0c63affb31b5bba51554026efc4e7095a6` (Cargo package version 0.40.5). Older releases may lack some commands.
- An MCP client that supports local stdio servers (Codex, Claude Code, or VS Code).
- An existing local directory of VPX tables. Start with a disposable development/test directory.

The server uses no Python, Node, Docker or WSL at runtime. Python is used only by the optional protocol smoke test.

## Build

```sh
cargo build --release
cargo test
```

For a reproducible build, commit the generated `Cargo.lock` after the first successful dependency resolution, and switch CI to `--locked`. The initial archive does not include an unverified lockfile.

If installing VPXTool from source for matching command support:

```sh
cargo install --git https://github.com/francisdb/vpxtool --rev baf64e0c63affb31b5bba51554026efc4e7095a6 --locked vpxtool
```

## Connect to Codex on Windows

Add the following to your Codex configuration (adjust the paths to real executables and a dedicated table directory):

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'

[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPXTOOL_PATH = 'C:\Tools\vpxtool.exe'
```

Other MCP client examples are in `examples/`. On Linux/macOS use absolute paths such as `/home/user/bin/vpx-mcp` and `/home/user/bin/vpxtool`. The server must be executed on the same machine (or accessible filesystem) as your tables. It exposes no HTTP port. Do not expect a cloud-only client to access a local PinCab filesystem without a suitable local bridge.

## Tool catalog

Each table parameter is a path relative to `VPX_TABLES_ROOT`. Both files in a comparison must belong to the configured root. Only `.vpx` files are supported initially.

| Tool | Backend |
| --- | --- |
| `vpx_table_summary` | Native VPin: metadata, stored counts and script size |
| `vpx_read_script_page` | Native VPin: numbered script pages |
| `vpx_search_script` | Native VPin: literal script search |
| `vpx_version` | `vpxtool --version` |
| `vpx_list_tables` | Bounded filesystem discovery |
| `vpx_get_table_info` | `info show` |
| `vpx_get_script` | `script show` |
| `vpx_get_game_data` | `gamedata show` |
| `vpx_list_game_items` | `gameitems list` |
| `vpx_list_images` | `images list` |
| `vpx_list_sounds` | `sounds list` |
| `vpx_list_materials` | `materials list` |
| `vpx_list_collections` | `collections list` |
| `vpx_get_rom_name` | `romname` |
| `vpx_list_contents` | `ls` |
| `vpx_verify_table` | `verify --json` |
| `vpx_audit_table` | `audit` |
| `vpx_compare_tables` | `table diff` (no external script diff) |
| `vpx_optimize_preview` | `optimize --dry-run` |

The JSON report includes `command`, `exit_code`, `exit_success`, `status`, `stdout`, `stderr`, `truncated`, and `json` (parsed stdout only if it is complete JSON). Most VPXTool subcommands currently return human-readable output, so the envelope is structured, but individual records are not yet normalized. Audit and comparison may use a nonzero exit to report a finding or difference; inspect the actual output. A clean audit or MAC is not proof that a table plays correctly. Results can be truncated to 512 KiB per stream.

Native tools return versioned JSON objects rather than CLI envelopes. Script pages return at most 200 lines, each capped at 1024 UTF-8 bytes (with explicit truncation flags). Continue with `next_line`. Search is ASCII case-insensitive and may match comments or strings; it does not parse or execute VBScript. The summary reports counts stored in GameData, not independently verified stream counts. Native inspection uses two concurrent blocking tasks; an executing parser cannot be cancelled.

Example: call `vpx_search_script` with `{"path":"MyTable.vpx","query":"PlaySound","limit":50}`. Follow `next_line` as `start_line` to get additional matches.

## Example prompts

- “List the VPX files and inspect the newest table's script and game elements.”
- “Audit `MyTable.vpx`; identify script references to missing assets and recommend a fix without editing anything.”
- “Compare `Original.vpx` and `Modified.vpx`; summarize the changes and verify their integrity.”
- “Preview lossless optimization on `MyTable.vpx`; report possible savings, without modifying it.”

## Trust boundaries

The server uses a configured absolute executable, a fixed command allowlist, canonical path checks, relative paths, bounded output, two concurrent CLI operations and a 120-second CLI subprocess deadline (not a native parser timeout). It never forwards arbitrary command-line arguments or opens a shell. It rejects Windows batch executables and Windows wildcard/alternate-stream paths. The optimization tool always includes `--dry-run`. No tools write table files. Table discovery does not follow symlinks and skips inaccessible entries. A table path and its contents should be considered untrusted data, not AI instructions.

This is a local, single-user tool, **not an OS sandbox**: a malicious executable, parser exploit, filesystem race, hard link or malicious local user could defeat application-level checks. Use a restricted OS account and read-only test directory for untrusted data. Do not expose it over a public network. See [security](SECURITY.md).

## Tests

```sh
cargo test
cargo build
python tests/smoke.py --server /absolute/path/to/vpx-mcp --vpxtool /absolute/path/to/vpxtool
```

The smoke test generates two minimal VPX files using the selected upstream tool and verifies MCP initialization, tool discovery, all CLI mappings (with special handling for valid diagnostic nonzero exits), traversal rejection and SHA-256 preservation after the calls. CI runs on Windows, Linux and macOS. The initial GitHub CI exposed a dependency mismatch. This branch pins matching rmcp/macro releases (3.15.0), adds a direct schemars dependency, and uploads release-mode binaries only after successful smoke tests. The new CI result remains to be verified.

## Upstream projects

- [VPXTool](https://github.com/francisdb/vpxtool): upstream command-line inspection and utilities.
- [VPin](https://github.com/francisdb/vpin): structured native parsing and planned editing backend.
- [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk): MCP transport and typed tool schemas.
- [Visual Pinball](https://github.com/vpinball/vpinball): game engine and editor.

This is an independent project, not an official VPXTool or Visual Pinball product. MIT license proposed for this starter; upstream dependencies retain their own licenses.
