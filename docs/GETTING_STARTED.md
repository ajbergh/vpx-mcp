# Getting started

This guide starts with a read-only local MCP connection. You do not need to know
Rust to use the compiled server. If anything here is unclear, read
[Requirements](REQUIREMENTS.md) first and then follow the [tutorial](TUTORIAL.md)
for a guided first session.

## 1. Prepare the environment

Install Git and the current stable Rust toolchain using [rustup](https://rustup.rs/). On Windows use the MSVC Rust toolchain and Visual Studio Build Tools with C++ build support if the linker is missing. On macOS install the Xcode Command Line Tools if required; Linux needs a native linker/build toolchain. Use a current stdio-capable MCP client.

Create separate private directories. For example:

| Purpose | Windows example | Linux/macOS example |
| --- | --- | --- |
| Source tables | `D:/VPX-Development/Tables` | `~/vpx-dev/tables` |
| Project workspaces | `D:/VPX-Development/Projects` | `~/vpx-dev/projects` |
| Optional imported media | `D:/VPX-Development/Media` | `~/vpx-dev/media` |
| Optional output/backups | `D:/VPX-Development/Backups` | `~/vpx-dev/backups` |

Use absolute expanded paths in configuration; do not rely on shell expansion of `~` or environment variables in client JSON/TOML. Create the directories yourself. Keep project workspaces, source tables, assets and outputs in separate roots. Copy a trusted table to the table directory and name it `Development.vpx` for the examples. Do not point the server at your entire drive or a production cabinet library.

## 2. Install a release or build from source

A public beta is published as a Windows x64 prerelease; use [the binary installation guide](BETA_INSTALL.md) and the [beta release notes](BETA_RELEASE_NOTES.md) instead of compiling the server. The current prerelease is `0.3.0-beta.1`, packaged as `vpx-mcp-0.3.0-beta.1-windows-x64.zip`. VPXTool 0.40.6 is embedded in the resulting executable.

```sh
git clone https://github.com/ajbergh/vpx-mcp.git
cd vpx-mcp
rustup update stable
cargo build --release --locked
cargo test --locked
```

No separate VPXTool installation is needed. The binary includes the VPXTool library and exposes its commands as direct CLI modes. Project extraction, assembly and round-trip checks use the embedded 0.40.6 implementation.

Locate the server executable:

```powershell
# PowerShell (from the cloned repo)
(Get-Item .\target\release\vpx-mcp.exe).FullName
```

```sh
# Linux/macOS (from the cloned repo)
pwd
ls -l target/release/vpx-mcp
```

Before configuring an MCP client, set the required variables in a terminal and run the read-only diagnostic:

```powershell
$env:VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
.\target\release\vpx-mcp.exe --doctor
```

The JSON report checks server readiness, profile configuration, the embedded VPXTool version, and whether optional source writes have a usable backup root. It does not enumerate tables, alter files, or launch Visual Pinball. Inspect `ready_for_server`; when it is false, `first_failing_check` names the blocking check and its remedy and `plain_shell_hint` notes that the embedded VPXTool commands still work without `VPX_TABLES_ROOT`. A report is emitted even when checks fail. The report omits configured paths and raw command output.

The server is a stdio MCP service; running it directly in a terminal without an MCP handshake does not present an interactive UI. It does not serve an HTTP port.

## 3. Configure a client

The samples below assume Windows; substitute real paths. On Linux/macOS use e.g. `/home/alex/vpx-mcp/target/release/vpx-mcp` (macOS typically `/Users/alex/...`). JSON needs escaped backslashes; TOML single-quoted literal strings do not.

### Codex

Add to the applicable Codex `config.toml` (typically `~/.codex/config.toml`, or the configured Codex home). Merge into the existing configuration rather than overwriting unrelated entries.

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'
[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPX_PROJECTS_ROOT = 'D:\VPX-Development\Projects'
```

See [examples/codex.toml](../examples/codex.toml). Reconnect Codex and check its MCP server list. For clients exposing a configurable tool-call timeout, allow sufficient time for longer private simulations; the server enforces its own deadlines.

### VS Code

Use a workspace `.vscode/mcp.json` or the supported user-level MCP configuration. Start the server from the MCP controls in VS Code.

```json
{
  "servers": {
    "vpx": {
      "type": "stdio",
      "command": "C:\\Tools\\vpx-mcp\\target\\release\\vpx-mcp.exe",
      "env": {
        "VPX_TABLES_ROOT": "D:\\VPX-Development\\Tables",
        "VPX_PROJECTS_ROOT": "D:\\VPX-Development\\Projects"
      }
    }
  }
}
```

See [examples/vscode.mcp.json](../examples/vscode.mcp.json).

### Claude Desktop

Use the desktop app's local MCP configuration (`claude_desktop_config.json` where supported); add the server alongside existing entries. Restart the app.

```json
{
  "mcpServers": {
    "vpx": {
      "command": "C:\\Tools\\vpx-mcp\\target\\release\\vpx-mcp.exe",
      "env": {
        "VPX_TABLES_ROOT": "D:\\VPX-Development\\Tables",
        "VPX_PROJECTS_ROOT": "D:\\VPX-Development\\Projects"
      }
    }
  }
}
```

See [examples/claude_desktop.json](../examples/claude_desktop.json). Other clients must support locally launched stdio servers and typed tool calls. Client versions and UI labels vary.

## 4. Configuration reference

| Environment variable | Required? | Meaning |
| --- | --- | --- |
| `VPX_TABLES_ROOT` | Yes | Existing local table directory; all table requests are rooted here. |
| `VPX_PROJECTS_ROOT` | For project tools | Existing project workspace directory, separate from table, asset and output roots. |
| `VPX_ASSETS_ROOT` | For external media/OBJ/glTF/GLB | Existing local directory for reviewed external files. |
| `VPX_OUTPUT_ROOT` | For writes or backup inspection | Existing directory disjoint from tables and assets. Holds copy outputs, approval records or source backups. |
| `VPX_TOOL_PROFILES` | Optional | Comma-separated `inspect`, `audit`, `author`, `optimize`, `project`, `cabinet`, or `full`; unset preserves the complete tool list. |
| `VPX_ENABLE_WRITES` | Local CLI apply only | Set to the exact string `1` for approval/apply/discard. Not the MCP source-write flag. |
| `VPX_ENABLE_MCP_WRITES` | MCP writes only | Must be `1` together with the next flag. |
| `VPX_ENABLE_SOURCE_WRITES` | MCP writes only | Must be `1` together with the previous flag. |
| `VPX_ENABLE_PROJECT_WRITES` | Project extraction/assembly only | Set to the exact string `1` to create project source/build outputs. Never enables source-table replacement. |

Optional variables for specialised tools — `VPX_SCRIPT_ROOTS` (effective-script
search roots), `VPX_CABINET_INSTALL_A_ROOT`/`VPX_CABINET_INSTALL_B_ROOT`,
`VPX_COMMUNITY_INDEX`/`VPX_COMMUNITY_SHA256` (pinned replacement index),
`VPX_PHOTOCRAFT_EXE`/`PHOTOCRAFT_CLI` and `VPX_BLENDER_EXE`/`BLENDER_EXECUTABLE`
— are described in the [CLI and environment reference](CLI_REFERENCE.md#environment-variables).

Leave all write flags unset for initial inspection. Providing an asset or output root does not enable writes by itself. Project extraction/assembly use the embedded VPXTool 0.40.6; their destination paths must not already exist. These operations never modify the source table. Restart the client/server after configuration changes. Use forward-slash relative paths in requests, e.g. `Development.vpx` for tables under `VPX_TABLES_ROOT` or `Example` for projects under `VPX_PROJECTS_ROOT`; no drive letters, absolute paths, traversal or wildcard paths.

## 5. Verify the connection

Ask the client to call these tools in order. The JSON below shows tool arguments, not shell commands.

| Tool | Arguments | Expected result |
| --- | --- | --- |
| `vpx_version` | `{}` | VPXTool version command report |
| `vpx_list_tables` | `{"limit":20}` | Relative paths and file sizes |
| `vpx_get_write_capabilities` | `{}` | Source writes disabled by default |
| `vpx_table_summary` | `{"path":"Development.vpx"}` | Stored format, counts and metadata |
| `vpx_get_table_fingerprint` | `{"path":"Development.vpx"}` | Exact file SHA-256 and size |
| `vpx_verify_table` | `{"path":"Development.vpx"}` | Integrity report; not a gameplay test |

For versioned project workflows, call `vpx_project_discover` then `vpx_project_open` with a project path relative to `VPX_PROJECTS_ROOT`. The manifest's source and build directories must be safe, separate relative paths. Its toolchain version fields are descriptive only and never select an executable. To extract/assemble, explicitly set `VPX_ENABLE_PROJECT_WRITES=1` and call `vpx_project_extract` or `vpx_project_assemble`; both refuse existing outputs. `vpx_project_roundtrip` performs a private, non-publishing preservation check. `vpx_project_review_editor_save` requires the exact base SHA-256 and caller-provided expected scope; it reports differences but does not apply them.

If tools are missing, inspect the client connection status and confirm it launched the new executable, not an old copy. The PR #7 baseline exposed 103 tool names; the current tree registers 161 (150 read-only and eleven write-capable). Check the executable with `vpx-mcp --version`, then see [Troubleshooting](TROUBLESHOOTING.md).

## 6. Troubleshooting

| Symptom | What to check |
| --- | --- |
| Server exits on startup | Run `vpx-mcp --doctor` with your client environment. Check the tables root and the server executable's architecture and permissions. |
| No tables listed | File extension, folder permissions and discovery depth/result limits. |
| Project tools reject a workspace | Confirm `VPX_PROJECTS_ROOT` exists and is separate from table, asset and output roots; manifests must use schema version 1 and distinct safe source/build directories. |
| Table not found | Use the exact relative path from discovery, not a full path. Check that the canonical target is inside the root. |
| CLI report has nonzero exit | Audit, verify and comparison may report a diagnostic nonzero exit; inspect status, stdout and stderr. |
| Tool busy or timed out | Reduce page size or workload, wait for active workers to complete, check client timeout and try a smaller trusted table. Do not blindly retry writes. |
| Media/OBJ rejected | Set the asset root and inspect the input; format, size, extension and layout restrictions apply. |
| Write is disabled | Expected by default. Follow [reviewed writes](WRITES_AND_RECOVERY.md) only when you deliberately want to enable editing. |
| Plan stale or record unsupported | Re-read the source, refresh the expected values and regenerate. Do not edit hashes or bypass canonical-record guards. |

The MCP server must run on a host with filesystem access to the tables. A cloud-only client cannot reach a local PinCab by default. Do not expose the server or its write permissions to untrusted remote clients.

More help: [Troubleshooting](TROUBLESHOOTING.md) and [FAQ](FAQ.md).

New here? Continue to the [tutorial](TUTORIAL.md) for a guided first session, or
go straight to the [how-to guide](HOW_TO.md).
