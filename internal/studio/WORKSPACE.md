# Studio workspace contract

Run `vpx-mcp --studio snapshot --root fixtures/studio/practice` to print the generated workspace snapshot. The command reads `studio.json` by default and accepts another rooted relative filename with `--manifest`. A rejected snapshot exits 2 and leaves the project unchanged.

## Manifest and documents

`StudioManifest` is strict JSON with `schema_version: 1`. Unknown fields and unsupported versions fail closed. `layout` names the machine design JSON; `components`, `assets`, and `scenarios` map stable IDs to files; `run_root` names local run state. All manifest paths are relative to the workspace root. Reject absolute paths, parent traversal, device/alternate-stream paths, symlink or reparse-point traversal, and case-folded duplicate names on Windows. Validate every referenced file before accepting a snapshot; a missing input rejects the whole load.

Component documents are strict schema version 1 with `owns`, `reads`, and `devices`. Ownership and read names use the frozen logical IDs or dependency-key convention. Each `devices` value must deserialize as one supported typed device declaration; unknown device kinds and malformed/non-finite numeric fields fail the load. The loader, rather than the raw `Component` type, performs this per-value validation.

The normalized dependency keyspace is:

- `layout`
- `component:<component-id>`
- `asset:<asset-id>`
- `scenario:<scenario-id>`

`Snapshot::input_digests` is a `BTreeMap` over these keys. Revision and dependency digests must be derived from deterministic normalized content and input bytes, not filesystem enumeration order or timestamps. Manifest/component/proposal maps serialize in key order. Arrays retain their declared order. Reject duplicate ownership and conflicting declarations during loading or proposal validation.

`Proposal` is strict schema version 1. It names a task and attempt, owner, base revision, dependency digests read, owned IDs, bounded changes, asset digests, checks, and assumptions. The validator checks version, base revision, declared ownership, current read dependencies, and asset digests before staging. A stale or unauthorized proposal is rejected without modifying accepted workspace state.

## Practice fixture mapping

The generated manifest in `fixtures/studio/practice/studio.json` binds the Director-owned `layout.json`, component recipes, the original texture and the practice scenario. The scenario records its coordinate convention, bounds, provenance and ramp entrance change. The original `machine.json` remains the MA-01 full-compile control.

## Run-state boundaries

Keep source inputs immutable. Under the configured local `run_root`, separate per-task/per-attempt staging from published revisions, for example:

```text
run_root/
  staging/<task-id>/<attempt>/
  revisions/<revision-digest>/
```

Stage and validate all proposal outputs before publication. Publish one complete revision atomically; on any validation or write failure, leave the prior published revision intact and remove or quarantine only that attempt's staging. Never allow a proposal to choose an output path outside its assigned staging root. Run roots, private assets, captures, and local runtime evidence are not fixture inputs and must not be committed.

## MA-02 acceptance checks

`cargo test --locked --test studio_snapshot` exercises repeatable normalized snapshots and a targeted asset-digest change, rejects incompatible manifests, missing assets, path escapes, linked inputs, Windows case-folded directory collisions, and non-finite geometry, and checks that the loader creates no run state. Proposal validation and publication are downstream operations.
