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
| Geometry height awareness and primitive tuning | Roadmap deferred geometry item | `ramp.collider-interference` and `collider.narrow-gap` compare contact-point Z ranges (including ramp ball-radius/diameter clearance) and include both Z ranges in finding messages; elevated ramps clearing playfield geometry in Z are not flagged. Known-valid two-point straight walls are warning (collidable) or info (non-collidable) with concrete polygon examples, slingshot/coincident two-point walls remain errors with concrete examples, and two-point Rubber bands are info in `geometry.points-too-few`. `--assemble-validate`/`assemble --dry-run --geometry-kicker-aim` opt into the bounded advisory `kicker.aim-blocked` info aid. |

## Deferred / next steps

- Runtime scenario runner parity between CLI and MCP, forced GI/lamp/solenoid
  capture states and packaged scenario macros beyond the existing self-driver
  and headless-simulation surfaces.
- Primitive bore clearance validation (height-aware ramp collision refinement and
  static kicker aim/elevation advice are now in place).
- Structural test-driver injection API by Sub name (not exact text anchors).
- Primitive authoring pipeline (OBJ import with axis/pivot conventions and
  texture/atlas validation) and object-overlay QA rendering.
- Playfield art registration/dimension audit and reviewed playfield replacement
  preview.
- VPMU gameplay-convention profile rules beyond sidecar/display checks.
