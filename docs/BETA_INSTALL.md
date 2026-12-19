# Install VPX MCP public beta

Use a trusted local table **copy** and leave all write flags unset. This is a developer beta, not a supported gameplay/runtime product.

## Download and verify

The beta currently provides a Windows x64 package only. Open [GitHub Releases](https://github.com/ajbergh/vpx-mcp/releases) and download:

`vpx-mcp-0.1.0-beta.1-windows-x64.zip`

Download SHA256SUMS.txt from the same release. Compare the file hash before extracting. For example, on Windows PowerShell:

```powershell
Get-FileHash .\vpx-mcp-0.1.0-beta.1-windows-x64.zip -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
Expand-Archive .\vpx-mcp-0.1.0-beta.1-windows-x64.zip -DestinationPath C:\Tools\VPXMCP
C:\Tools\VPXMCP\vpx-mcp.exe --version
```

The package is not signed; do not bypass OS security warnings for unverified downloads. Checksums detect corruption but are not an independent signature. Use only the official repository release. Linux and macOS users can build from source, but those platforms are not currently covered by CI or packaged releases.

## Install the separate VPXTool prerequisite

VPX MCP requires a trusted, absolute VPXTool executable path at startup. VPXTool is **not bundled** with this beta. Obtain a compatible binary from [upstream releases](https://github.com/francisdb/vpxtool/releases) or build the exact tested revision:

```sh
cargo install --git https://github.com/francisdb/vpxtool --rev baf64e0c63affb31b5bba51554026efc4e7095a6 --locked vpxtool
```

The fallback build requires Rust and native build tools. The tested upstream package version is 0.40.6; other upstream versions are not certified. Run `vpxtool --version` and locate the absolute executable path using `Get-Command vpxtool` on Windows or `command -v vpxtool` on Unix.

## Connect your client

Create a private folder for copies of trusted VPX tables. Configure Codex as follows (adjust both executable paths):

```toml
[mcp_servers.vpx]
command = 'C:\Tools\VPXMCP\vpx-mcp.exe'
[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPXTOOL_PATH = 'C:\Tools\vpxtool.exe'
```

The archive contains client examples for VS Code and Claude Desktop, plus the read-only setup preview and table-project starter. See [Getting started](GETTING_STARTED.md) for setup and [How-to](HOW_TO.md) for first inspection prompts. Confirm the server advertises 129 tools, list the tables and check that source writes are disabled.

## Known limitations

- Local stdio only; no remote service or runtime launch.
- Supported native layouts and authoring policies are limited; see [Capabilities](CAPABILITIES.md).
- Use generated or licensed trusted tables, never untrusted scripts or assets.
- For source edits, follow [Reviewed writes and recovery](WRITES_AND_RECOVERY.md), keep offline backups and close other editors.
- No guarantee of compatibility with older OS versions, all Linux distributions, all VPX layouts or cabinet hardware.
- Report bugs via [GitHub Issues](https://github.com/ajbergh/vpx-mcp/issues), without attaching proprietary tables, ROMs, secrets or private logs. Include the version, OS, target, sanitized error and minimal reproduction.
