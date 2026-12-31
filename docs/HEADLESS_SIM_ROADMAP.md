# Headless Simulation Roadmap and Plan (vpx-mcp coordination)

Status: roadmap and integration plan for consuming the new `vpinball -HeadlessSim` engine runner. Phase 1 CLI runner (`--headless-sim`), Phase 2 receipt validation/reporting and Phase 3 gated MCP runtime tools are implemented; the manual real-engine integration test remains open.

Companion engine roadmap: `ajbergh/vpinball` `docs/HeadlessSim.md`.

## Goals

- Let vpx-mcp CLI tooling run fast, deterministic, display-less table tests through `vpinball -HeadlessSim <spec.json>`.
- Preserve the default MCP server's no-execution boundary: no runtime launching unless explicitly opted in.
- Keep receipts honest: a headless-sim receipt proves engine/script/physics/light-state execution, not rendering, captures, controller emulation or full player compatibility.

## Engine contract (vpinball)

The engine adds `-HeadlessSim <spec.json>` with a `vpxsim/1` JSON-lines protocol on stdout:

- Events: `start`, `ready`, `state`, `marker`, `script_error`, `action`, `done`.
- State snapshots: stable ball IDs/position/velocity, flipper angle/coil state, light runtime state/intensity/filament temperature, and `VPXSim.SetState` script values.
- Actions: timed input actions (`LeftFlipper`, `RightFlipper`, `LaunchBall`, `StartGame`, …), `ball.create`, `script.call`, `script.eval`, `snapshot`.
- Driver scripts are appended to the effective table script via the spec's `scripts` list and can call `VPXSim.SetState`, `VPXSim.Emit` and `VPXSim.Abort`.
- v1 plugin policy: no plugins by default (`plugins: []`); controller/plugin-dependent tables fail clearly or remain on `--player-session`.
- Exit codes: `0` completed, `1` script/runtime failure or abort, `2` invalid spec/table/config, `3` duration/step/timeout limit.

## vpx-mcp changes

### Phase 1 — CLI runner (`--headless-sim`)

Add `src/headless_sim.rs` and dispatch `--headless-sim` in `src/main.rs`:

```text
vpx-mcp --headless-sim --request <session.json> \
        [--json <fresh report.json>] \
        [--runtime-request <fresh receipt.json>] \
        [--out-root <folder>] [--help]
```

- New opt-in gate: `VPX_ENABLE_HEADLESS_SIM=1` (separate from `VPX_ENABLE_PLAYER_SESSION=1`).
- Resolve engine from `VPX_PLAYER_EXE`; resolve table under `VPX_TABLES_ROOT`; copy table/sidecars/driver files into a fresh working directory under `VPX_OUTPUT_ROOT`; never write source tables.
- Generate isolated `-Ini`/`-PrefPath` and the engine spec JSON.
- Step mapping:
  - `key_down`/`key_up` → engine `input` actions (`VPXAction` names).
  - `ball_inject` → native `ball.create`.
  - `self_driver`/`self_driver_file` → engine `scripts`; generated drivers use `VPXSim.SetState`/`Emit` rather than `Scripting.FileSystemObject` log markers.
  - `wait` → timing/action scheduling; `wait_log` → wait on `marker`/`script_state` events.
  - `capture` → rejected in v1 with a clear message (headless has no renderer; use `capture`/`--player-session`).
  - `switch_pulse`/`expect_switch`/`expect_coil` → only with a controller/driver; otherwise fail closed or fall back to `--player-session`.
  - `expect_*` and `stuck_ball` are evaluated in vpx-mcp from the JSONL state/ball timeline.
- Spawn `<exe> -HeadlessSim <spec>`, parse `VPXSIM` lines with protocol version and size/event caps, enforce timeout and process-tree cleanup.
- Emit a bounded `HeadlessSimReport` (table/hashes, engine exe/version/build, command line, result, exit code, duration, steps results, script errors, timeline/observations, final state, findings, raw `sim.jsonl` path, notes, receipt).
- Extract shared working-copy/process/termination helpers from `player_session.rs`/`runtime_pool.rs` into `src/runtime_common.rs`; fix the missing opt-in check in `runtime_pool::cli` while there.

### Phase 2 — Receipts and reporting

Extend `src/runtime_receipt.rs` (implemented):

- Add `source: "headless_sim"` with simulation evidence (protocol version, engine version/build, duration, frames/physics steps, seed, snapshot counts, script errors).
- Do not accept a headless-sim receipt as a `player` receipt: capture/rendering/controller/NVRAM claims remain rejected or `not_applicable`.
- Mark reports clearly: engine/simulation evidence only, not full player/rendering compatibility.
- Add `tests/headless_sim.rs` with a stub engine emitting synthetic `VPXSIM` streams so CI never launches real VPX.
### Phase 3 — Opt-in MCP runtime tools (implemented)

Default MCP server remains no-execution. Add gated runtime tools only when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set:

- `vpx_headless_sim_run` — bounded scenario run on a disposable table copy, engine from `VPX_PLAYER_EXE` only, outputs under `VPX_OUTPUT_ROOT`, timeout/cancel; returns report/receipt and raw JSONL path.
- `vpx_headless_sim_read` / `vpx_headless_sim_validate` — read-only report/receipt access under `VPX_OUTPUT_ROOT`.
- Add the gated `runtime` tool profile in `src/tool_profiles.rs` and update `src/server.rs`, `src/capabilities.rs`, `SECURITY.md`, `README.md`, `docs/CLI_REFERENCE.md`, `docs/TOOL_REFERENCE.md`, `docs/WHAT_CAN_I_DO.md`, and env tables.
- Keep all runtime tools absent from the default tool registry and test that behavior.
- MCP runbook for enabling both gates, running a real table with `vpx_headless_sim_run` and validating the receipt with `vpx_headless_sim_validate`: [Headless simulation MCP runbook](HEADLESS_SIM_RUNBOOK.md).

## Milestones

1. Engine M1 (`-HeadlessSim` loads and steps without display) lands in vpinball.
2. vpx-mcp Phase 1 CLI runner + stub-engine tests. (implemented)
3. vpx-mcp Phase 2 receipts/reporting, then manual real-engine integration test on a test table. (receipt validation/reporting implemented; manual real-engine test open)
4. vpx-mcp Phase 3 opt-in MCP tools and policy docs. (implemented)

## Settled decisions

- Headless launch uses a dedicated `VPX_ENABLE_HEADLESS_SIM=1` opt-in; `--player-session` keeps `VPX_ENABLE_PLAYER_SESSION=1`.
- `capture` steps are not supported by headless sim v1; use existing capture/player-session paths.
- MCP runtime tools are gated behind both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1`, absent from the default registry, and strictly opt-in; the default server stays static/read/plan/apply-only.
