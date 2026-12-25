# First runtime receipt: strip boot and input delivery

This is the first **real** player session recorded for the from-scratch roadmap.
It was produced on the maintainer's workstation with an explicitly authorised
Visual Pinball 10.9 launch; it is not a CI fixture.

## What ran

| Item | Value |
| --- | --- |
| Player | `D:\VPinballX-10.9.0\VPinballX_BGFX64.exe` |
| Player-reported version | `Visual Pinball v10.9.0 Beta (Rev. 7482 (60138bc76), windows BGFX 64bits)` (`-v`) |
| File version resource | `10.9.0.7441` — differs from the banner; the receipt records the build the player reports (7482) |
| Command | `-Play "<scratch>\run\candidate.vpx"` |
| Candidate | `machine.json` in this folder compiled with `--design-compile` (blank profile, 10 strip devices) |
| Candidate digest | `2b9a94ea…3d088b`, 24,576 bytes, format 1080, `mac_verified: true`, 10 reopened items |
| Effective script digest | `cf83652d…3657f1`, 1,771 bytes (the generated standalone strip script) |
| OS | Windows, desktop session, 3440×1440 |

The candidate table and the screenshots are **not** committed: the candidate is
regenerated from `machine.json`, and the screenshots show the desktop. The
maintainer's licensed tables under `D:\VPinballX-10.9.0\Tables\Example_Tables`
were hashed before and after the session and are unchanged.

## What the scenario asserts

| Step | Meaning |
| --- | --- |
| `launch_table` (input) | the player process was started with the candidate |
| `player_window_visible` (observation = 1) | a main window titled `candidate.vpx - Visual Pinball` appeared |
| `script_error_dialog_absent` (observation = 1) | no process window with a script-error/VBScript/error title existed ~8 s in |
| `playfield_rendered` (observation = 1) | a screen capture had more than 50 distinct sampled colours (the earlier probe inspected the capture visually: pink playfield, both flippers, target, shooter wall) |
| `flipper_left_down` / `flipper_left_up` (input) | Left Shift key down and up were sent to the foreground window |
| `flipper_right_down` / `flipper_right_up` (input) | Right Shift key down and up |
| `plunger_key_down` / `plunger_key_up` (input) | Space key down and up |
| `still_running` (observation = 1) | the process was alive ~13 s after launch, then terminated by the worker |

## Result

`--runtime-receipt` with `scenario.json` and `receipt.json` returned
`verdict: replay_verified`, `issues: []`, `runtime_tested: true`, all eleven steps
matched inside their deadlines, and recorded
`minimum_player_build: 7328`, `scenario_player_build: 7328`,
`receipt_player_build: 7482`. The importer output is `report.json`.

`request.json` is the same scenario and receipt combined into the single request
document the importer reads on stdin, so the whole evaluation re-runs offline
without a player:

```powershell
Get-Content examples/runtime/strip-boot-and-input/request.json -Raw |
  ./target/release/vpx-mcp.exe --runtime-receipt
```

That command exits `0` and reproduces `report.json` field for field.

## What is not claimed

- No score, drain, trough, second-ball or physics/sound observation was made:
  the candidate has no scoring instrumentation and the session only proves that
  the generated table loads in the player, renders, shows no script error and
  receives key input.
- No compatibility claim follows for other builds, hardware or tables, and the
  licensed VPW tables were not played in this session.
- The worker (a PowerShell script that launches the player, samples windows and
  sends keys) lives outside the repository; it is environment-specific and is not
  an MCP tool. Process launch remains outside the server.
