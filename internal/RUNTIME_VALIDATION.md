# Controlled VPX runtime validation

This is a manual acceptance protocol, not a runtime runner. Static inspection, MAC verification, a clean parser result and a successful copy publication do not establish gameplay correctness. Do not run unknown tables or scripts.

## Preconditions

- Use a trusted, explicitly authorized test VM or isolated Windows test machine with a known Visual Pinball build and known dependencies. Snapshot the VM before testing. Disable network access if compatible with the test; do not expose personal folders, credentials, or the production table library.
- Use only generated fixtures or tables the operator owns or is licensed to use, with scripts and dependencies reviewed before execution. Do not commit tables, ROMs, extracted assets or private logs.
- Work with copies. Keep the original and approved candidate SHA-256, exact MCP revision, VPX version, OS, renderer and dependency versions in a private evidence log.
- Define a time limit and stop conditions before launch; terminate hung processes, unexpected network requests or unexpected file access. Do not enable runtime execution inside the MCP server.

## Test matrix

| Scenario | Static prerequisite | Manual runtime check |
| --- | --- | --- |
| Unedited trusted baseline | Original SHA and static report | Load in editor and launch baseline; document known existing errors |
| Numeric and typed edits | Reviewed receipt and unchanged unrelated streams | Confirm the intended property in the editor and expected behavior in a controlled session |
| Created objects and geometry | Reviewed item/point evidence and MAC | Inspect placement, shape, visibility, collisions and event wiring (if deliberately configured) |
| Static mesh import | Native hashes, bounds and preserved nonmesh records | Check scale, orientation, UVs, lighting and collision behavior against a known reference |
| Materials and collections | Catalog/reference checks and readback | Inspect rendering and collection membership; verify expected events only when configured |
| Script edit | Review exact diff and parser evidence | Exercise explicitly specified event paths without granting additional privileges |
| Sequential authoring | Complete state-chain equivalence and receipt | Compare candidate to baseline using the same machine, inputs and settings |

## Evidence and disposition

For each case record a fixture ordinal (not its filename), input/output hashes, scenario, versions, expected result, observed result, elapsed time and pass/fail/not-run. Record failures with sanitized diagnostics. Recheck original file fingerprints after the session and revert the VM snapshot when finished.

A case is passing only if its defined observations were actually made. A skipped dependency, crash or inconclusive rendering/collision observation is not a pass. Do not claim compatibility with other versions or hardware from one result. Keep the actual licensed-table and runtime evidence private unless redistribution is authorized.

No runtime execution or measured result is claimed by this protocol.
