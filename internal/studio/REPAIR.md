# MA-08 bounded Studio repair driver

`vpx-mcp --studio repair --root <copy> --request <root-relative-json>` runs targeted design repairs from a durable ledger. It never promotes a candidate to the published Studio run root.

## Request

```json
{
  "schema_version": 1,
  "design": "machine.json",
  "tasks": [{"id": "layout", "owner": "director", "max_attempts": 3}],
  "findings": [{"id": "reversed_gate", "task_id": "layout", "changed_inputs": ["component:layout"]}],
  "budget": {"max_wall_seconds": 300, "max_resource_units": 32, "max_attempts_per_finding": 3},
  "max_attempts_per_call": 1
}
```

Finding IDs match `layout_check` issue codes. `max_attempts_per_call` is optional and supports resumable host scheduling.

## Evidence and safety

- Every attempt uses the existing `--repair-plan` allowlisted edit logic for the targeted finding (`reversed_gate`, `invalid_pivot`, `narrow_lane`, `overlapping_colliders`).
- Each candidate design is compiled in a fresh directory under `runs/repair-staging`; compilation, parse and layout reports produce the real candidate digest and regression assessment. No caller-supplied assessment or digest is accepted.
- Compiled candidate bytes are retained under `runs/repair/candidates/<sha256>.vpx`; the best passing design is kept in `runs/repair/best-design.json`.
- The ledger lives at `runs/repair/repair-ledger.json`. Restarting after an interruption abandons a pending attempt and resumes from the same state. Re-running a settled request does not duplicate attempts.
- The default limit stops after two consecutive non-improving attempts or the configured attempt budget. Unresolved findings are reported explicitly.

## Synthetic verification

`tests/studio_repair.rs` covers a seeded reversed gate that is repaired and compiled through staging, best-candidate preservation and idempotent re-run, and an unsatisfiable `outside_bounds` finding that is rejected twice, rolls back to the baseline candidate, and terminates bounded across restart. No live player or playable-table claim is involved.
