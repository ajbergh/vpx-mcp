# Troubleshooting

Most problems here are configuration, not bugs. Start with the three quick
checks, then find your symptom.

## Quick checks

1. `vpx-mcp --version` — confirm which executable and version your client
   actually runs.
2. `vpx-mcp --doctor` with the **same environment** your client passes. The JSON
   report says whether the server is ready, the tool profile, the embedded
   VPXTool version and whether source writes have a usable backup root. When
   `ready_for_server` is false, `first_failing_check` names the blocking check
   and its remedy and `plain_shell_hint` notes that the embedded VPXTool
   commands work without `VPX_TABLES_ROOT`. It never lists tables or configured
   paths.
3. For Codex or VS Code, `python scripts/preview_setup.py --client codex|vscode
   --server <exe> --tables-root <dir> [--config <file>] --verify-server` prints a
   validated configuration and runs the doctor.

## Server and client connection

| Symptom | Likely cause | What to do |
| --- | --- | --- |
| Server exits immediately | Missing or invalid `VPX_TABLES_ROOT`, wrong executable architecture, or invalid `VPX_TOOL_PROFILES` | Run `--doctor`; `first_failing_check` names the check, its code and its remedy. |
| `--doctor` says `ready_for_server: false` with `TABLE_ROOT_UNSET` | The server needs `VPX_TABLES_ROOT`, but the embedded VPXTool CLI does not | Set `VPX_TABLES_ROOT` for the MCP server; for a plain shell run `vpx-mcp --help` or the embedded commands (`extractvbs`, `importvbs`, `verify`, `romname`, …) directly. `plain_shell_hint` in the report says the same. |
| Client shows fewer tools than the documentation | An old executable is configured, or `VPX_TOOL_PROFILES` hides the rest | Compare `vpx-mcp --version` with the release you installed; unset `VPX_TOOL_PROFILES` or set it to `full`. The current tree registers 159 tools. |
| Tool list is empty | Client did not start the server (bad command path, shell wrapper, quoting) | Point the entry at the real executable with absolute paths; restart the client and check its MCP log. |
| `~` or `%VAR%` in a configured path is not expanded | Client configuration is literal | Write absolute, expanded paths. |
| A long tool call times out in the client | Client timeout shorter than the server's work | Raise the client's tool-call timeout; reduce page sizes; use a smaller trusted table. |
| No tables listed | Wrong extension, folder permissions, result/depth limits | Put `.vpx` copies directly below `VPX_TABLES_ROOT`; call `vpx_list_tables` with a larger `limit`. |
| A cloud or remote client sees nothing | The server needs filesystem access to the local tables | Run the server on the machine that has the tables; do not expose it to remote clients. |

## Roots and paths

| Message or symptom | Cause | Fix |
| --- | --- | --- |
| `table not found` / path rejected | Path is absolute, has a drive letter, uses `..`, wildcards, backslashes or the wrong file extension | Use the forward-slash relative path returned by `vpx_list_tables`, e.g. `Development.vpx` or `sub/Table.vpx`. |
| Output root rejected | `VPX_OUTPUT_ROOT` does not exist or overlaps the tables/assets/project roots | Create a separate existing folder and point the variable at it. |
| Project workspace rejected | Wrong manifest schema, overlapping source/build folders, or `VPX_PROJECTS_ROOT` overlaps another root | Use schema version 1 with distinct relative `source` and `build` paths. |
| `VPX_SCRIPT_ROOTS` rejected | Not a JSON object of alias → absolute path, more than 16 entries, or an invalid alias | Example: `{"app":"C:/VPX-Development/Player"}`; aliases are `[A-Za-z0-9_-]{1,64}`. |
| Media or OBJ input rejected | No `VPX_ASSETS_ROOT`, or format/size/extension outside policy | Set the asset root; check the format against [Capabilities](CAPABILITIES.md). |
| A project check fails while a build receipt exists | Receipt and VPX are stale or incomplete | Archive the pair, rebuild in a fresh build directory, and re-run `vpx_project_check`; only `status=passed` clears the gate. |

## Writes, plans and backups

| Symptom | Cause | Fix |
| --- | --- | --- |
| `vpx_get_write_capabilities` says writes are disabled | Default state | For copy output set `VPX_ENABLE_WRITES=1` in the CLI process; for in-place edits set **both** `VPX_ENABLE_MCP_WRITES=1` and `VPX_ENABLE_SOURCE_WRITES=1` in the MCP server environment and restart it. |
| `importvbs` wrote a table with every write flag unset | The embedded VPXTool passthrough is ungated | Expected: `importvbs` reads no `VPX_ENABLE_*` variable (it prints `VPX_IMPORTVBS_WARNING`). Use `--script-replace plan|apply` or the MCP reviewed path when a backup and plan are required; see [CLI reference](CLI_REFERENCE.md#environment-variables). |
| `cannot open <path>: file is in use by another process (Visual Pinball or another VPXTool command running?)`, exit `2` | Visual Pinball, the editor, another `vpx-mcp` command or a sync client holds the table open. On Windows the underlying message often reads "cannot find the file specified", which hides the lock | Close the player or the other command and retry. `extractvbs`, `importvbs`, `verify`, `romname` and the MCP reads all need the table closed for writing; a read-only reader may still succeed. |
| Plan rejected as stale | The table changed, or the SHA-256 or expected value does not match | Re-read the table and regenerate the plan against the new fingerprint; never edit hashes or plan IDs. |
| `unsupported` or `ineligible` property or record | The field, record or layout is outside the allowlist | Nothing to bypass: check [Capabilities](CAPABILITIES.md) or use a supported table version (1072/1080). |
| Validation fails | The plan is inconsistent with the current source | Regenerate; a validator error is a stop condition. |
| Approval fails with `VPX_ENABLE_WRITES` | The local CLI flag is unset | Set it for the approving/apply process only. |
| Approval expired | TTL (1–3600 s) passed | Approve again from the unchanged plan. |
| Transaction left `claimed_outcome_unknown` | The process stopped between claim and publication | Run `--inspect-transaction <id>`; check the destination file and its hash; do not blindly retry. |
| Restore or backup tools report no backup root | `VPX_OUTPUT_ROOT` is unset or unusable | Configure an existing disjoint backup directory. |
| A failed project assembly left a receipt without its VPX | Interrupted publication | Treat the pair as incomplete, archive it, then retry in a fresh build directory. |

## Command-line tools

All builders print one JSON report on stdout and a coded diagnostic on stderr.

| Exit code or code | Meaning | Fix |
| --- | --- | --- |
| `2` / `*_INVALID_INPUT` | Malformed arguments or request JSON, wrong file extension, missing input file, output already exists | Read the message; `--out`/`--json`/`--svg` targets must be fresh files. |
| `3` / blocked | Validation issues or a refused repair | Read the report's `issues`; this is a normal outcome for a finding-bearing design. |
| `4` / `*_OUTPUT_ERROR`, `*_EXECUTION_ERROR` | Writing the report failed, or the external engine failed | Check folder permissions and free space; for engine errors check the executable. |
| `--compare-compatibility-findings` gives no useful output | No request on stdin, or an invalid request | Pipe one JSON request into the process. |
| `--table-review` complains about unknown options | Typo or a duplicated option | Only single-value options are allowed once, except `--scope`. |
| `extract` exits `2` with `output directory exists; pass --force to overwrite` | The output folder exists and there is no terminal to ask on | Pass `-f`/`--force`, or choose a fresh `-o` directory. The same rule applies to `assemble`, `convert`, `export vpxz` and `info extract --force`. |
| `Empty tag (tag "CODE" …)` from `extractvbs`, `verify` or `romname` | The table's `CODE` record understates its string by a few bytes | Current builds repair a one-to-three byte shortfall, report `VPX_GAMEDATA_WARNING: gamedata.code-length-residual` and never modify the table. A genuinely truncated string still fails: re-export the table from Visual Pinball. |
| `[verify] <path> invalid mac=absent` | The table has no `GameStg/MAC` stream (never saved by Visual Pinball) | Not a corrupted table: re-save it in Visual Pinball to write a signature. |

## Companion tools

| Symptom | Fix |
| --- | --- |
| `missing_photocraft` | Pass `--photocraft <exe>`, or set `VPX_PHOTOCRAFT_EXE` (or `PHOTOCRAFT_CLI`) to the real `photocraft-cli.exe`; a directory or shortcut is not accepted. |
| `missing_blender` | Pass `--blender <path>`, or set `VPX_BLENDER_EXE` (or `BLENDER_EXECUTABLE`). |
| Blender job refuses the install | The found Blender printed no usable version or is older than the job supports; install a current 5.x release. |
| Blender job fails while running the scene script | Check that `--out-root` is fresh or empty, and that the request JSON matches one of the three job kinds. |
| `blender-mcp` announces `mcp-for-blender` | You installed the wrong PyPI package; install the pinned git commit described in [Companion MCPs](COMPANION_MCPS.md). |
| PhotoCraft reports `engine_failed` or `unknown_command` | A command name or parameter is not in that PhotoCraft version's catalogue; the report names the failing command. |

## Building, testing and scripts

| Symptom | Fix |
| --- | --- |
| `cargo` cannot link on Windows | Install Visual Studio Build Tools with C++ support, then reopen the terminal. |
| `python` not found | Install Python 3.12+; the harnesses use the standard library only. |
| `scripts/vpinball_docs.py --check` fails offline | Pass `--source <local vpinball docs folder>` at the pinned commit, or allow the script's pinned text download. |
| `scripts/tool_inventory.py` reports a mismatch | The docs counts (README, CAPABILITIES, TOOL_REFERENCE) and the server's registered tools disagree; update the docs or find the missing tool. |
| A smoke or integration test is skipped | Optional tools (player, Blender, PhotoCraft) are absent; those tests skip rather than fail. Public CI runs without them. |
| Integration tests are slow | The full suite builds many private fixtures; run one test file (`cargo test --test <name> --locked`) or `python tests/smoke.py` against a release build. |

## Release workflow

| Symptom | Fix |
| --- | --- |
| Package step says the version is not a beta | `scripts/release_package.py` accepts only explicit `0.x.y-beta.n` versions matching `Cargo.toml`; update `VERSION` in `.github/workflows/release.yml` together with `Cargo.toml`. |
| The tag already exists | Beta tags are immutable; use the next `0.x.y-beta.n+1`. |
| The publish job refuses | `publish=true` requires `acceptance_reviewed=true`; complete the gates in [Releasing](https://github.com/ajbergh/vpx-mcp/blob/main/internal/RELEASING.md) first. Run validation-only with `publish=false`. |

## Reporting a problem

Open an issue with the version (`vpx-mcp --version`), platform, the client, the
tool or command, the coded diagnostic (never private table content) and what you
expected. Security issues go through [SECURITY.md](../SECURITY.md) instead.
