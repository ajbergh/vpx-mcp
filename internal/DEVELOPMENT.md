# Development, architecture and testing

Use this guide when building, testing or extending VPX MCP. For user setup see [Getting started](../docs/GETTING_STARTED.md); for current feature support see [Capabilities](../docs/CAPABILITIES.md).

## Architecture

```text
MCP client (local stdio)
        |
        v
src/server.rs + workspace.rs (typed tools, rooted paths)
        |
        +--> backend.rs: fixed VPXTool command allowlist
        |
        +--> worker.rs: bounded one-shot native subprocess
                  |
                  +--> VPin catalog / script / audit / comparison
                  +--> Typed planners and reviewed manifests
                  +--> Native selective patch / verified copy engines
                  +--> Batch and sequential orchestration
                  +--> Opt-in source replacement and retained backups

Local operator CLI --> transaction.rs --> same reviewed copy engines
```

| Component | Key files and responsibility |
| --- | --- |
| Entry and transport | main.rs, server.rs: stdio MCP; explicit local transaction CLI and internal worker mode |
| Trust boundary | workspace.rs, backend.rs, worker.rs: relative paths, allowlisted commands, subprocess limits |
| Inspection and static analysis | native.rs, catalog.rs, assets.rs, asset_audit.rs, object_properties.rs, lighting_analysis.rs, physics_analysis.rs, references.rs, script_analysis.rs, structured_audit.rs |
| Comparison | semantic_diff.rs, named_diff.rs, field_diff.rs |
| Plans | change_plan.rs, property_plan.rs, typed_property.rs, table_plan.rs, reference_edit.rs, table_reference.rs, group_transform.rs |
| Native structural operations | item_create.rs, item_remove.rs, geometry.rs, geometry_edit.rs, collection_edit.rs, material_create.rs, modern_material.rs, asset_create.rs, asset_remove.rs |
| Meshes | mesh_asset.rs, mesh_edit.rs, mesh_inspect.rs |
| Byte patch and publication | item_patch.rs, gamedata_records.rs, apply_plan.rs, apply_property.rs, apply_item.rs, apply_asset*.rs, apply_table.rs |
| Orchestration | batch_plan.rs, apply_batch.rs, sequence_plan.rs, transaction.rs, table_review.rs, editor_import.rs |
| Source write and recovery | source_write.rs, backup.rs, table_create.rs |

The independent batch path may compose fixed-width numeric patches and append-only streams in one private copy. Dependent sequences simulate and replay each actual intermediate state. The private-stage engine reuses selective patches for supported operations and verifies the complete snapshot, MAC, typed readback and parser per step; all 23 supported sequential step kinds have a private-stage implementation, with the copy engine retained for equivalence tests. Final publication is no-clobber directly from the private stage. Both enforce original source and reviewed intent; optimization must preserve equivalent evidence. Native workers inherit host permissions: process isolation is crash containment, not a security sandbox.

## Build and test

Install stable Rust and Python 3 (CI uses 3.12). VPXTool is vendored into the repository and built into the server. From the repository root:

```sh
cargo fmt --all -- --check
cargo check --locked
cargo test --locked
cargo clippy --locked --all-targets
cargo build --release --locked
python -m unittest discover -s tests -p 'test_*.py'
actionlint -color -shellcheck= -pyflakes=
python tests/smoke.py --server target/release/vpx-mcp
```

The initial headless compatibility-diff command reads one schema-v1 JSON
request from stdin and writes one JSON report to stdout; the report includes
deterministic Markdown. It does not start MCP, read tables, or require VPXTool:

```powershell
Get-Content -Raw .\snapshot-request.json | .\target\release\vpx-mcp.exe --compare-compatibility-findings
```

Exit codes are stable: `0` success, `2` invalid request/snapshot, `3` stdin
read failure, and `4` report serialization/stdout failure. Invalid-input
diagnostics use `VPX_COMPARE_INVALID_INPUT:` on stderr. The CLI accepts no file
arguments; all input is through stdin, capped at 16 MiB. It compares supplied
snapshots only and does not establish their provenance.

On Windows use `target/release/vpx-mcp.exe`. If running formatting on changed Rust files, avoid unrelated repository-wide churn. The repository pins VPin 0.42.0 (script-audit enabled) and rmcp 3.15.0; keep compatible dependencies and the lockfile.

The vendored VPXTool crate can also be tested on its own with `cargo test --manifest-path vendor/vpxtool/Cargo.toml`. Its standalone `vendor/vpxtool/target/` directory and `vendor/vpxtool/Cargo.lock` are intentionally untracked and ignored by `.gitignore`; the root `target/` and root `Cargo.lock` remain the canonical workspace build outputs. Running the vendored crate tests therefore leaves `git status --short` clean.

### Headless project build and table review

The `--table-review` CLI and MCP project build/check routes use the same Rust
build orchestration. It accepts project roots as data, invokes only the
embedded VPXTool 0.40.6 backend, and never executes table scripts. Set `VPX_SCRIPT_ROOTS` only when the review
needs operator-configured external effective-script search roots.

`build` assembles one project into its manifest output and then checks its
source, manifest, available Git revision, toolchain, candidate, and embedded
script. `check` validates an existing build. `compare` requires two distinct
roots without existing `build` directories, builds and checks both, and then
compares the output tables. `--target` is required and must exactly match each
manifest's `toolchain.vpx_target`; comparison also requires a player profile.
Both report destinations are required and must not already exist.

```powershell
$server = "target/release/vpx-mcp.exe"
$target = "10.9"
& $server --table-review build --project .\candidate `
  --target $target --json .\candidate-build.json --markdown .\candidate-build.md
& $server --table-review check --project .\candidate `
  --target $target --json .\candidate-check.json --markdown .\candidate-check.md
& $server --table-review compare --base .\base --candidate .\candidate `
  --target $target --profile-id windows-7328 `
  --player-build 7328 --platform windows --scope setting:friction `
  --json .\review.json --markdown .\review.md
```

The explicit scope tokens are `setting:<field>`, `object:<name>`,
`asset:<image|sound>:<name>`, `dependency:<identity>`, and
`script:effective`. Unlisted observed changes are reported as scope drift.
JSON retains decoded native setting values without rounding; Markdown rounds
numeric values to three decimal places and percentages to whole percentages.
Table values in Markdown are rendered as escaped code text so untrusted names
cannot alter the report's table structure or markup.
The generated friction golden vector verifies stored float values from 0.075
to 0.120 render as **+60%**, independently of the compatibility finding count.
Stable outcomes are `review_ready` (0), `scope_drift` or `review_required` (1),
`incomplete_evidence` (3), invalid arguments (2), and execution/output errors
(4). A zero exit is not player or gameplay certification.

Canonical build receipts use schema version 2 and identify the `vpx-mcp`
producer. The check rejects ambiguous, modified, and stale records, including
the distinct Python-pipeline and prior MCP schema-v1 receipts; rebuild with the
canonical producer rather than silently converting either format. See
[`build-receipt-v2.schema.json`](../schemas/build-receipt-v2.schema.json) and
[`table-review-v1.schema.json`](../schemas/table-review-v1.schema.json).
The Rust `--table-review compare` command remains a schema-v1, single-project
report. The reusable workflow wraps every affected project in a separate
schema-v2 workspace report (`schemas/table-review-v2.schema.json`), with a
deterministic workspace decision, per-project results, and independently
computed totals. Candidate authorization is bound to the configured normalized
project path, its verified head revision, manifest digest, output digest,
project context and project decision; workspace failures also deny packaging.
Workspace totals sum findings by compatibility status; modeled changes are
counted separately as native streams, named objects, named assets, settings,
changed object fields and dependency deltas. Scope drift and unknowns are
summed by project, while truncation records both the number of affected
projects and whether any project is truncated. Different target/profile pairs
remain listed independently with their own totals as well as explicit
workspace-wide totals.
`tests/table_review_smoke.py` is the generated Windows workflow rehearsal.

### Reviewed editor import and P5a wrapper contract

`src/editor_import.rs` exposes shared services for both MCP (`vpx_project_create_working_copy`, `vpx_project_plan_import`, `vpx_project_select_changes`, `vpx_project_export_changeset`, `vpx_project_apply_import`, `vpx_project_verify_import`, `vpx_project_reverse_import`) and the headless `--editor-import` CLI used by starter wrappers (`P5a`):

- `--editor-import create-working-copy --project <dir> --target <target> --working-copy <fresh_dir> [--profile-id <id> --player-build <n> --platform <windows|linux|macos> [--app-root <dir>] [--prefs-root <dir>]] --json <report.json>`: assembles `base.vpx` cleanly with pinned VPXTool 0.40.6 and writes `base.vpx`, `editor-copy.vpx`, and `working-copy.json` into a fresh directory outside the project root; refuses existing destinations and never launches VPX.
- `--editor-import plan-import --project <dir> --working-copy <dir> [--edited <saved.vpx>] --scope <spec>... [--profile-id ...] --json <plan.json>`: revalidates project source/manifest/revision, `base.vpx`, and effective script/sidecars; compares `base.vpx` against `edited` (defaulting to `editor-copy.vpx`); classifies `selected_candidates`, `unsupported_selections`, `proven_incidental_changes`, `rename_or_ambiguity_findings`, `verified_normalizations`, `metadata_changes`, `unresolved_native_differences`, and `sidecar_findings`. Scope tokens support `subsystem:<lighting|physics|script|rendering|geometry|audio|timers>`, `object:<name>[:field1,field2]`, `setting:<name>`, `script`, `image:<name>`, and `sound:<name>`.
- `--editor-import export-changeset ... --scope <spec>... [--select <id>...] [--exclude <id>...] [--acknowledge-unresolved-native] --description <text> --out <changeset.json> [--json <report.json>]`: rejects unsupported selections and unacknowledged unresolved native differences; writes a content-hashed `ImportChangeSet` (`vpx-mcp-editor-import-v1`, up to 128 ops / 256 KiB, attaching a 2–8 op `changeset::ChangeSet` when applicable).
- `--editor-import apply --project <dir> --working-copy <dir> --changeset <changeset.json> --expected-import-id <sha256> --confirm-apply --output-vpx <fresh.vpx> [--candidate-source <fresh_dir>] [--state-dir <dir>] [--ttl-seconds <1..3600>] --json <apply.json>`: requires `VPX_ENABLE_WRITES=1`; revalidates base and effective script before claim and before publication; applies only approved edits via a single-use transaction (`imp-*`) into a fresh destination (never overwriting source or existing files).
- `--editor-import verify --project <dir> --working-copy <dir> --changeset <changeset.json> --candidate-vpx <candidate.vpx> [--candidate-source <dir>] --json <verify.json>`: independently rebuilds from `base.vpx` + `changeset` (and from `candidate-source` when provided), verifying MAC, logical/binary match, intended changes, preserved excluded fields, and zero extra semantic edits.
- `--editor-import status --state-dir <dir> --transaction-id <id> --json <status.json>` and `--editor-import discard ...` (requiring `VPX_ENABLE_WRITES=1`) inspect or discard single-use import transactions.

CLI exit codes: `0` success, `2` invalid input / unsupported selection / missing write opt-in, `3` stale base / sidecar shadowing / unacknowledged unresolved native differences, `4` execution or output error. `tests/editor_import_smoke.py` rehearses both the headless CLI and MCP workflows on a generated 24-GI + 8-flasher + 2-unintended-physics 1072 fixture.

For a Windows release build, run `scripts\build.bat` from the repository root, or invoke it by full path from another directory. It runs `cargo build --release --locked` and writes `target\release\vpx-mcp.exe`.

The [CI workflow](../.github/workflows/ci.yml) is split into a lightweight `gate` job, a Linux `lint` job and the Windows `test`, `companion-engine` and `rehearsals` jobs. The `lint` job runs workflow/Markdown validation, Python unit tests and `cargo fmt --check` in parallel with the Windows jobs. The `test` job installs cargo-nextest, appends a CI-only workspace-crate `[profile.release.package.vpx-mcp]` override (`opt-level = 0`, `codegen-units = 64`, not committed so release builds stay optimized), runs locked Rust tests in the release profile (nextest runs test binaries concurrently), builds the release binary, reconciles the tool inventory, runs release-executable protocol smoke and uploads the validated binary. The `companion-engine` job builds the pinned trusted companion engine and uploads a pruned tools archive in parallel with `test`; its build cache is keyed by the pinned template/example revisions and companion toolchain, and the job runs on all events so main pushes can seed the shared cache. `rehearsals` downloads both artifacts and runs the companion pipeline, review, editor-import, release and compatibility rehearsals. Release-profile tests let the job compile the dependency graph once for both tests and the shipped binary; `cargo check --locked` is omitted there because cargo-nextest builds the same targets. `Swatinem/rust-cache` restores the cargo registry and `target` between runs, and jobs compile through `sccache` (`mozilla-actions/sccache-action`) with the GitHub Actions cache backend so repeated builds of an unchanged revision, including the pinned companion engine that `setup.ps1` rebuilds after `cargo clean --release`, reuse compiler output. Only crates changed by the revision are compiled; the package-level override changes only the workspace crate, so dependency cache entries stay valid.

For `push` events on `main`, the `gate` job skips `lint`, `test` and `rehearsals` when the pushed commit is tied to a pull request whose head has the same tree and a successful `pull_request` run of this workflow; `companion-engine` still runs to refresh the shared cache. Direct pushes, tree differences and lookup failures fail open and run the full workflow. The local loop above stays on the debug profile. Smoke tests exercise the release executable and its embedded VPXTool. Rust tests and smoke exercise Windows; the Linux `lint` job only validates workflow YAML, Markdown and cross-platform Python tests, so passing CI does not validate Linux runtime support. Validated binaries are uploaded as workflow artifacts; that is not a public versioned release. Superseded PR runs may be cancelled. Verify the workflow belongs to the reviewed head.

CI timing (measured 1 January 2027 on PR #163). The CI-only workspace-crate `opt-level = 0` override reduced a warm run to about 7m31s from about 13m20s before the override and about 17 minutes before the `lint`/nextest/companion-cache split: `test` took 366s, with the `Rust tests (release profile)` step at 274s, the parallel Linux `lint` job took 36s, the cached `companion-engine` job took 45s, and `rehearsals` took 76s. Caches only help after a run populates them; caches created on `main` are restorable by pull requests, and the first run of a new cache key (a `Cargo.lock` or `RUSTC_WRAPPER` change) or a cold companion cache builds normally. sccache can cache dependency and lib units, but rustc calls for `crate-type (bin)` and `crate-type (proc-macro)` are not cacheable: the `vpx-mcp` binary, its unit-test harness and the pinned engine binary are compiled on every run, and the two workspace-crate compiles are most of the remaining Rust time. The CI-only package override cuts those compiles substantially while leaving `release.yml` and local release builds optimized; top-level profile environment overrides were avoided because they invalidate `rust-cache` keys and force cold dependency builds. Runner speed varies by up to half again between runs, so compare step durations rather than totals. The remaining companion limitation is artifact transfer and the sequential rehearsal job after both upstream jobs finish.

The smoke suite creates generated minimal tables/media, exercises typed tools, traversal/refusal, read-only fingerprints, asset and scene-analysis report shapes, approval/application, source backups and restoration. Do not substitute production or commercial tables in CI.

The companion integration smoke copies the starter and generated example into isolated temporary projects. It runs their pipelines, checks their receipts with MCP, then rebuilds the same source with the supplied server and checks for drift. For a local run, pass the companion checkouts as `--template` and `--example` and the release binary as `--server`. Checkouts with `scripts/trusted-pipeline.json` use the tools installed by their documented setup.

```powershell
python tests/project_pipeline_smoke.py --server target/release/vpx-mcp.exe --template ../vpx-table-template --example ../vpx-example-table
```

### Native compatibility rehearsal

Use a clean engine checkout and the full history of the generated example. On Windows, after the locked release build, run the following with a fresh report path.

```powershell
$server = "target/release/vpx-mcp.exe"
$sha = (Get-FileHash $server -Algorithm SHA256).Hash.ToLowerInvariant()
python tests/compatibility_pipeline.py --server $server --example ../vpx-example-table --engine-revision (git rev-parse HEAD) --engine-sha256 $sha --report target/compatibility.json
```

The local digest records which binary ran. A trusted release consumer should supply an independently reviewed digest. The [workflow rehearsal](GITHUB_PIPELINE.md#compatibility-integration) checks two detached builds, native semantic coverage, exact script selection and a generated 1080 layout. The CLI performs analysis and snapshot comparison. Assembly and structural checks use a local stdio client with project publication enabled only in a temporary workspace. No player installation is needed.

For a development-only differential, confirm a clean reference checkout at `ebb5bde5a8a026a43ce97461bb618e6190c59c45`. Run `go -C ../vpxcompat test ./...` and `go -C ../vpxcompat build -o "$PWD/target/reference-vpxcompat.exe" .`. Repeat the rehearsal with a new report path and `--reference target/reference-vpxcompat.exe`. This compares effective script digests and 13 version-delta IDs across a folder fallback and same-name override on a generated 1080 table. Production and hosted scans require no Go reference binary.

Run `target/release/vpx-mcp.exe --doctor` (Windows) or `target/release/vpx-mcp --doctor` to check the required startup configuration before connecting a client. It emits stable JSON codes without reporting filesystem paths; `ready_for_server` summarizes required configuration, while `source_writes_ready` separately reflects optional backup/write configuration. When `ready_for_server` is false, `first_failing_check` names the blocking check, its code and its remedy, and `plain_shell_hint` notes that the embedded VPXTool commands work without `VPX_TABLES_ROOT` (the plain-shell path). It probes only the fixed VPXTool version command and never opens a table or launches Visual Pinball.

Project smoke exercises the release MCP server and embedded VPXTool against generated VPX tables. It covers project discovery, absent-source initialization, first extraction, no-clobber refusal, assembly and revalidation, malformed or modified source, receipt and output drift, and player-specific deployment drift without rebuilding. Rust tests additionally drop a prepared build before publication and verify rejection of source changes between staging and publication. The Unix-only link and collision fixture uses a case-sensitive temporary filesystem. All tests use generated tables and inert script text.

The same smoke builds generated 1072 and 1080 tables twice from private source snapshots. It checks the narrow empty-tag normalization, exact extracted trees, separately observed CFB metadata, and source-only entry loss. Rust fixtures cover mixed known and unknown GameData changes, opaque stream removal, named asset changes, and the unassessed count beyond the detail page.

For the other six deltas, run the generated binary fixture and optional reference check with the same pinned executable.

```powershell
$env:VPXCOMPAT_REFERENCE = (Resolve-Path target/reference-vpxcompat.exe).Path
cargo test --locked --test differential -- --include-ignored
```

This fixture uses inert sound payloads and synthetic wall, gate and kicker records. The test compares detector IDs and checks that repeated native CLI scans preserve the file and return identical results. It does not test decoding, playback or physics.

## Capability baseline and VPW resource inventory

`src/baseline.rs` compares the two locked VPin readers on one table. The binary
links VPin 0.42.0 for native reads, while the vendored VPXTool 0.40.6 links VPin
0.43.1. `--vpin-differential <table.vpx> [--json <fresh-report.json>]` expands the
table through both readers, compares `version.txt`, `info.json`, `gamedata.json`,
`collections.json`, `gameitems*.json`, `materials*.json`, `images.json`,
`sounds.json` and `fonts.json` field by field, compares the stored script
separately and reports the embedded `verify` MAC. Reader crate versions, the
fixture digest and the first field-level mismatch are part of the report; nothing
executes a script and the fixture is never written. Exit codes are `0` identical,
`1` divergent, `2` invalid arguments and `4` execution or output error. The
generated 1072/1080 fixtures currently report `identical` with no field-level
mismatch, so no divergence between the two readers has been demonstrated.

`src/vpw_resources.rs` implements the read-only doctor for locally supplied VPW
resources. `--vpw-resources-doctor` reads only `VPX_VPW_RESOURCES_ROOT` (the
unpacked VPW Example & Resource Table package) and `VPX_VPW_TABLES_ROOT`
(reusable local VPW tables), prints stable JSON and exits `0` even when neither
root is configured. Per table it reports the digest, size, format version, table
name, script digest, sibling sidecars, `nFozzy`/`Fleep` content markers, literal
`GetTextFile` dependencies and a classification of `basic`, `reference`,
`incompatible` or `unknown`. Contents decide: a renamed package is still found by
its physics and mechanical sound modules, while a Basic-named file without them,
or below format 1072, is reported as incompatible with reasons. The doctor never
executes a donor script, never copies content and never writes to a root. Real
VPW acceptance stays pending until a licensed local package is available.

`scripts/tool_inventory.py --server <built exe> [--report <fresh.json>]` lists the
live `tools/list` inventory, checks that every registered tool belongs to a
discovery profile and reconciles the published counts in README, CAPABILITIES and
TOOL_REFERENCE. CI runs it against the release binary and uploads the inventory.
The current inventory is 164 tools: 153 read-only and eleven write-capable.
`vpx_table_summary` additionally reports `format_version_number` and
`format_version_supported` so an unsupported format is visible instead of being
claimed as supported.

## Runtime control record (phase 02)

`src/runtime_control.rs` implements `--runtime-control`, a read-only stdin CLI
that binds a *retrieved* candidate and the manual checklist to exact digests. The
request carries the candidate path and expected digest, an optional
`SHA256SUMS.txt` path, the player build/platform, the checklist observations and
any recorded boot failures. The report names the candidate digest, whether it
matched the expected digest and the checksum list, the stored format version,
whether the candidate digest is a recorded failure, the accepted checklist items
and the still-pending roadmap items `RC-05`, `RC-06`, `RC-09`, `RC-17` and
`RC-19`. Exit codes: `0` report written, `2` invalid request, `3` stdin failure,
`4` output failure.

Rules: a mismatched digest, an unlisted checksum or a digest recorded as a
failing fixture always yields `rejected`; a manual checklist item is accepted
only from an `independent_human` observation with an observed result, so
`automation` and `author` observations and `skipped` items leave
`needs_evidence`; `control_verified` requires every roadmap item plus an
independent observation for each. `runtime_tested` and `manual_sign_off` are only
true for `control_verified`; no observation is invented and the command never
launches Visual Pinball or writes to any file it reads.

Pending inputs that this control cannot supply: the VPX Editor MCP is not
available in this workspace, no approved disposable Windows worker session was
used to launch a player, no licensed VPW Basic package is present for a separate
boot baseline, no downloaded Engineering Lab release bundle exists locally
(`fixtures/engineering-lab/release` holds metadata only), and no independent
human tester has supplied checklist observations. Those items stay pending in
the roadmap ledger.

## Evidence intake (phase 06)

`src/evidence.rs` implements `--evidence-check`, a read-only stdin CLI that turns
manual entry, OCR/BOM values and photo traces into one validated evidence record
and one planar registration. The request lists the source records (id, kind,
digest, optional local copy, optional page and crop, confidence) and the
landmarks with their raw pixel positions, optional known VPU positions and
confidence, plus the ball diameter measured in the same photo. No Docling,
FFmpeg or OpenCV installation is required: the tools that produced the numbers
stay outside, and this step normalizes and validates their output. None of the
listed tools is claimed to be installed.

The report contains the fitted homography, per-landmark residuals in VPU, the
95th-percentile and maximum residual with the 2 VPU tolerance, the fitted scale
against the declared 1-1/16 inch (50 VPU, about 47.06 VPU per inch) ball, the
source summaries and an explicit measurement request for every critical unknown.
Issues: `suspected_swapped_landmark` (a held-out landmark beyond tolerance, or a
fitted landmark exposed by a leave-one-out refit), `scale_mismatch` (fitted and
ball-implied scale more than 15% apart), `ambiguous_switch` (switch confidence
below 0.6), `ambiguous_switch_pair` (two switches closer than one ball
diameter), `registration_residual_out_of_tolerance`,
`insufficient_correspondences`, `degenerate_correspondences` and
`source_digest_mismatch` when a supplied local original no longer matches its
recorded digest. `status` is `needs_evidence` whenever any issue exists, so the
pipeline never fills a critical unknown silently. Exit codes: `0` report written,
`2` invalid request, `3` stdin failure, `4` output failure.

`tests/evidence_intake.rs` uses a synthetic board photographed at an angle: the
pixel and VPU positions come from one projective transform, so a consistent board
registers with residuals near zero. A swapped held-out landmark and a swapped
fitted pair are both detected and named; a wrong ball scale and an ambiguous
switch pair produce measurement requests; too few correspondences and a stale
source digest are reported. Ranking supplied VPW tables by manufacturer,
platform, era, BOM alias and geometry, and the VPW catalog index, remain open in
phase 09 where the component catalog is built.

## Design compiler (phase 03)

`src/design.rs` implements `--design-compile --design <machine.json> --run-root <fresh dir> [--rules <rules.json>] [--json <fresh report>]`.
One versioned machine model (`schemas/design-machine-v1.schema.json`, example at
`examples/design/machine.json`) compiles into a fresh run directory that belongs
to one attempt. Phase 03 compiles the bootstrap only: stored table metadata,
measured playfield bounds and an empty script into a new 1072 or 1080 candidate,
plus an `ownership.json` manifest naming every generated file, its role and its
SHA-256 and binding the attempt to the design digest, profile, format and
optional rules digest. `--rules` generates the typed rules module, verifies its
ball count matches the machine, audits globals/handlers against the generated
strip, removes the module's duplicate `Option Explicit`, and appends the module
to the candidate script. Event names that no generated item raises are allowed
but will not fire until wired. Unknown design fields are rejected rather than
ignored.

Profiles: `blank` is the explicit no-donor regression control and needs no
resource; `vpw-basic` (the default) stages a private copy of the locally pinned
Basic variant into `<run>/donor/vpw-variant.vpx`; `vpw-modules` additionally
requires a non-empty `modules` selection and the reference variant. Both VPW
profiles read the variant through `VPX_VPW_RESOURCES_ROOT`, verify the digest
reported by the doctor, never modify the source and never fall back to `blank`.
When the package is missing the report is `blocked` with
`missing_vpw_basic_resource` or `missing_vpw_reference_resource`, the setup link
and no candidate file.

Ownership rules: a run directory that already holds a valid manifest for the same
design, profile, format and rules digest returns `already_compiled` without
writing; a candidate that differs from
its manifest stops regeneration with `conflicting_manual_edit`; a changed design,
profile, format or rules input needs a fresh attempt (`design_changed_needs_fresh_run`); a
non-empty directory without a manifest is refused
(`existing_destination_contents`). Exit codes: `0` compiled or already compiled,
`2` invalid design or arguments, `3` blocked, `4` output error. Repeated compiles
produce an identical semantic snapshot and a valid MAC after reopening; byte
equality is not claimed because the compound-file container keeps its own
timestamps. `tests/design_compile.rs` covers the 1072/1080 controls, a malformed
design, an unsupported field, an unsupported format, an existing destination, a
conflicting manual edit, a changed design and both VPW profiles with and without
a local synthetic package.

## Playable strip (phase 04)

`src/strip.rs` turns typed device recipes in `design/machine.json` into one
original, ROM-free strip. Each device carries a stable ID; the native object
name is derived deterministically from it (`flipper.left` -> `FlipperLeft`) and
duplicate IDs or colliding names are refused. The strip requires the complete
ball path before anything is generated: left and right flipper (geometry and
power), plunger, one-way gate, lane trigger, ball release kicker, drain kicker,
one scoring target with its point value, a rubber and at least one wall. The
design also stores the playfield slope (`slope_degrees` -> both stored slope
limits) and the glass heights.

Named collections are emitted (`Flippers`, `Switches` with events enabled,
`Mechanisms`) and the standalone script keeps three concerns separate: the ball
lifecycle (`Table1_Init`, `ReleaseBall` with a single-ball guard and exactly one
`CreateBall()`, and the drain handler that destroys the ball and releases the
next one), the scoring handler (one handler and one `StripScore = StripScore +
<points>` per target) and the input handlers (`Table1_KeyDown`/`Table1_KeyUp` for
both flippers and the plunger). Each single-role device (both flippers, plunger,
release kicker, drain kicker, trigger, scoring target) is claimed exactly once: a
second claimant is refused with both IDs named. Globals carry a `Strip` prefix
(`StripScore`, `StripBallsRemaining`, `StripBallActive`, `StripCurrentBall`,
`StripGameActive`) so a donor script cannot collide with them, and `Option
Explicit` is emitted only when the donor does not already declare it. The
compiler audits its own output: duplicate handlers, duplicate `Dim`/`Const`
declarations anywhere in the stored script, stale demonstration names
(`TargetLab1`, `BumperTopLeft`, ...) and missing handlers all stop the compile,
and handlers for unknown objects are only suspicious inside the generated part —
a donor script legitimately handles its own objects. An idempotent recompile
reports the same strip summary (devices, collections, script digest, audit) from
the reopened candidate.

A `vpw-basic` or `vpw-modules` build keeps the staged donor script in front of
the generated handlers as the physics and sound module host. A donor that
already owns a generated handler is rejected as a duplicate instead of being
silently overridden. With the package absent, the same build is `blocked` with
the missing-resource diagnostic; the blank build remains the standalone control.

Real local package: the published VPW Example & Resource Table package
(`Basic Example Table VPW 1.7.1.vpx`, `Example Table VPW 1.7.vpx`,
`ROM Example Table VPW 1.7.vpx`) is classified by the doctor as one `basic` and
two `reference` variants, format 1080, with both `nFozzy` and `Fleep` markers and
`controller.vbs` reported as an unresolved dependency unless the player is
configured. `VPX_PLAYER_EXE` names the Visual Pinball 10.9 executable and the
doctor resolves `controller.vbs` from the `scripts` folder next to it
(`player: { configured, exe, scripts_dir, controller_vbs_present,
controller_vbs_sha256 }`, dependency `source: "player_scripts"`); without it the
pending line says where the script comes from instead of only that it is missing.
A `vpw-basic` bootstrap stages a byte-identical private copy of the Basic table
(digest `8e6019ea…`) and produces a new 20 KiB 1080 candidate with a valid MAC.

Donor lifecycle hook: when the staged donor owns `Table1_Init`,
`Table1_KeyDown` or `Table1_KeyUp`, the strip emits `StripInit`,
`StripKeyDown(ByVal KeyCode)` and `StripKeyUp(ByVal KeyCode)` and inserts one
forwarding call (with the donor's own parameter name) right after the donor's
`Sub` line in the **new candidate**. The staged donor file and the source table
stay byte identical. `lifecycle.mode` reports `donor_hooked` with the hooked
handlers, or `standalone` for the blank control. With the real Basic table a
`vpw-basic` strip now compiles: 10 items, three collections, 88,413 donor bytes
plus the generated part (90,226 script bytes in total), `mac_verified: true`, and
a clean audit — no duplicate handlers or declarations, no unknown-object handlers
and no stale demonstration names. Global-scope rules make that possible: class
methods and procedure-local variables inside the donor's `Class` blocks and
`Sub`/`Function` bodies are scoped to their own block and do not collide with the
generated names.

Runtime findings: the first real Visual Pinball 10.9 sessions (phase 05) exposed
three generator defects, all fixed here and covered by `tests/design_compile.rs`.

- **Plunger strength.** The plunger used to carry `speed_pull: 0.5` and
  `speed_fire: 0.5`. vpinball's own defaults are `PullSpeed = 5.0` and
  `ReleaseSpeed = 80.0`, and its `Fire` releases at `speed_fire / 100` times the
  pull distance, so `0.5` left a fully pulled plunger barely moving the ball
  (measured in the player: a full pull and release moved it 31 VPU, from
  `y = 1755` to `y = 1724`, before it rolled back onto the plunger). The strip
  now writes `5.0` and `80.0`.
- **Released kicker.** A kicker captures every ball entering it, so after
  `Kick 0, 25` the ball rolled back into `KickerRelease` and stayed there for the
  rest of the session. `ReleaseBall` now switches the kicker on, creates the ball
  and kicks it, then switches it off again (`KickerRelease.Enabled = False`), so
  the ball rolls down the lane and rests against the plunger tip where the plunge
  can reach it.
- **Release position.** The example design released the ball at `y = 1950`, below
  the plunger at `y = 1780` and 26 VPU above the bottom edge: the ball settled at
  the table edge and the plunger could never touch it. The strip now refuses a
  design whose ball release is not above the plunger
  (`the ball release kicker 'id' sits at y = ..., which is not above the plunger
  at y = ...`).

The same sessions showed that the strip is still not a playable game cycle: the
shooter lane wall ends at `y = 400` and nothing carries a launched ball from the
lane into the playfield, so a ball fired up the lane falls straight back down it.
That is layout work in the design, tracked in the progress record.

Measured in the player with the fixed generator (scratch candidate, release
kicker at `y = 1700`, plunger `y = 1780` with `stroke 80`, `pull=5`, `fire=80`,
Enter for `PlungerKey`): the ball is released at `(890, 1700)`, rolls back and
rests against the plunger tip at `(890, 1688)`; the plunge lifted it to
`y = 1022` (a rise of about 735 VPU) and it rolled back down the lane. The lane
exit of that design is at `y = 400`, 1288 VPU above the plunger, so a nominal
plunge does not reach it: the design has to shorten the lane or the plunge has to
be tuned, and the lane still needs a path into the playfield.

Scale: `tests/design_compile.rs` compiles a 400-item strip and reports the
elapsed time and candidate size; the unit test audits a synthetic 250 KiB script
and reports its elapsed time. Both are throughput measurements only, not
runtime certification: no player was launched by CI, so gameplay expectations
stay structural and phase 05 owns runtime receipts.

## Runtime receipts (phase 05)

`src/runtime_receipt.rs` implements `--runtime-receipt`, a read-only stdin CLI
that compares one scenario with one receipt captured by a separate worker. The
scenario carries the candidate digest, the effective script digest, the player
build and platform and an ordered list of input and observation steps, each with
a deadline in milliseconds. The receipt carries the same identities, the session
result (`completed`, `timeout` or `crash`), the include list, the events and the
`injected_diagnostics` flag. Process launch stays outside the server: this
command never starts Visual Pinball.

Issues: `stale_candidate`, `stale_script`, `player_profile_mismatch`,
`crash_observed`, `timeout`, `missing_input`, `missing_observation` and
`observation_after_deadline`. `missing_inputs` lists input steps the worker never
recorded sending and `missing_observations` lists observation steps the receipt
never reported. `score_at_least` compares with `>=`; every other
observation compares equality. The report lists each step with the matched
timestamp and whether it met its deadline, the missing observations, and a
verdict: `rejected`, `diagnostic_replay` (all steps matched but the worker
injected balls or scripted probes) or `replay_verified`. `runtime_tested` is
true only for `replay_verified`, so an injected diagnostic session is recorded
separately and never certifies the candidate.

Build policy: Visual Pinball **10.9 build 7328 is the minimum supported build**;
every newer 10.9 build is supported too. The scenario's `player_build` is the
minimum its steps require, a receipt may report any build at or above it, and
the report exposes `minimum_player_build` (7328), `scenario_player_build` and
`receipt_player_build`. A receipt older than the scenario's build, or older than
7328, is a `player_profile_mismatch`; a scenario below 7328 is invalid input.

`tests/runtime_receipt.rs` covers a complete unmodified cycle (launch, flipper
input, score at least 100, drain, second ball), a newer 10.9 receipt build
accepted for a 7328 scenario with an older build rejected, the injected-diagnostic
distinction, stale script and candidate digests, a crash, a timeout with every
observation missing, an observation after its deadline, and invalid requests.
Every receipt in this repository is a fixture: no player was launched, so no
real launch, flipper response, drain or second ball has been recorded.

## Layout clearance and shot graph (phase 07)

`src/layout_check.rs` implements `--layout-check --design <machine.json> [--svg <fresh.svg>]`.
It turns the design geometry into collision shapes: walls and rubbers as
polygons, kickers and triggers as circles, flippers as capsules from the pivot at
the rest angle (using vpin's own flipper mesh convention), the plunger as a
capsule, targets as rectangles and gates as directed segments. Every obstacle
carries its elevation range, so an elevated wall with `bottom` above the ball
plane neither collides with a playfield obstacle nor blocks the ball.

Measurements are surface to surface against the 50 VPU ball and use the closest
points of the two shapes (not only their endpoints), so a short stub hanging near
the middle of a long wall is measured at its true gap: a gap below one
ball diameter is a `narrow_lane`, a real intersection or containment is an
`overlapping_colliders`, and a plan crossing at separate elevations is reported
as `crossing_at_separate_elevations` without being counted as a collision. A gate
whose flap points against its declared `exit_direction` is a `reversed_gate`, a
flipper pivot outside the bounds or shorter than its base is an `invalid_pivot`,
and a missing ball-path stage is a `disconnected_shot_path`. The report names the
minimum gap and its pair, the closest clearances with their relation, the
flipper sweep envelopes after the current layout, the shot graph steps and the
SVG byte count.

The SVG overlay draws the playfield, a ball-scale grid (one cell per ball
diameter), every obstacle with its stable ID, red highlights for the offending
IDs and dashed flipper sweep envelopes. The SVG destination must not exist, so a
review artifact is never overwritten. Exit codes: `0` pass, `2` invalid input,
`3` needs evidence, `4` execution or output error. `tests/layout_check.rs`
covers a passable lane and its pinched twin, a crossing at separate elevations, a
reversed gate, an overlap, an out-of-bounds pivot, an incomplete shot path and the
no-overwrite rule.

Still open for later phases: an offscreen 2D trace compared against the real
player, the nFozzy correction zone and sling endpoint recomputation on the
generated script, and ramp profiles and wireforms (which need the rail recipes).

## Compatibility rules and evidence

The versioned, data-only rule catalog is at `data/compatibility-rules-v2.json`;
its public JSON Schema is `schemas/compatibility-rules-v2.schema.json`. Startup
and Rust tests validate strict field shapes, stable/unique IDs, known detector
registration, existing-service prerequisites, reviewed sources, build evidence
source references, non-inverted inclusive ranges and manual playtest guidance.
`vpx_compare_player_versions` evaluates explicit player build/platform inputs
independently; unknown and disabled outcomes remain visible. Empty
`detector_ids` means the rule is manual-only. The native detector descriptions
in `data/compatibility-detectors-v1.json` must match the Rust registry. The
catalog digest covers the concatenation of the v2 rules followed by the v1
detector descriptions. Keep the executable and both files together when
rehearsing a build.

The tested [compatibility matrix](../docs/COMPATIBILITY_MATRIX.md) and
[evidence report](../docs/COMPATIBILITY_EVIDENCE.json) keep explicit player build and
platform separate from saved layout. The report binds test results and the
actual MCP inventory to the tested source revision and MCP/VPXTool executable
digests. It contains no local paths, private fixture names, scripts or table
content. Extend the matrix only with generated fixtures or authorized inputs;
record player execution separately and never include it in routine CI.

## Local real-table inspection regression

Use at least three distinct trusted licensed/user-owned tables, for example a legacy layout, a modern geometry/media-heavy layout and a script-heavy cabinet layout. Keep the report outside the table root. The harness copies tables into temporary workspaces and writes schema-version-2 JSON with sanitized fixture ordinals, MCP/VPXTool versions, host OS/architecture, the actual registered tool inventory, counts, timings and pass/partial/fail. It pins `VPX_TOOL_PROFILES=full` so a caller's profile setting cannot silently alter coverage. Reports never include table filenames, scripts or arbitrary command output.

PowerShell example:

```powershell
python tests/regression.py --server target/release/vpx-mcp.exe --tables-root D:/Tables --table "Table A.vpx" --table "Table B.vpx" --table "Table C.vpx" --max-pages 10 --report regression-result.json
```

Use actual licensed file names and a new report path. The harness does not upload tables or reports. A page-capped scan is partial and nonpassing; increase max pages or investigate. Static findings are evidence, not gameplay certification.

## Local copy-edit regression

The opt-in copy regression exercises global friction edits on private temporary copies, checks approval/receipt, candidate and source hashes, MAC, script preservation, readback and replay refusal. Its schema-version-2 report records MCP/VPXTool versions, host OS/architecture and tool inventory without including fixture names. It is not a comprehensive multi-edit or runtime compatibility suite.

```powershell
python tests/copy_regression.py --allow-copy-edits --server target/release/vpx-mcp.exe --tables-root D:/Tables --table "Table A.vpx" --table "Table B.vpx" --table "Table C.vpx" --report copy-regression.json
```

Do not commit proprietary tables, ROMs, extracted media or private reports. Prefer generated fixtures and assets with explicit redistribution rights.

## Performance benchmark

```sh
cargo test --release --locked benchmark_independent_append_vs_sequence -- --ignored --nocapture
```

The opt-in benchmark compares eight equivalent independent appends (three generated 1024×1024 image assets and five kickers) through the optimized independent batch and the sequential path. It reports separate plan/apply elapsed milliseconds, file sizes and logical-state equality. Record OS, hardware, exact revision and repeated-run conditions if publishing results. No speed threshold or actual measured baseline is claimed in this documentation.

For the dependent replay benchmark (three trials, alternating execution order, generated media, six objects and a final script):

```sh
cargo test --release --locked benchmark_single_stage_vs_copy_sequence -- --ignored --nocapture
```

This compares the single-stage preview against the original copy replay and measures reviewed publication separately. JSON lines include host OS/architecture, input/output sizes, per-trial durations and exact logical-state equivalence. A single Windows generated-workload run and sampled process working set are recorded in the [roadmap REL-03 evidence](ROADMAP.md#remaining-table-engineering-plan-items); this is not peak heap, multi-host, runtime or gameplay evidence. The benchmark does not launch VPX or claim physical disk I/O savings; report actual results only.

## Controlled runtime validation (manual, opt-in)

See [Runtime validation protocol](RUNTIME_VALIDATION.md). This is a separate release evidence gate, never part of MCP tool execution or default CI.

## Controller codegen

`src/controller_codegen.rs` implements `--controller-codegen --hardware <hardware.json> --out <fresh .vbs> [--adapter-out <fresh adapter.json>]`. It validates the selected controller family (`vpinmame`, `spike2`, `spike3`), unique binding ids/numbers and safe identifiers, then emits deterministic CRLF VBScript helpers (`HwSwitchNumber`, `HwCoilNumber`, `HwLampNumber`). With `--adapter-out`, it derives a `controller_adapter` request (including `rom` when supplied and device names in `function`), writes that manifest, and runs the static mock replay. A blocked adapter result still writes both outputs, reports `adapter_status: "blocked"` with issue/trace counts, and exits `3`; `2` is invalid input and `4` is an output error. No ROM is embedded and no player is launched.

## Controller adapter (phase 08, static slice)

`src/controller_adapter.rs` implements `--controller-adapter --request
<hardware.json>`. The manifest lists the ROM set, the platform, the switches
(number, function, `button`/`opto`/`rollover`, rest state, script event), the
coils (number, function, enabled), the lamps, the script bindings between a
switch event and a handler, the script includes and which of them are present,
the trough positions, the balls in play and optional mock inputs.

The static checks report numbered faults: `missing_rom`, `missing_platform`,
`missing_include` (a startup include that is absent), `duplicate_switch_number`,
`duplicate_switch_event`, `duplicate_coil_number`, `duplicate_lamp_number`, a
number above 255, `inverted_opto` (an opto that reports closed at rest),
`jammed_trough` (fewer trough positions than balls in play),
`trough_binding_mismatch`, `unknown_binding_target`, `disabled_coil_referenced`,
`duplicate_callback` (one event calling the same handler twice),
`unbound_switch`, `unbound_input` and `missing_drain_binding` (no drain,
outhole or outlane switch, or one whose event nothing handles).

Declared mock inputs are replayed through the bindings into a trace whose
entries carry the binding delay and `synthetic: true`; the report is labelled
`source: "mock"`. The trace is a manifest self-test, never player evidence. To
keep that honest, `--runtime-receipt` now requires `source: "player"` on a
receipt (defaulting to `player` for existing receipts) and rejects any other
source with `synthetic_source`, so a mock trace cannot reach `replay_verified`.
Exit codes: `0` pass, `2` invalid input, `3` blocked, `4` output error.
`tests/controller_adapter.rs` covers a consistent manifest with its synthetic
trace, a missing ROM and include, an inverted opto, a jammed trough, duplicate
callbacks and numbers, a disabled coil, an unknown binding target, a missing
drain binding and the synthetic-receipt rejection.

The PinMAME probe, a real player launch and the generated-controller trace
comparison are not implemented: they need a licensed PinMAME installation and an
approved worker session.

## VPW component reuse (phase 09, non-Blender slice)

`src/vpw_parts.rs` implements `--vpw-parts --request <parts.json> [--assets-root
<dir>]` (or `VPX_ASSETS_ROOT`). The request carries a pinned catalog snapshot
(`id`, `pinned_at`, `parts`) and the placements to resolve; nothing is written
and no table is opened, so enabling visuals cannot change the collision or
hardware manifests (`collision_unchanged: true` on every report).

Each placement names a part id or alias, a kind, a pivot position, a rotation, an
optional mirror flag, an optional fit envelope and an optional `surface` key.
Names are compared with case and separators ignored, so `Left Flipper`,
`left-flipper` and `left_flipper` are the same lookup. When an alias matches
several parts of the requested kind, a same-manufacturer `VPW` part wins; if no
single VPW part remains the placement is an `ambiguous_alias` naming every
candidate. A catalog that lists an id twice is a `duplicate_part_id`, an unknown
name is a `missing_part`, and a part of another kind is a `kind_mismatch`.

The resolved mesh below the asset root is read once, its digest compared with the
pinned `sha256` (`hash_mismatch` when the original hash was not preserved) and
inspected for bounds and triangle count through the existing mesh asset loader:
a mesh above `triangle_budget` or the 8 MiB ceiling is an `oversized_mesh`,
declared dimensions that disagree with the measured extents beyond 1 VPU are a
`bounds_mismatch`, and a mesh that exceeds the placement envelope is an
`incompatible_dimensions`. Catalog paths are rooted: traversal and absolute paths
are refused (`missing_mesh_file`). Every declared texture or material dependency
is resolved and reported as present or absent (`missing_dependency`), a part
without attribution or licence is a `missing_attribution`, and a mirror request on
an asset that is already authored mirrored is a `mirror_on_authored_asset`.

Two placements may not claim the same `surface`: the second one is a
`duplicate_collision_owner`, so every physical surface has exactly one collision
owner in the manifest. Placements that share one mesh digest are flagged as
`deduplicated` on every report and counted once in `unique_meshes`. Exit codes:
`0` resolved, `2` invalid input, `3` blocked, `4` output error.
`tests/vpw_parts.rs` covers alias resolution with dependencies and unchanged
collision, ambiguity and kind mismatch, digest/dimension/deduplication checks,
a tampered and a missing mesh, duplicate catalog entries, unknown fields and path
traversal.

Plastic extrusion and wire sweeps are generated by the typed background
Blender jobs described in the next section; the planner here still never opens a
table.

## Blender background jobs (phase 09)

`src/blender_jobs.rs` implements `--blender-jobs --request <job.json> --out-root
<fresh dir> [--blender <exe>]`. Two geometry kinds, both authored in VPX
coordinates (x right, y down the playfield, z up):

- `plastic_extrusion`: `contour` of 3..256 points with a non-degenerate area,
  `thickness` 0.1..200 VPU, optional `uv_scale` (default 1/64).
- `wire_sweep`: `centerline` of 2..512 3D points with segments of at least
  0.5 VPU, `radius` 0.1..50 VPU, optional `sides` 3..32 (default 8).
- `neutral_proxy`: a plain box for an optional visual that is not available —
  `size` of 0.5..2000 VPU per axis and an optional `origin` (default
  `[0,0,0]`), so a build can keep its placement and envelope without the asset.

The coordinator writes one deterministic `job.py` into the fresh run directory,
runs `<blender> --background --factory-startup --python job.py -- mesh.obj` with
`timeout_seconds` (1..900, default 180), and validates the mesh with the existing
mesh asset loader: the 8 MiB ceiling, `max_triangles` (default 12000), optional
`expect.size` and `expect.origin` within 1 VPU, and a signed-volume winding check.
The receipt goes to stdout and `<out-root>/receipt.json` and records the Blender
path and the version the script printed, the script digest, the mesh digest,
triangles, vertices, VPX bounds, signed volume, winding, attribution, licence,
catalog pin and `collision_unchanged: true` — a job never opens a table.

Issue codes: `missing_attribution`, `missing_license`, `missing_blender`,
`blender_timeout`, `script_failed`, `missing_output`, `oversized_mesh`,
`invalid_mesh`, `bounds_mismatch`, `origin_mismatch`, `inverted_winding`,
`open_mesh`, `degenerate_uv`. Exit codes: `0` generated, `2` invalid input, `3`
blocked, `4` output error. `tests/blender_jobs.rs` covers the CLI without Blender
(missing tool, invalid requests, an occupied output directory) and runs real
headless jobs only when `VPX_BLENDER_EXE` or `BLENDER_EXECUTABLE` is set; the
unit tests in `src/blender_jobs.rs` drive the same pipeline with a stub Blender so
public CI needs no Blender.

Texture coordinates are box-projected in the generated script, and the receipt
reports `uv.seam_edges` (mesh edges whose two faces disagree about the texture
coordinates at a shared position) and `uv.degenerate_triangles` (triangles that
collapse to zero area in texture space; any of them blocks the job). Measured:
the extruded trapezoid and the proxy box report 12 seam edges and no degenerate
triangle, a 3-point wire reports 24 seam edges.

Coordinates and determinism: the exporter negates z and reverses the triangle
winding because the mesh loader applies the VPin OBJ policy (`reflect z`, flip V,
reverse winding), so the validated mesh comes back in the authored VPX space;
`mirror: true` mirrors x and the mesh stays outward. Blender's internal face
order is not stable between runs, so the exporter sorts triangles and numbers the
positions from that order: the same request produced byte-identical `mesh.obj`
across three runs (`53cfa31e…`).

Measured on the maintainer's workstation (Blender 5.3.1, build 2026-12-08,
headless): a 4-point 200 × 100 contour extruded 6 VPU gave 24 vertices and 12
triangles with signed volume 120000 VPU³ (exactly area × thickness); the same
job mirrored gave bounds `-300..-100` with outward winding; a 3-point wire of
radius 3 and 8 sides gave 44 triangles and 128 vertices.

Interactive previews stay in a separate process: `sandraschi/blender-mcp` (MIT).
Install it from git, pinned: `uv tool install
"git+https://github.com/sandraschi/blender-mcp@bc42b4b721f5b23e96d4f80d42c4b2e45bde1420"`,
set `BLENDER_EXECUTABLE` (the variable the job runner also reads) and point the
MCP client at `blender-mcp-server`. In December 2026 the PyPI name
`blender-mcp` resolves to a different, addon-based project that announces itself
as `mcp-for-blender`, so the git pin matters. Verified over stdio: the server
lists 72 tools, `blender_status` reports Blender 5.3.1, and `blender_jobs submit`
ran a factory-reset script headless and exported OBJ and GLB.

## PhotoCraft recipes (phase 11, art slice)

`src/photocraft.rs` implements `--photocraft-recipe --request <recipe.json>
--read-root <master directory> --out-root <fresh dir> [--photocraft <exe>]`. A
recipe names one master image below the read root (relative, forward slashes, no
traversal), 1..32 ordered PhotoCraft engine commands (`steps: [{id, params?,
note?}]`), one derived output file below the write root (a single name ending in
`png`, `jpg` or `jpeg` — the formats this checkout can decode and validate),
optional `expect: {width, height}`, `attribution`, `license`, `source`,
`max_bytes` (default 32 MiB) and `timeout_seconds` (default 300, maximum 1800).

The coordinator starts `photocraft-cli mcp --headless --automation-read-root
<read> --automation-write-root <out-root>` (the job's own fresh directory), speaks
MCP on stdio (`initialize`, `notifications/initialized`, then `tools/call`), and
drives it in this order: `doc_open` the master, `command_list {compact: true}`
with the document open, `command_batch {steps, stop_on_error: true}`, `doc_export`,
`doc_inspect`. The catalogue check has to come after `doc_open`, because
PhotoCraft reports document-requiring commands as disabled until a document is
open. The derived file is then decoded (format and pixel size), hashed and
compared with `expect`; the master is hashed again afterwards so a recipe that
touched it is reported as `input_mutated`.

The receipt (stdout and `<out-root>/receipt.json`) records the engine path and the
version from its `initialize` result, the recipe copy and its digest, the master
digest and size, the document history/mode/depth, the step list with notes, the
derived digest/size/format and `input_unchanged`. Issue codes:
`missing_attribution`, `missing_license`, `missing_input`, `oversized_input`,
`missing_photocraft`, `open_failed`, `engine_failed`, `unknown_command`,
`command_disabled`, `step_failed`, `export_failed`, `missing_output`,
`oversized_output`, `invalid_output_image`, `size_mismatch`, `input_mutated`.
Exit codes: `0` derived, `2` invalid input, `3` blocked, `4` output error. A
named `--photocraft` path that is not a file is invalid input; an unset or
unusable `VPX_PHOTOCRAFT_EXE` / `PHOTOCRAFT_CLI` is reported as
`missing_photocraft`.

Install the CLI: the PhotoCraft releases ship `photocraft-cli` for macOS and
inside the Windows portable bundle (`photocraft-<version>-windows-x64-portable.zip`
contains `photocraft-cli.exe`, verified against `SHA256SUMS.txt`); from a source
checkout, `cargo install --path apps/photocraft-cli --locked`. The default
`--read-root`/`--out-root` roots must be existing directories and PhotoCraft
refuses to start without both.

Measured on the maintainer's workstation (PhotoCraft CLI 0.24.6, `3d66f4ef4`,
2026-12-10, headless): a synthetic 64 × 48 master, `image.imageSize {width: 32,
height: 24, resample: "lanczos"}` and `image.adjustments.levels {gamma: 1.05}`
gave a 32 × 24 PNG (750 bytes) with document history
`["Open", "Image Size", "Levels"]`, `input_unchanged: true`, and the master bytes
unchanged. `tests/photocraft.rs` covers the CLI without PhotoCraft (missing tool,
invalid recipes and roots, occupied output directory) and runs a real headless
recipe only when `VPX_PHOTOCRAFT_EXE` or `PHOTOCRAFT_CLI` is set; the unit tests
in `src/photocraft.rs` drive the same pipeline with a stub engine so public CI
needs no PhotoCraft install.

Still open for phase 11: permitted mechanical sound assets, materials, POV,
optional lightmap export, texture budgets, lamp/flasher state comparisons and
the listening checklist. `examples/photocraft/` holds a playfield preview recipe
and `examples/cinemagi/` a lighting plan for the lightmap slice below.

## CinemaGI lighting plans (phase 11, lightmap slice)

`src/cinemagi.rs` implements `--cinemagi-plan --request <plan.json>
[--host-script <table.vbs>] [--out <bind-all.vbs>]`. A plan is one table of facts
for a baked-light table lit by the table-independent `CinemaGI.vbs` runtime (see
[CINEMAGI.md](../docs/CINEMAGI.md) for the method): lamp binds (`key`, `name`, `kind` =
`insert`/`rgb`/`gi`/`rgb_fixed`, `lamp_type` =
`led_insert`/`led_flasher`/`led_gi`/`bulb`, `lamps`, optional `projector`,
linear `color`, `trim`, `bake` = `white`/`tinted`, `flasher`, optional
`fade_up_ms`/`fade_down_ms`), part layers (`key`, `object`, `strength`, optional
`gate` for a mover shell), air sheets, lenses, table lights (`key`, `object`,
`gi`), the manual's lamp table (`lamp` = `"21"` or `"63-65"`, `name`, `type`)
and `exceptions` (`lamp`, `code`, `reason`).

The coordinator validates the plan (VBScript identifiers for every object the
block references, gains in 0.001..=100, fades in 1..=60000 ms), emits the
deterministic `Sub GcBindAll()` block — binds in key order with their
`GcIsFlasher` marks, then part/shell layers, air sheets, lenses and table lights
ordered by key and object, `\n` line endings, sha256 in the report — and checks
it against the limits and the silent failure modes of `CinemaGI.vbs`. Fades
default from the lamp type as in the guide: LED insert 20/55 ms, LED flasher
8/40, LED GI 35/90, old-style bulb 45/140.

| Code | Rule |
|---|---|
| `too_many_binds` | more than 256 binds; `GC_MAXLAMP = 255` and the rest are refused |
| `duplicate_key` | a second `GcBind` on a key is refused, so every layer of that key drives the first lamp |
| `rgb_needs_three_lamps` | `GcBind` turns an RGB bind with fewer than three lamps into kind 0 silently |
| `extra_lamps_ignored` | kinds 0 and 2 read one lamp; `GcBind` drops the others |
| `duplicate_lamp_number` | one lamp number listed twice in the same bind |
| `rgb_colour_is_live` | kind 1 computes its colour from the three levels, so a fixed bind colour is lost |
| `double_tint` | the bake is tinted and the script tints it as well: tint once |
| `too_many_part_layers` | more than 64 part or shell layers on one key (`GC_MAXPART = 63`) |
| `too_many_air_sheets`, `too_many_lenses` | more than 4 of either on one key |
| `too_many_table_lights` | more than 1001 (`gcTL(1000)`) |
| `unbound_layer_key` | a part, air or lens layer names a key no bind drives; `GcSlot` logs it and the layer stays dark |
| `unbound_table_light_key` | a table light names a key no bind drives, so no lens can ever replace it |
| `shared_layer_object` | one object registered under two lamps: each frame the last writer wins |
| `duplicate_table_light` | the same table light registered twice |
| `manual_not_bound`, `bound_not_in_manual`, `bound_twice` | the static half of the guide's lamp audit; a lamp number counts once per bind |
| `changed_lamps_read_twice` | `Controller.ChangedLamps` appears more than once in the host script |
| `missing_gc_init`, `gc_init_repeated` | the host calls `GcInit` zero or more than one times |
| `missing_gc_frame`, `missing_gc_input` | the host never calls `GcFrame` or `GcInput` |
| `missing_gc_level`, `missing_gc_bind_all`, `missing_gc_follow` | the host defines none of the three procedures `CinemaGI.vbs` calls but does not supply |
| `options_without_apply` | the host sets a `gc` option global in a procedure and never calls `GcApply` |

Every audit line needs an answer: an `exceptions` entry with the lamp, the audit
code and a reason (3..200 characters) clears it. Exceptions that match nothing
are listed in `unused_exceptions`, so a stale answer cannot hide a later
mistake. `advisories` carries non-blocking notes: `deep_colour_low_trim` when a
deep gel (brightest channel at least 128, both others at or below a quarter of
it) is used at a trim below 1.5 — the guide's fitted red and blue GI trims were
3.4 to 4.0 against 0.8 for a white string.

The host-script check is lexical evidence, not a VBScript parser: comments (`'`
and `Rem`) and string literals are stripped, procedure headers (`Sub`,
`Function`, `Public`/`Private`) are tracked so the pasted runtime's own
definitions, its `GcApply` call inside `GcInit` and its module-level
`gcOpt = True` are not counted as host calls or option assignments, and one-line
procedures (`Sub X() : ... : End Sub`) are not analysed. `--host-script` is read
as bytes up to 8 MiB and hashed into `host_script.sha256`.

The report (stdout) records `status` (`pass` or `blocked`), `plan_sha256`,
`counts`, `issues`, `advisories`, `applied_exceptions`, `unused_exceptions`,
`bind_all` (`sha256`, `lines`, `script`) and the optional `host_script` summary.
`--out` writes the generated block to a new file only when the plan passes and
never replaces an existing file. Exit codes: `0` pass, `2` invalid input
(including unknown arguments, an unreadable request or host script, an object
name that is not a VBScript identifier, a backwards manual range and an unknown
exception code), `3` blocked, `4` output error.

Measured on the maintainer's workstation (26 December 2026; no GPU, Blender or
player involved): `examples/cinemagi/strip-lighting.json` with
`examples/cinemagi/host-hooks.vbs` passes with four binds, one flasher mark, two
part layers (one mover shell), one air sheet, one lens, two table lights, seven
manual lamp numbers and one applied exception; the block is 15 lines with sha256
`69257e61b9129decae4d9c99180da210b046805714b5e03f156480eadc0e327e`; reversing
every array in the plan leaves that digest unchanged, and two runs print
byte-identical reports. `tests/cinemagi.rs` drives the CLI (pass, blocked,
overwrite refusal, host rule violation, invalid inputs, determinism); the 18
unit tests in `src/cinemagi.rs` cover every issue code and the generator, with
`examples/cinemagi/` as the only fixtures.

**Not claimed:** no render, no Cycles or LuxCore job, no layer image and no lit
player session. The guide folder (`VLM-CinemaGI-Guide-r2z2.zip`) ships no table,
ROM, manual, video or licence for its scripts, so nothing from it is copied
here; [CINEMAGI.md](../docs/CINEMAGI.md) records the method and the values this slice
encodes.


## Visual Pinball 10.9 reference (phase 11 knowledge slice)

`--cinemagi-plan` and the other tools above act on a table; the Visual Pinball
reference covers the engine itself. `docs/vpinball/` is vpx-mcp's own knowledge
base of how Visual Pinball X 10.9 works, derived from the upstream
`vpinball/vpinball` `docs/` folder at commit
`e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779` (25 December 2026):

- chapters (hand-written summaries, each citing its upstream sources):
  `overview.md` (flavours, version identity, file layout, settings, command
  line, capture spec, frontend, Live UI, in-game UI, hotkeys, view setup),
  `physics.md` (engine and units, the 10.8 vs 10.9 physics profile and the
  conversion wizard, recommended values, nudging and plumb, plunger input, Open
  Pinball Device, latency), `rendering.md` (lights and lightmaps, fading,
  shadows, Light Radius, reflection probes, flashers and displays, tonemapping
  and HDR, stereo, VR/AR, mobile), `scripting.md` (script model, events,
  globals, VPM core scripts, 10.9 script-facing changes), `formats.md` (`.vpx`,
  VPZ pack layout, sidecars, cache and companion folders), `changelog.md` (the
  10.9.0 release digest);
- generated files: `api.md` (the script API surface parsed from the upstream
  `Script API Reference.md`: 21 sections, 553 properties with type and access,
  75 method signatures) and `upstream.json` (the complete upstream `docs/`
  listing at the pin: name, kind, size, git blob id and URL for all 40 entries:
  21 markdown, 10 text, two PDFs, two `.vpx` calibration tables, four physics
  preset files and the `img/` folder);
- `scripts/vpinball_docs.py --source <docs/> [--write|--check]` regenerates and
  checks the two generated files (downloads the pinned text documents when no
  local source is given); `tests/test_vpinball_docs.py` covers the parser, the
  manifest, the write/check round trip and that the checked-in files, the script
  and `src/vpinball_docs.rs` agree on the pin.

**Why the upstream text is not copied.** Upstream `docs/license.txt` keeps
unmarked files under the old MAME-like licence (no commercial redistribution,
complete source on modified redistributions) and marks newer sources GPLv3+.
vpx-mcp is MIT and embeds this reference in its binary, so the chapters are our
own summaries of the facts — numbers, names, API surface — with links to the
upstream documents, and the generated files carry only factual data (names,
types, parameter lists, sizes, blob ids). `docs/vpinball/README.md` records the
sources per chapter and the refresh procedure.

**`vpx_read_vpinball_reference`** (`src/vpinball_docs.rs`, read-only, `inspect`
profile, tool count 144 → 145): `{ chapter?, query?, start_line?, limit? }`.
`chapter` reads a chapter from `start_line` (1-based, non-blank lines, `next_line`
to continue, `total_lines` in the response); `query` returns the lines in which
every whitespace-separated word appears (ASCII case-insensitive), each with the
nearest heading, `total_matches` and `truncated` when the `limit` (default 50,
1–200) cut hits. The response lists all chapters with their line counts, names
the pinned upstream commit and its docs URL, and states that the text is our own
summary, not the upstream documents. The chapters are embedded with
`include_str!`: no table path, no file access at run time, no network. Six unit
tests in the module cover the embedded chapters and the API index, paging,
search (AND terms, headings, truncation), invalid requests and the source
fields.

## Automated repair (phase 10)

`src/repair.rs` implements `--repair-plan --design <machine.json> --out
<fresh.json> [--budget 1..3]`. The coordinator analyses the design with the
phase-07 layout check, repairs at most three times (one allowlisted field set per
attempt) and writes the settled design only to a destination that does not
exist. Edits are limited to numeric device fields: a `narrow_lane` or
`overlapping_colliders` nudges the more movable device away from its neighbour
(`trigger`, `target`, `rubber`, `kicker`, `plunger`, `gate`, `flipper`, then
`wall`), a `reversed_gate` rotates the gate half a turn and an `invalid_pivot`
clamps the flipper pivot inside the playfield and lifts its length above the
base radius. Polygon movers are left alone, and a pair of walls is an
`unrepairable_issue`.

Every attempt records the issue, the exact paths, old and new values and the
failure signature before and after. A repair is kept only when the new signature
is smaller and introduces no new failure code; otherwise it is rolled back
(`no_improvement`). The loop also stops on a repeated signature
(`repeated_signature`), on an issue outside the allowlist (`unrepairable_issue`)
and when the budget runs out (`budget_exhausted`); only `clean` and `repaired`
write a file. Top-level `schema_version`, `profile`, `format_version`, `table`,
`bounds`, `balls`, `assumptions`, `modules`, `slope_degrees` and the glass
heights are compared before and after and must stay byte identical
(`protected_unchanged`). Expected outcomes, tests and donor sources are never
edited: a changed donor digest still requires fresh selection and validation.
Exit codes: `0` clean or repaired, `2` invalid input (including a budget above
three and an existing destination), `3` not settled, `4` execution or output
error. `tests/repair.rs` covers a lane next to a wall, a reversed gate, a clean
design, a rolled-back repair, an unrepairable wall-to-wall lane, a destination
that is never overwritten, the budget cap and an invalid design.

## Implementing new tools

1. Add a typed request and bounded output; favor structured native responses over scraping CLI text.
2. Keep table and asset paths rooted, validate inside the worker, and never accept arbitrary shell/BIFF paths.
3. For mutations, first define the exact supported layout, expected values, dependencies, original/proposed hash evidence and deterministic validation. Refuse absent/ambiguous/unsupported records.
4. Reuse the reviewed plan, copy and opt-in source-write pipeline rather than introducing a bypass. Test stale source/assets, tampering, lock/format refusal, no-clobber, cancellation and unchanged unrelated streams.
5. Extend generated Rust tests and release MCP smoke expectations; update [tool reference](../docs/TOOL_REFERENCE.md), [capabilities](../docs/CAPABILITIES.md), [how-to](../docs/HOW_TO.md) and [roadmap](ROADMAP.md). Keep historical implementation logs separate from operational guidance.

Submit a narrow branch and PR with the exact test results, limitations, and any upstream dependency changes. See [CONTRIBUTING.md](../CONTRIBUTING.md) and [security policy](../SECURITY.md).
