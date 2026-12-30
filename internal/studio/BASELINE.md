# VPX Studio MA-01 static baseline

## Frozen portable fixture

The generated fixture lives in `fixtures/studio/practice/`:

- `machine.json` is a typed 1080 blank-profile design with the stable device IDs `FlipperLeft`, `FlipperRight`, `PracticeRamp`, `RampReturn`, `InsertLeft`, `InsertCenter`, `InsertRight`, `GIUpper`, and `GILower`. Supporting devices provide a basic shooter and drain, a target, a trigger, a rubber, and a playfield edge.
- `playfield-texture.svg` is an original, source-only texture with registration rings and a centerline.

The geometry is an invented test layout, not a measured or playable table. `RampReturn` is an elevated enclosed subway recipe whose start follows the ramp's upper endpoint. The static layout checker can recognize their crossing at separate elevations; it cannot establish that a ball enters or exits the return lane.

## Single-worker procedure

Use one worker for the complete sequence. Keep the design read-only during each build and give every attempt a new output directory. Do not open the candidate in a player as part of this portable procedure.

1. Record the checkout revision, OS and machine, `vpx-mcp --version`, Rust toolchain, model, cache state, worker count, start/end times, retries, and every manual edit. Mark unavailable fields as unknown.
2. Check static layout and save the JSON output for the attempt:

   ```powershell
   target/release/vpx-mcp.exe --layout-check --design fixtures/studio/practice/machine.json
   ```

3. Compile the same design to a fresh local run root and retain the report and ownership manifest:

   ```powershell
   target/release/vpx-mcp.exe --design-compile --design fixtures/studio/practice/machine.json --run-root $runRoot --json $reportPath
   ```

4. For the ramp-change trial, copy `machine.json` to a separate attempt input, move the first `PracticeRamp` centerline point from `[290.0, 1430.0]` to `[310.0, 1430.0]`, and rerun layout checking and compilation into another fresh run root. Leave the texture, lights, flippers, and GI inputs unchanged. Compare normalized design and candidate reports and record the time and any human correction.
5. Report each check by evidence class. A valid generated VPX container, structural audit, and static geometry report are engineering evidence only. They do not establish appearance, physics, flipper response, ramp traversal, or gameplay.

`--design-compile` currently regenerates the full candidate from the full machine design. It does not accept component proposals or a dependency graph and does not prove that only affected work was rebuilt. A measured targeted rebuild comparison is therefore blocked until that capability exists. The ramp edit above is a repeatable full-rebuild control, not evidence of incremental invalidation.

## Observed checks

Observed with the installed `target/release/vpx-mcp.exe` (`vpx-mcp 0.3.0-beta.1`) on 2026-12-30:

| Check | Result |
| --- | --- |
| Baseline compile | Exit 0, `status=compiled`, profile `blank`, format 1080, 26 reopened game items, MAC verified, 2,198 script bytes. The ownership manifest named `candidate.vpx`; the strip audit reported no duplicate handlers or declarations, unknown-object handlers, missing handlers, or stale demo references. |
| Repeated fresh-root compile | Exit 0. Both runs had semantic snapshot SHA-256 `2b9725cbf54f44136f3f50a6ed620696740cdb6fc0e15ed26d148b20adbc4711`. Candidate container SHA-256 values differed, so compare semantic snapshots and audits rather than requiring byte-identical VPX files. |
| Static layout | Exit 3, `status=needs_evidence`. The only issue was `crossing_at_separate_elevations` for `PracticeRamp` and `RampReturn`; no overlap, narrow-lane, or outside-bounds issue was reported. The shot graph was complete and cyclic by declared topology. This is not a simulated ball path. |
| Ramp entrance change | Moving the first point to `[310.0, 1430.0]` and compiling to a fresh root exited 0, reopened 26 items, and produced a changed semantic snapshot (`66cf8e7da3bc1e56a2db9d136d414c07a5e3ba04e1db0b638642ab8dd5a60`). The entire candidate was regenerated. |
| Texture | The SVG is original and deterministic source material, but the current design compiler does not embed or bind a playfield texture. The VPX candidate therefore does not contain this requested texture. |
| Player evidence | None. No Visual Pinball process was launched and no playability or visual quality claim is made. |

The generated candidate and reports were written under the local temporary directory, not into the fixture. The machine identity, model/cache details, and elapsed benchmark time were not captured during this static verification and must be recorded before comparative trials.

## Baseline acceptance boundary

This fixture passes typed strip compilation and structural output checks. Its static layout result is `needs_evidence` for the intentional elevated ramp/return crossing. The two explicit workflow gaps are playfield-texture embedding and targeted component rebuilds. Both remain visible in the experiment record; neither is inferred from the successful candidate compile.
