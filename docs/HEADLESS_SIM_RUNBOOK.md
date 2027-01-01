# Headless simulation MCP runbook

This runbook walks through enabling the gated MCP runtime tools, running a real table through `vpx_headless_sim_run`, and validating the generated `source: "headless_sim"` receipt with `vpx_headless_sim_validate`.

The tools are **off by default**. They are registered only when **both** `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set before the MCP server starts. The default MCP server remains no-execution.

A headless simulation proves engine/script/physics/light-state execution only. It is not a render, screenshot, capture, controller/NVRAM or full player compatibility test; every response keeps `runtime_tested: false`.

## Prerequisites

1. **A trusted table** inside `VPX_TABLES_ROOT`. Use a disposable/test copy, never an untrusted table.
2. **The vpinball engine build with `-HeadlessSim`** (engine M1 or newer). Point `VPX_PLAYER_EXE` at that executable. The request cannot supply an executable path.
3. **An existing output root** `VPX_OUTPUT_ROOT` that is disjoint from `VPX_TABLES_ROOT`. It receives disposable working copies, `report.json`, `runtime.json`, and raw `sim.jsonl`.
4. **An MCP client** that starts `vpx-mcp` with environment variables configured. Change environment values in the server configuration and restart/reconnect the server; the tool registry is built at startup.
5. For initial real-engine smoke tests, prefer a table without controller/plugin dependencies. Engine M1 is display-less and may emit balls-only state; `capture` steps are rejected, and controller/switch/coil steps fail closed.

## Step 1 — Prepare folders and environment

Example layout:

```text
C:/vpx-lab/
  tables/          <- VPX_TABLES_ROOT (contains MyTable.vpx)
  out/             <- VPX_OUTPUT_ROOT (existing, separate folder)
```

PowerShell:

```powershell
$lab = "C:\vpx-lab"
New-Item -ItemType Directory -Force "$lab\tables", "$lab\out" | Out-Null

# Only for servers started from this shell. Prefer your MCP client's env config.
$env:VPX_TABLES_ROOT = "$lab\tables"
$env:VPX_OUTPUT_ROOT = "$lab\out"
$env:VPX_PLAYER_EXE = "C:\VPX\VPinballX_GL64.exe"  # must support -HeadlessSim
$env:VPX_ENABLE_HEADLESS_SIM = "1"
$env:VPX_ENABLE_RUNTIME_MCP = "1"
$env:VPX_TOOL_PROFILES = "runtime"                 # optional: expose only the 3 tools
```

POSIX shell equivalent:

```sh
mkdir -p "$HOME/vpx-lab/tables" "$HOME/vpx-lab/out"
export VPX_TABLES_ROOT="$HOME/vpx-lab/tables"
export VPX_OUTPUT_ROOT="$HOME/vpx-lab/out"
export VPX_PLAYER_EXE="/path/to/vpinball-headless-sim-build"
export VPX_ENABLE_HEADLESS_SIM=1
export VPX_ENABLE_RUNTIME_MCP=1
export VPX_TOOL_PROFILES=runtime
```

MCP client configuration example (values must be strings; both gates are required):

```json
{
  "mcpServers": {
    "vpx-mcp-headless": {
      "command": "C:/path/to/vpx-mcp.exe",
      "env": {
        "VPX_TABLES_ROOT": "C:/vpx-lab/tables",
        "VPX_OUTPUT_ROOT": "C:/vpx-lab/out",
        "VPX_PLAYER_EXE": "C:/VPX/VPinballX_GL64.exe",
        "VPX_ENABLE_HEADLESS_SIM": "1",
        "VPX_ENABLE_RUNTIME_MCP": "1",
        "VPX_TOOL_PROFILES": "runtime"
      }
    }
  }
}
```

`VPX_TOOL_PROFILES=runtime` is optional; with `full` or unset, the three runtime tools are added to the available inventory only when both gates are set. Other profiles never include them.

## Step 2 — Confirm the tools are available

List tools through your MCP client. The runtime profile should expose exactly:

- `vpx_headless_sim_run` (non-read-only: launches the engine on a disposable copy and writes artifacts under `VPX_OUTPUT_ROOT`)
- `vpx_headless_sim_read` (read-only)
- `vpx_headless_sim_validate` (read-only)

If they are absent:

- confirm **both** `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are visible to the server process;
- confirm you restarted/reconnected the MCP server after changing env;
- confirm `VPX_TOOL_PROFILES` is `runtime` or `full`/unset.

## Step 3 — Run a real table

Place the trusted table at `$VPX_TABLES_ROOT/MyTable.vpx`. Start with a wait-only smoke scenario so engine M1 action limitations cannot hide the basic run result:

```json
{
  "name": "vpx_headless_sim_run",
  "arguments": {
    "path": "MyTable.vpx",
    "id": "real-table-smoke",
    "simulation": {
      "duration_ms": 2000,
      "frame_ms": 16.6667,
      "physics_step_ms": 1,
      "seed": 1,
      "script_timeout_ms": 1000,
      "stop_on_script_error": true,
      "sampling_every_ms": 100,
      "sampling_include": ["balls", "flippers", "lights", "script"],
      "plugins": []
    },
    "timeout_ms": 30000,
    "steps": [
      { "id": "settle", "kind": "wait", "ms": 1000 }
    ]
  }
}
```

Notes on the request:

- `path` is relative to `VPX_TABLES_ROOT`, has no parent traversal, and must be an existing `.vpx` file.
- `physics_step_ms` must be `1`; `simulation.plugins` must be empty in v1.
- `timeout_ms` bounds the engine process; on expiry the process tree is terminated.
- Supported steps: `key_down`/`key_up`, `ball_inject`, `wait`, `wait_log`, `expect_ball`, `stuck_ball`. `capture` is rejected (no renderer); controller/switch/coil steps fail closed.
- `self_driver`/`self_driver_file` and action steps are written to the engine spec. On engine M1 action execution or the `VPXSim` bridge may be spec-only; check response `notes` and `action_events`. Injected diagnostics make the validation verdict `simulation_diagnostic` rather than `simulation_verified`.

Expected response shape (paths are relative to `VPX_OUTPUT_ROOT`; the working-directory suffix is generated fresh):

```json
{
  "schema_version": 1,
  "work_dir": "headless-sim/MyTable-12345",
  "report_path": "headless-sim/MyTable-12345/report.json",
  "receipt_path": "headless-sim/MyTable-12345/runtime.json",
  "sim_jsonl": "headless-sim/MyTable-12345/harness/sim.jsonl",
  "report": {
    "id": "real-table-smoke",
    "result": "completed",
    "runtime_tested": false,
    "receipt": { "source": "headless_sim" }
  },
  "receipt": {
    "source": "headless_sim",
    "protocol": "vpxsim/1"
  },
  "validation": {
    "verdict": "simulation_verified",
    "issues": [],
    "runtime_tested": false
  },
  "runtime_tested": false,
  "note": "Headless simulation evidence only ..."
}
```

The source table is only read; the run uses a disposable copy under `VPX_OUTPUT_ROOT/headless-sim/...`.

## Step 4 — Validate the receipt with `vpx_headless_sim_validate`

Pass the `receipt_path` returned by the run (still relative to `VPX_OUTPUT_ROOT`):

```json
{
  "name": "vpx_headless_sim_validate",
  "arguments": {
    "path": "headless-sim/MyTable-12345/runtime.json"
  }
}
```

Expected validation result:

```json
{
  "schema_version": 1,
  "path": "headless-sim/MyTable-12345/runtime.json",
  "verdict": "simulation_verified",
  "issues": [],
  "runtime_tested": false,
  "validation": {
    "source": "headless_sim",
    "verdict": "simulation_verified",
    "issues": [],
    "runtime_tested": false,
    "not_applicable": [
      "rendering",
      "captures",
      "controller_emulation",
      "nvram",
      "full_player_compatibility"
    ]
  },
  "note": "Headless simulation evidence only ..."
}
```

Verdict meanings:

- `simulation_verified`: completed with no validation issues and no injected diagnostics (engine/script/physics evidence only).
- `simulation_diagnostic`: completed with no validation issues but injected diagnostics were present (driver/actions/observations); still simulation evidence only, not an unmodified player replay.
- `rejected`: one or more issues, for example `timeout`, `crash_observed`, `simulation_failed`, `protocol_error`, `assertion_failed`, stale hashes, or missing events. Inspect `issues` and `validation`.

`runtime_tested` is always `false` for headless receipts. A clean result does not certify rendering, screenshots/captures, controller/NVRAM emulation or full player compatibility.

## Optional — inspect artifacts

Read the generated report or runtime-receipt document with `vpx_headless_sim_read`:

```json
{
  "name": "vpx_headless_sim_read",
  "arguments": {
    "path": "headless-sim/MyTable-12345/report.json"
  }
}
```

It returns `kind` (`report`, `runtime_request` or `receipt`), `document`, extracted `receipt`, `runtime_tested: false` and a note. Paths must be relative under `VPX_OUTPUT_ROOT`; absolute paths, traversal, symlink/reparse components, non-regular files and files over 8 MiB are refused.

The raw protocol stream is at `sim_jsonl` (for example `headless-sim/MyTable-12345/harness/sim.jsonl`). It is newline-delimited `VPXSIM {json}` output, not a single JSON document; inspect it with a text tool or shell, for example:

```powershell
Get-Content "$env:VPX_OUTPUT_ROOT\headless-sim\MyTable-12345\harness\sim.jsonl" -TotalCount 5
```

```sh
head -n 5 "$VPX_OUTPUT_ROOT/headless-sim/MyTable-12345/harness/sim.jsonl"
```

CLI validation of the same document is also available for diagnostics:

```powershell
Get-Content "$env:VPX_OUTPUT_ROOT\headless-sim\MyTable-12345\runtime.json" -Raw |
  & C:\path\to\vpx-mcp.exe --runtime-receipt
```

## Troubleshooting

| Symptom | Check / fix |
| --- | --- |
| Runtime tools missing from `tools/list` | Both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` must be in the server's environment; restart the server; use `VPX_TOOL_PROFILES=runtime` or `full`/unset. |
| Tool error mentions `VPX_OUTPUT_ROOT` | Create the directory first and keep it disjoint from `VPX_TABLES_ROOT`. |
| Tool error mentions `VPX_PLAYER_EXE` or engine executable | Set `VPX_PLAYER_EXE` to an existing executable candidate that supports `-HeadlessSim`; requests cannot override the executable path. |
| `Cannot resolve table` / table validation error | Put the `.vpx` under `VPX_TABLES_ROOT` and pass a clean relative path such as `MyTable.vpx`. |
| `capture` step rejected | Headless simulation has no renderer; use `capture`/`--player-session` for screenshots. |
| Controller/switch/coil step rejected | v1 policy has no plugins/controllers and fails closed; use `--player-session` for controller checks. |
| Run result `timeout` / validation `rejected` | Increase `timeout_ms`/reduce simulation duration; inspect `notes`, `report`, and raw `sim.jsonl`. |
| Run result `completed` but actions were not observed | Engine M1 may emit balls-only state and may not execute actions/`VPXSim` bridge; check `notes`/`action_events`. The run is still valid simulation evidence, not gameplay certification. |
| `vpx_headless_sim_validate` refuses a file | It expects a `{schema_version, scenario, receipt}` runtime receipt document with `source: "headless_sim"`; report `report.json` files and player receipts are refused. |
| Receipt rejected with stale hashes/issues | Regenerate the run/receipt from the current table instead of editing the document; inspect `validation.issues`. |
| Read/validate rejects a path | Use a relative path under `VPX_OUTPUT_ROOT`; symlink/reparse paths, non-regular files and files over 8 MiB are refused. |

## Cleanup and handling

- Working directories and artifacts are retained under `VPX_OUTPUT_ROOT/headless-sim/...` so you can read/validate them later. Delete them when done.
- Keep `VPX_OUTPUT_ROOT`, `report.json`, `runtime.json` and `sim.jsonl` private; do not commit tables, ROMs, logs or generated artifacts.
- Treat the configured engine executable and dependencies as trusted local software. The runtime gates are opt-in controls, not an OS sandbox, memory limit or untrusted-table sandbox.
