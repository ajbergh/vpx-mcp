# MA-07 bounded runtime practice profile

Status: deterministic offline recipe and seeded importer inputs. These files are not player receipts and make no claim that the practice table has been played.

## Scope and contract

Bind the scenario template to the candidate and effective-script SHA-256 values produced by the Director for the specific attempt. Keep player build/platform from the actual worker request. The zero digests and build in the fixtures are test placeholders only. Use one bounded run of at most 30 seconds, with a fresh output root, and do not treat a planned input as delivered motion evidence.

The worker should emit these exact scenario events in order:

| Kind | Name | Meaning |
| --- | --- | --- |
| input | `flipper_left_down`, `flipper_left_up` | Left flipper key press and release recorded by the worker |
| observation | `left_flipper_motion` = 1 | Script-side trace observed left flipper movement after the input |
| input | `flipper_right_down`, `flipper_right_up` | Right flipper key press and release recorded by the worker |
| observation | `right_flipper_motion` = 1 | Script-side trace observed right flipper movement after the input |
| observation | `ramp_traversal` = 1 | Ball trace observed entry at the `PracticeRamp` lower endpoint and travel to its upper endpoint |
| observation | `return_arrival` = 1 | Ball trace observed exit from `RampReturn` at its lower endpoint after ramp traversal |

An observation event means the trace source explicitly recorded the condition. A screenshot, planned key, or declared geometry is not a substitute. Keep trace timestamps monotonic and within the scenario deadlines. The result is a bounded practice report for this candidate and trace only; it is not general playability evidence.

## Provenance

Use `source: "player"` only for a receipt written from a worker's player session. Use `source: "mock"` for synthetic fixture data; the importer must reject it as evidence. `injected_diagnostics: true` marks worker-injected scripted diagnostics and produces `diagnostic_replay` even when all named steps match. It does not mean the motion occurred. A passing evidence-shaped report requires `source: "player"`, `injected_diagnostics: false`, matching candidate/script digests, and all input and observation events; the seeded passing file is still synthetic fixture data and is not live evidence.

## Seeded cases

`fixtures/studio/practice/runtime/scenario.json` is the common plan. Each `cases/*.json` file is a complete importer request for offline deterministic checking:

| Case | Expected distinction |
| --- | --- |
| `no_observations.json` | Synthetic (`source: mock`), no observations, and therefore not runtime evidence |
| `timeout.json` | Synthetic timeout receipt; the timeout issue is present alongside synthetic-source rejection |
| `input_without_motion.json` | Synthetic inputs exist but motion/ramp observations do not; injected diagnostics are explicitly marked and cannot imply motion |
| `missed_return.json` | Both flippers and ramp traversal are observed, but return arrival is missing |
| `passing_trace.json` | All exact inputs and observations match; step matching is complete, while the overall report remains rejected as synthetic |

The cases test report classification and matching only. The worker must supply genuine events and provenance for any real run.

## Studio adapter

`vpx-mcp --studio runtime-check --root <copy> --request <relative-json>` binds the request to the current published candidate SHA-256 and embedded script SHA-256, checks the pinned practice scenario gates, excludes planned input from delivered evidence, and rejects stale candidate/script digests and unbound includes while preserving separate synthetic, injected-diagnostic and replay-verified labels. It never launches a player. Live player evidence remains pending until an operator supplies an explicitly opted-in session receipt.
