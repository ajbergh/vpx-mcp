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

The importer matches a scenario step to a receipt event with the same name; a
step is only as strong as how the worker recorded it. This is the honest mapping
for this session:

| Step | Meaning | What backs it here |
| --- | --- | --- |
| `launch_table` (input) | the player process was started with the candidate | worker log |
| `player_window_visible` (observation = 1) | a main window titled `candidate.vpx - Visual Pinball` appeared 1.5 s after launch | `MainWindowTitle` poll |
| `script_error_dialog_absent` (observation = 1) | no window with a script-error/VBScript/error title existed ~8 s in | window enumeration |
| `playfield_rendered` (observation = 1) | the worker's screen capture had more than 50 distinct sampled colours | **weak**: that capture (`worker-render.png`, not committed) showed the desktop, not the player, so the colour count measures the desktop |
| `flipper_left_down` / `flipper_left_up` (input) | Left Shift down and up were injected | **delivery unverified**: the player was not the foreground window and the candidate had no script trace |
| `flipper_right_down` / `flipper_right_up` (input) | Right Shift down and up were injected | as above |
| `plunger_key_down` / `plunger_key_up` (input) | Space down and up were injected | as above, and Space is not the plunger in 10.9 (see below) |
| `still_running` (observation = 1) | the process was alive ~13 s after launch, then terminated by the worker | process handle |

A separate probe in the same maintainer session (same candidate, `-Play`, screen
capture 12 s and 20 s after launch) **did** show the rendered playfield: pink
playfield, both flippers, the scoring target, the shooter lane wall and a ball
resting near the bottom. That capture was not part of the receipt and is not
committed.

## Result

`--runtime-receipt` with `scenario.json` and `receipt.json` returned
`verdict: replay_verified`, `issues: []`, `runtime_tested: true`, all eleven steps
matched inside their deadlines, and recorded
`minimum_player_build: 7328`, `scenario_player_build: 7328`,
`receipt_player_build: 7482`. The importer output is `report.json`.

`replay_verified` means the receipt matches the scenario it is checked against; it
does not upgrade the evidence behind an observation. Read the table above with
that in mind.

`request.json` is the same scenario and receipt combined into the single request
document the importer reads on stdin, so the whole evaluation re-runs offline
without a player:

```powershell
Get-Content examples/runtime/strip-boot-and-input/request.json -Raw |
  ./target/release/vpx-mcp.exe --runtime-receipt
```

That command exits `0` and reproduces `report.json` field for field.

## Limits of this receipt

- It shows that the compiled candidate loads in Visual Pinball 10.9 build 7482,
  that the player keeps running and creates its window, and that no script-error
  dialog appeared. Rendering is shown by the separate probe capture, not by this
  receipt.
- It does **not** show that key input reached the player, and it says nothing
  about the ball: the candidate had no script-side trace and the worker only knew
  what the screen showed.
- No score, drain, trough, second-ball, physics or sound observation exists for
  this build, hardware or table, and the licensed VPW tables were not played in
  this session.
- Later probes in the same session (recorded in
  `docs/VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md`) added the script-side trace and
  showed both what a real session needs and that the generated strip still has
  gameplay defects; they are not part of this receipt.
- The `machine.json` in this folder is the design used for that session. The
  strip compiler now refuses it (`the ball release kicker 'kicker.release' sits
  at y = 1950, which is not above the plunger at y = 1780`, fixed in
  [#62](https://github.com/ajbergh/vpx-mcp/pull/62)), so this candidate digest can
  no longer be produced by the current compiler. A session with the corrected
  design is the next step.
- The worker (a PowerShell script that launches the player, samples windows and
  sends keys) lives outside the repository; it is environment-specific and is not
  an MCP tool. Process launch remains outside the server.

## What later probes in the same session established

These were measured on the same workstation with scratch copies only; they are
recorded here because they change how a worker must be written.

- **Focus.** `Start-Process` did not make the player the foreground window on this
  desktop; `WScript.Shell.AppActivate` returned `True` without changing the
  foreground window, and `SetForegroundWindow` alone was a no-op. An ALT key tap
  followed by `SetForegroundWindow` did bring `candidate.vpx - Visual Pinball` to
  the foreground, and only then did screen captures show the playfield.
- **Script key codes in 10.9.** `LeftFlipperKey`, `RightFlipperKey` and
  `PlungerKey` print `65536`, `65537` and `65546`; they are `0x10000 | actionId`
  (vpinball `ScriptGlobalTable.cpp`). Measured with the same candidate plus a
  script trace: Left Shift with scan code `0x2A` delivers `65536`; Right Shift
  needs its explicit scan code `0x36` (without it the player delivered `65536`
  again); **Enter (`0x0D`/`0x1C`) delivers `65546`**, because 10.9 maps the
  `LaunchBall` action to `SDL_SCANCODE_RETURN`. Space delivers `65549`, which is
  the centre-nudge action in 10.9, not `PlungerKey`.
- **Telemetry.** The 10.9 script host supports `CreateObject("Scripting.FileSystemObject")`
  and `GetCustomParam(1)`, which returns the value of the player's `-c1` argument.
  A candidate can therefore write a timed trace to a worker-chosen path without
  changing its behaviour when `-c1` is absent.
