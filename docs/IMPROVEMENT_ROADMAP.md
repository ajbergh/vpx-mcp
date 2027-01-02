# Improvement roadmap (field-feedback report review)

This page reviews `docs/vpx_mcp_improvement_report.md` against the current tree
and tracks which improvements are implemented, partially addressed, or deferred.

## Report accuracy notes

- Several findings in the report describe the 0.3.0-beta.2 executable used in
  the field session; parts of the current tree already address them:
  `--player-session`/`--runtime-pool` isolated runtime orchestration, opt-in
  headless simulation tools, script-lint baselines/severity overrides,
  `--assemble-validate`, reviewed batch/changeset plans, asset audits, mesh
  inspection/editing, spatial/collision queries and controller profiles already
  exist.
- Still accurate gaps after review: verify exit semantics mixed structure/MAC
  with advisory findings; geometry validation had no baseline/suppression
  controls; no table-specific doctor or `.nix`/display-hint audit; root `--help`
  did not surface vpx-mcp CLI recipes; no capture image metrics or extracted-tree
  semantic diff CLI.

## Delivered in grouped PRs

| Group | Report items | Change |
| --- | --- | --- |
| Validation signal quality | D1, D2, D14 (partial) | `verify`/`--verify-table` accept `--structure-only` and `--fail-on findings\|structure\|never`, plus a machine-greppable `STATUS` line. `--assemble-validate` and `assemble --dry-run` accept `--baseline`, `--new-only`, `--severity <code>=error\|warning\|info\|off>`, `--limit N`, print severity/code summaries and support `--json -`. |
| Discoverability and diagnostics | D4, D6, D16 (partial) | `--tasks [--json]` task quickstart, root help mention, `--doctor --show-paths`, and `--doctor-table <table>` with controller/ROM binding, `.ini`/`.nix`/`.directb2s`/`.vbs` sidecar checks, NVRAM location, ROM presence and display-hint warnings. |
| Tree diff and capture QA | D5 (metrics), D11 (tree diff) | `--tree-diff <treeA> <treeB>` semantic extracted-tree diff and `--image-metrics <image> [--reference <image>]` bounded capture QA metrics. |
| Project config and safe assembly | D16 (config) | `--init-project [--root <dir>]` creates a no-clobber `.vpx-mcp.toml`; bounded upward discovery reports effective roots/profiles/write-gate booleans in `--doctor`/`--capabilities` with environment override precedence; `--assemble-tree <tree> <out.vpx> [--force] [--backup] [--verify-roundtrip] [--json]` validates, stages, verifies MAC/structure, optionally backs up/checks round-trip and publishes atomically (see [Project configuration and safe tree assembly](PROJECT_CONFIG.md)). |
| Runtime scenario hardening | D5, D7, D17 | `--player-session` supports `handler_probes` (structural Sub-name probe injection with missing-handler validation before launch) and capture-step `forced_lamps`/`forced_gi`/`forced_solenoids`/`pov` diagnostic fields with explicit `injected_diagnostics` marker reporting. |
| Primitive and overlay QA | D8, D9 | `--primitive-validate <obj>` reports OBJ counts/bounds/pivot/degenerate faces/open edges and sibling JSON/texture references; `--overlay-objects <table.vpx> --image <playfield.png> --out <png>` renders labeled object markers over playfield art. |
| Primitive authoring import pipeline | Roadmap deferred primitive import item | `--primitive-import <file.obj> --name <name> --out-dir <tree> [--textures <dir>] [--pivot x,y,z] [--size <f>] [--rot x,y,z] [--scale x,y,z] [--bore radius,length[,axis]] [--force] [--json]` validates a bounded OBJ and writes a no-clobber extracted-tree `Primitive.<name>.json` + sidecar `.obj`, `gameitems.json`/`images.json` index updates and copied metadata/MTL textures under `images/`, applying the documented `x=x_obj, y=y_obj, z=-z_obj` VPX axis convention, pivot-to-position conversion, size/rotation fields and an optional vertex-distance hollow-bore clearance heuristic with deterministic findings and exit codes. |
| Playfield and VPMU audit | D10, D16, D18 | `--validate-playfield-image` audits image dimensions/2x scale/memory/duplicates/orphans/registration; `--vpmu-audit` runs conservative static tilt/slam, trough recovery, FrameTimer, display sidecar and rest-switch polarity checks. |
| Playfield and VPMU audit | D10, D16, D18 | `--validate-playfield-image` audits image dimensions/2x scale/memory/duplicates/orphans/registration; `--vpmu-audit` runs conservative static tilt/slam, trough recovery, FrameTimer, display sidecar and rest-switch polarity checks, and its deferred deeper profile-driven rules are now implemented: device ranges and unused mapped numbers, switch-matrix role/alias/handler consistency, rest polarity contradictions, shooter-lane trigger sanity, missing handlers/assignments, timer polling convention, structured rule metadata, `--rules`, `--exclude`/`--severity` and an additive report `summary` (tests in `src/vpmu_audit.rs`, `tests/playfield_vpmu_audit.rs`). |
| Geometry height awareness and primitive tuning | Roadmap deferred geometry item | `ramp.collider-interference` and `collider.narrow-gap` compare contact-point Z ranges (including ramp ball-radius/diameter clearance) and include both Z ranges in finding messages; elevated ramps clearing playfield geometry in Z are not flagged. Known-valid two-point straight walls are warning (collidable) or info (non-collidable) with concrete polygon examples, slingshot/coincident two-point walls remain errors with concrete examples, and two-point Rubber bands are info in `geometry.points-too-few`. `--assemble-validate`/`assemble --dry-run --geometry-kicker-aim` opt into the bounded advisory `kicker.aim-blocked` info aid. |
| Playfield replacement preview | Roadmap deferred playfield preview item | `--playfield-preview <table.vpx> --image <proposed.png\|jpg> --out <fresh.png> [--image-name <stored image>] [--diff-out <fresh.png>] [--plan-out <fresh.json>] [--json]` decodes the stored playfield texture (GameData name, explicit name or stable dimensions heuristic), reuses the playfield audit and image-metrics comparison against current pixels, writes bounded side-by-side composite and absolute-difference PNGs without clobbering, emits preview-only plan metadata (`apply_enabled: false`) and exits `0` clean / `3` warnings/mismatch / `2` invalid input / `4` execution or output error. The table is never modified. |

## Deferred / next steps

All prioritized items from the field-feedback report are now implemented. Future
follow-ups are optional enhancements only: richer packaged runtime scenarios,
additional mesh authoring conveniences and deeper profile-supplied VPMU device
semantics.
