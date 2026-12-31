# MA-05 specialist pilot

The Director ran the generated practice workspace on 30 December 2026 against `78381dd`. The snapshot was `036b8f89b2cf61e5d3ae4b53bc37cfa803452f80788b626f81820c9a547435ae`. Agent work intervals below come from specialist records in UTC. Floor times to the recorded whole second.

| Role | Started | Finished | Work returned |
| --- | --- | --- | --- |
| Ramp | 23:16:29 | 23:17:49 | Leased ramp and return recipes, clearance check and deliberate conflicting entrance |
| Flippers | 23:17:36 | 23:19:18 | Leased flipper recipes, both sweep envelopes and input-response expectations |
| Independent QA | 23:18:19 | 23:19:47 | Static negative and corrected layout results from disposable design copies |
| Inserts | 23:18:37 | 23:19:05 | Three registered insert recipes and group membership |
| GI | 23:19:34 | 23:19:56 | Two placeholder point-zone recipes |

Ramp and flipper work overlapped for 13 seconds. The five assignments shared the host's worker slots. The remaining roles started as slots became available. CI integration tests use deterministic proposals and do not count as worker assignments.

## Reproduce the pilot

1. Copy the generated practice workspace into a private work directory. Run `--studio tasks init <copy>` and retain `--studio snapshot --root <copy>` as the consultant input for each specialist. Use the [coordination procedure](COORDINATION.md) to claim each component and supply only its authorized inputs and output file. Have the independent QA worker use a separate immutable copy for the [QA cases](PILOT_QA.md).
2. Publish the baseline with `--studio assemble --root <copy>` and retain its publication reference. Validate specialist proposals, then use `tasks proposals` to write their combined JSON array. For the conflict trial the ramp proposal moves `PracticeRamp.points[0]` from `[290,1430]` to `[340,1600]`, inside the left flipper sweep. Keep the flipper, insert and GI inputs fixed.
3. Assemble the validated proposals. Expect `overlapping_colliders` for `FlipperLeft` and `PracticeRamp` and compare the active pointer with the baseline. Independent QA should also record the separate-elevation observation between the ramp and return.
4. The Director revises the registered ramp entrance to `[310,1430]` in `components/ramp.json` and runs `tasks refresh`. Expect only `ramp` to be reassigned. Attempt a replay using the old ramp token, then claim the corrected revision, submit and validate the updated ramp proposal, export the validated set, assemble it and record integration for each component. Compare the surviving insert proposal with its original submission.

## Observed outcome

The first integration attempt exposed a role-label mismatch in two proposals. The journal rejected the worker names `pilot-inserts` and `pilot-gi` when used as component owners. The specialist corrected both labels and the Director resumed from the existing validated flipper task. The claim command now returns the component owner alongside the worker name.

The conflict build exited 2 and preserved the baseline publication byte-for-byte. The Director's layout revision reassigned only the ramp and fenced its old token. The insert proposal survived unchanged. Assembly then published revision `29041c16e9f4b2777ab80171d25abbdaee06413736f25961371bdd242d02f381` and candidate `07da1b0b819cbc8d95d34c6ee812d0cebf36130e00a0c8d0f431407cd7359c41`. All four component tasks reached `integrated`. Independent QA observed the expected separate-elevation finding on the corrected static layout and no flipper overlap. Ramp-to-return connectivity and physics remain pending player observation.

The timings establish actual overlap and record the pilot's retries and intervention. They do not measure a speedup against a one-worker control or establish the final visual and live gates.
