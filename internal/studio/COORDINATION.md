# Studio task journal

Run the following commands against a disposable copy of `fixtures/studio/practice`. The task CLI reads `studio.json` from that copy. The first four components are `ramp`, `flippers`, `inserts`, and `gi`.

```powershell
$engine = 'target/debug/vpx-mcp.exe'
& $engine --studio tasks init $project
& $engine --studio tasks status $project
$lease = & $engine --studio tasks claim $project ramp worker-ramp 1800 | ConvertFrom-Json
```

The worker writes one schema-v1 proposal beneath the project. Set `task_id` to `ramp`, take `owner`, `attempt` and `base_revision` from the lease, and use `$lease.input_digests` as `read_dependencies`. Here `owner` identifies the component and `worker` identifies the specialist. Copy the exact `owns` set from its component and replace that complete device set. Use the lease token to submit and validate the proposal. Use a distinct submission ID per attempt. Replaying the same ID and exact data returns the recorded result.

```powershell
& $engine --studio tasks submit $project ramp $lease.token ramp-attempt-1 proposals/ramp.json
& $engine --studio tasks validate $project ramp $lease.token
& $engine --studio tasks proposals $project | Set-Content -Encoding utf8 (Join-Path $project 'validated.json')
& $engine --studio assemble --root $project --proposals validated.json
& $engine --studio tasks integrate $project ramp $lease.token
```

`validate` checks scoped typed proposals. `assemble` checks the combined layout and compiler and publishes a candidate. `integrate` requires the active candidate to match the current snapshot and validated proposal set. If publication completes and the host stops before journal integration, inspect the active run and retry `integrate` using the same still-valid token. An expired token must be reclaimed and the proposal revalidated.

`tasks refresh` compares input digests and reassigns the changed dependency closure. An unchanged task keeps its claim and original base when its reads still match. Three attempts are allowed per input generation. Status inspection reads the last complete journal without creating a lock or materializing elapsed leases. The next mutating action records expiry before it acts.

Each journal operation serializes cooperating writers with a stable local OS lock. Updates replace one complete journal. Keep the run root local and private. The unit tests cover contention, fencing, recorded replay, interrupted writes and disjoint invalidation without any VPX player execution.
