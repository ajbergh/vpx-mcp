# VPX table engineering plan

[Roadmap](ROADMAP.md) · [Current capabilities](CAPABILITIES.md) · [Current tool reference](TOOL_REFERENCE.md)

**Status: implementation in progress.** Profiles, project/review workflows, selected authoring operations, and initial asset/performance/timer/visual/cabinet audits are implemented. The broader proposal and release gates below remain active; check the running server's `tools/list` before calling any tool. Prefer extending a compatible operation over adding a redundant tool.

## Compatibility architecture

The [VPXCompat refactor tracker](VPXCOMPAT_REFACTOR.md) maps upstream Go files to Rust services and proposed interfaces. Follow the [compatibility engineering plan](COMPATIBILITY.md) and [pipeline acceptance matrix](GITHUB_PIPELINE.md). Port selected upstream behavior into small typed Rust services. The following boundaries are proposed.

| Layer | Integration and invariant |
| --- | --- |
| Workspace and project | Resolve read-only script candidates within allowed roots. Bind a deployment snapshot to an immutable build receipt. A physical file hash alone cannot identify selected code. |
| Script, reference and cabinet analysis | Pass a common resolved script snapshot to each analyzer. Preserve embedded-only defaults and label the bytes analyzed. Report incomplete host coverage explicitly. |
| Native comparison and domain audits | Feed existing stored settings, geometry, sound and script evidence into versioned detectors. Reuse established pagination and unsupported-layout rules. |
| Report and automation | Use one result model for MCP, headless checks and sanitized Markdown. Stable rule IDs and subject identity drive diffs. Record separate rule and detector versions. |
| Change plans and recovery | A finding confers no write permission. Recheck table and selected-script identities before publishing a reviewed copy. Verify the post-edit selection and retain recovery evidence. |
| Optional catalog | Persist local revision history outside the project. Keep SQLite and external data sources off the critical path for builds. |

Test the same candidate in two environments, one with a folder override and one without. The binary fingerprint must match, deployment evidence must differ, and analysis must identify the bytes used. Rehearse an inaccessible search root, different case, a table rename and a rule disabled on one side. No skipped comparison may be labeled resolved.

GT-07 and CI-05–06 publish [sanitized executable evidence](COMPATIBILITY_EVIDENCE.json), a strict data-only [rule catalog](../data/compatibility-rules-v2.json) with its [schema](../schemas/compatibility-rules-v2.schema.json), and a tested [coverage matrix](COMPATIBILITY_MATRIX.md). The matrix keeps explicit player builds and platforms separate from saved VPX layouts. CI-07 profile comparison and CI-08 source-linked build evidence are partially implemented; 41 static checks run in the bounded native worker. No player execution or gameplay is claimed.

The shared [producer](../src/compatibility/mod.rs) fingerprints the table before and after a batch, resolves the selected bytes for each profile and rechecks the override inventories. Profiles sharing the same selection and decoding mode reuse observations. Script calls feed the binary audio and timer joins. The parent process compares snapshots only after both workers return. Dropping the worker future and the 120-second read deadline terminate the child. A terminated child produces no usable result. Scoped failures retain other check results. Local reports may contain script and object names. Publish only the allowlisted CI evidence.

## What success looks like

A maintainer receives physics, lighting and DOF contributions based on the same table. They can inspect each contribution, separate accidental editor changes, resolve conflicts, assemble one candidate, review validation evidence and give testers a reproducible build. The AI client can then prepare a PR using its own Git integration. Unsupported changes stay visible for manual review.

### Ownership and boundaries

| Component | Responsibility |
| --- | --- |
| VPX MCP | Local inspection, typed edits, comparison, project validation and evidence |
| [VPXTool](https://github.com/francisdb/vpxtool) | Pinned extraction, assembly and verification where supported. Contribute reusable format fixes upstream. |
| In-repository `examples/table-project-template/` | Starter repository layout, scripts, CI and contribution forms; not a separately published GitHub template |
| Individual table repositories | Source, credits, permissions, maintainers, playtesting and release decisions |
| Client and Git host | Branches, commits, PRs, review permissions and distribution |

Keep the server usable offline without GitHub, a specific generator, spike2-vpx or an asset extraction pipeline. Do not add a general shell or execute table scripts through the editing server.

## Beta 2 — reliability first

The local beta exposed 103 tools. Treat this as a snapshot. Capture the executable version and actual tool inventory for each test. Carry forward roadmap priorities 13–15.

| ID | Priority | Evidence required |
| --- | --- | --- |
| REL-01 | P0 | Inspect and edit copies of at least three trusted, authorized real tables. Record layout, operations, outcome and sanitized failures. Keep restricted inputs out of Git and CI logs. |
| REL-02 | P0 | Compare unrelated native records byte for byte. Exercise stale inputs, unsupported records, cancellation, backup, rollback and recovery. |
| REL-03 | P0 | Run the generated dependent replay benchmark and representative table workloads. Report host, versions, input size, plan/apply time, peak memory and logical equality. |
| REL-04 | P0 | Track VPX 10.7, 10.8 and 10.9 separately by editor build, file layout, inspection, native edit, round trip and gameplay. Mark untested cells explicitly. |
| REL-05 | P0 | Test Codex CLI and the VS Code Codex extension separately. Verify native discovery, version query, table enumeration and metadata read without shell fallback. |
| REL-06 | P1 | Diagnose unavailable binaries, inaccessible roots, dependency versions and permissions without exposing secrets. |
| REL-07 | P1 | Return stable error codes, affected operation, recoverability and next action. Test malformed and incompatible inputs. |
| REL-08 | P1 | Windows setup utility previews configuration, preserves existing settings and verifies a clean installation. |
| REL-09 | P2 | Restore Linux and macOS CI and packaged smoke checks before claiming renewed support. |

Candidate diagnostics: `vpx_doctor`, `vpx_get_capabilities`, `vpx_check_environment`, `vpx_check_compatibility`, `vpx_validate_installation`. Consolidate overlapping checks. Record controlled manual results using [runtime validation](RUNTIME_VALIDATION.md) separately from static results. A successful stdio test alone cannot verify any particular host integration.

The read-only `scripts/preview_setup.py` utility now parses existing Codex TOML or VS Code JSON, reports whether a VPX entry exists without exposing its contents, renders a proposed configuration, and can invoke `vpx-mcp --doctor` for readiness. It never writes client configuration; actual native client discovery remains a separate REL-05 validation.

### Capability profiles

Offer focused discovery while preserving existing clients. The initial implementation reads `VPX_TOOL_PROFILES` as a comma-separated union. Unset or `full` preserves the full tool inventory. `inspect`, `audit`, `author` and `optimize` filter registered routes in both tool discovery and invocation. Unknown profiles, duplicates and combining `full` with another profile fail startup. Profiles are visibility controls only: they do not enable source writes, bypass authorization or constrain the other configured filesystem roots.

The `project` and `cabinet` profiles are available. `cabinet` groups static ROM, stored-reference and lexical integration evidence, plus known component-path checks under optional `VPX_CABINET_INSTALL_A_ROOT` and `VPX_CABINET_INSTALL_B_ROOT` directories. It does not resolve dynamic paths or prove a dependency absent when known candidate files are missing. The optional `runtime` profile remains unavailable. Do not expose a profile until its tools and protocol tests are delivered; profile selection never authorizes writes or execution.

| Profile | Intended scope |
| --- | --- |
| inspect | Inventory, metadata, scripts and dependencies |
| audit | Consistency, references and QA |
| author | Typed change plans and eligible edits |
| project | Workspaces, builds and contribution review |
| optimize | Asset, mesh and performance analysis |
| cabinet | Cabinet dependency diagnostics |
| runtime | Optional isolated test controller |
| full | All available categories subject to independent authorization |

Illustrative future client configuration. The final two variables are proposals.

```toml
[mcp_servers.vpx]
command = 'D:\VPinballX-10.9.0\vpx-mcp.exe'

[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPinballX-10.9.0\Tables'
VPXTOOL_PATH = 'D:\VPinballX-10.9.0\vpxtool.exe'
VPX_TOOL_PROFILES = 'inspect,audit,author'
VPX_PROJECTS_ROOT = 'D:\VPX-Development'
```

Profiles control visibility only. They cannot authorize writes, widen host roots or enable runtime execution. Keep read-only defaults, private staging, reviewed plans, no-clobber output, explicit opt-in and mandatory backups for source replacement.

## 0.2 — reproducible table projects

### Proposed vpx-project.toml

```toml
[project]
name = "Example Table"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Example Table.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
```

These versions illustrate a test combination. Require independent compatibility evidence. Resolve relative paths under an approved root, reject traversal, link escapes and source/output overlap. A repository manifest cannot choose an arbitrary executable or relax host policy.

R12–R16 provide strict schema-version-1 TOML through `vpx_project_discover` / `vpx_project_open`, private staged extraction and assembly, round-trip comparison, aggregate semantic coverage, and editor-save review. `VPX_PROJECTS_ROOT` must be a separate existing directory; project paths are relative to it. Source and build directories must be safe, disjoint relative paths, the build filename must be a single `.vpx` name, and existing declared paths cannot traverse symlinks or reparse points. Manifest toolchain values are descriptive only. Unknown fields, unsupported schema versions, and policies that weaken host write/backup safeguards are rejected. Extraction and assembly require `VPX_ENABLE_PROJECT_WRITES=1`, use VPXTool 0.40.6, validate private staging and refuse existing destinations; neither modifies a source table.

| Candidate operations | Contract |
| --- | --- |
| `vpx_project_init`, `vpx_project_open` | Initialize an empty workspace or validate a versioned manifest without overwriting user files. |
| `vpx_project_status`, `vpx_project_manifest` | Report source/build drift, inventory, fingerprints and toolchain identity. |
| `vpx_project_init`, `vpx_project_extract`, `vpx_project_assemble` | Initialize an absent source destination, establish an extraction baseline, and use VPXTool 0.40.6 to assemble and verify a snapshot. All writes are opt-in and no-clobber. |
| `vpx_project_roundtrip` | GT-04 preservation checks compare a verified source snapshot to an exact VPX base and optionally repeat assembly. The report identifies observed metadata, selected semantics, supported asset changes, loss, and the narrowly verified empty-tag normalization. Raw differences remain available. |
| `vpx_compare_coverage` | Implemented aggregate comparison over exact streams, named objects/assets and optional selected fields; reports coverage gaps instead of claiming semantic equality. |
| `vpx_project_review_editor_save` | Implemented read-only review against a caller-pinned base SHA-256 and expected scope. Reports incidental, ambiguous and unclassified changes; does not apply them. |
| `vpx_project_clean` | Preview and remove only explicitly approved generated artifacts recorded by the project. |

### Round-trip gate

1. Fingerprint an authorized original and inventory its streams, objects, script, dependencies and media.
2. Extract to a fresh directory, assemble a new copy, verify structure, audit and extract again.
3. Compare both extracted trees and native inventories. Report exact matches, understood serialization changes, semantic drift and unknown differences separately. The current allowlist of understood serialization changes is empty until a specific normalization is verified against the pinned tool.
4. Fail closed on missing data, unexplained records, ambiguous identities or format upgrades. Repeat the build with the same inputs and check for new drift.
5. Use extracted source as authoritative only for proven layouts. Retain the original locally for unsupported cases. Record manual gameplay evidence independently.

### Community workflow

Use one repository per table. Keep the pinned extraction layout under `src/table/`, optional authorized artwork, Blender and audio sources under `assets/`, helper scripts under `scripts/`, and baselines and playtest notes under `tests/`. Ignore disposable builds, local settings and NVRAM. Use LFS for appropriate large binaries and coordinate edits to shared textures and models.

- **Editor authors** build a working copy, edit in VPX, save separately, then call `vpx_project_review_editor_save` with the exact base SHA-256 and expected object/asset/field/script/setting scope. The report retains out-of-scope and unclassified differences for review; it does not apply them.
- **MCP contributors** start from the same fingerprint, work on a short-lived branch, preview a typed change, rebuild and attach the report.
- **Testers** use authorized candidate builds and record versions, reproduction steps, screenshots and cabinet or VR observations.
- **Maintainers** request specialist review for physics, scripts, artwork, lighting, cabinet or VR changes. Revalidate the combined candidate, squash approved changes into protected main and tag releases with credits, dependencies, checksums and known issues.

`vpx_project_check` provides schema-v2 JSON and Markdown for the required static build gate. It verifies current source, manifest, output and toolchain against the receipt, then reports native parse, MAC, reference resolution and embedded script diagnostics. Use `vpx_project_deployment_status` to bind an explicit player profile and effective script to that verified candidate. Preserve release approvals and manual playtesting as separate records for the exact deployment. [Receipt contract](GITHUB_PIPELINE.md#project-integrity-and-deployment)

The in-repository starter at [`examples/table-project-template/`](../examples/table-project-template/) supplies a versioned manifest, metadata validation, pinned no-clobber build example, CI, CODEOWNERS placeholder, issue form and contribution template. It contains no table assets and is not a separately published GitHub template repository. Use public source only with redistribution rights. Where appropriate, use authorized private collaboration or distribute permitted changes against a separately obtained base. Keep ROMs external. Never publish restricted content through reports, patches or CI artifacts.

## 0.3 — contribution review and merging

### A. Explain what changed

Build on `vpx_compare_native`, `vpx_compare_objects`, `vpx_compare_assets`, `vpx_compare_object_fields` and `vpx_compare_tables`. Combine fingerprints with decoded fields. Report covered and uncovered differences, scope, source identity and truncation. Never interpret an incomplete comparison as equality.

| Candidate views | Evidence |
| --- | --- |
| `vpx_diff_summary`, `vpx_diff_classify` | Added, removed and modified items, intended scope, risk and unknowns |
| `vpx_diff_script`, `vpx_diff_dependencies` | Event handlers, functions, references and unresolved dynamic dependencies |
| `vpx_diff_physics`, `vpx_diff_geometry` | Before/after values, units, shape, position and control points |
| `vpx_diff_lighting`, `vpx_diff_materials` | Lights, rendering, materials and associated assets |

Acceptance example: save a lighting contribution that also changes flipper strength. The report must isolate both changes, flag physics as outside scope and let the reviewer retain only the eligible lighting edit. Preserve unclassified editor churn for inspection.

### B. Exchange reviewed changes

Implemented operations: `vpx_changeset_create`, `vpx_changeset_inspect`, `vpx_changeset_validate`, `vpx_changeset_apply` and `vpx_changeset_reverse`.

Illustrative payload with an abbreviated fingerprint. Final property names must match the typed edit schema.

```json
{
  "schema_version": 1,
  "base_fingerprint": "sha256:...",
  "description": "Improve GI lighting",
  "changes": [
    {
      "operation": "update_property",
      "object_type": "Light",
      "object": "GI_01",
      "property": "intensity",
      "before": 1.2,
      "after": 1.5
    }
  ]
}
```

The portable envelope wraps a typed same-source batch preview, binding each operation to its target, expected value, source fingerprint and checked inputs. Apply requires exact content ID, explicit confirmation and a bounded single-use transaction; it revalidates before publishing a no-clobber candidate copy with readback evidence. Reverse currently supports only scripts and scalar property edits and only when the current state matches the expected result and the inverse is lossless. Unsupported schema, stale base, ambiguous targets and missing assets are refused. Otherwise use a separately verified original or backup.

### C. Merge two contributions against a common base

Candidate operations: `vpx_merge_analyze`, `vpx_merge_conflicts`, `vpx_merge_plan`, `vpx_merge_preview`, `vpx_merge_apply`, `vpx_merge_validate`.

Compute base-to-left and base-to-right deltas. Resolve identities against the base, check the combined dependency graph, present a deterministic plan and require review. For additional contributions, retain provenance and recheck the common ancestor at each step.

| Situation | Decision |
| --- | --- |
| Different objects or independent properties | Propose combination only after dependency and coupled-value validation |
| Identical edits to one property | Deduplicate |
| Divergent values, delete versus edit, or ambiguous rename | Block and request a decision |
| Independent script functions | Merge disjoint supported fragments into a reviewed plan after rebasing and combined validation; whole-script, overlapping and unsupported edits remain blocked or manual-review-only |
| Competing binary assets | Require explicit selection |
| Dynamic references, unknown records or unsupported layouts | Preserve unchanged bytes where proven safe, otherwise refuse |

Test order-independent eligible edits, conflicting edits, stale bases, duplicate identities, cancellation and rollback. Compare the assembled candidate against the reviewed plan. Fail on unexpected changes. Emit versioned JSON and a concise Markdown report for CI with fingerprints, tool versions, coverage, conflicts, validation findings and outstanding manual checks.

The change-set and merge routes are implemented. Disjoint supported script fragments can be merged into a bounded preview and validated against the common base; unsupported operation kinds still require manual review. `vpx_project_review_editor_save` and `vpx_compare_coverage` cover scoped/incidental change review and explicit comparison coverage; selected object-field comparisons now also summarize changed fields by geometry, physics, rendering, flags, mesh, and references domains. These summaries remain bounded to supported decoded fields and do not replace exact stream evidence.

## 0.4 — broader authoring

Extend the existing typed authoring matrix. Track read, create, update, duplicate and remove support independently for each layout.

| Objects | Coverage to expand |
| --- | --- |
| Flippers, bumpers, kickers | Physics, geometry, appearance and animation |
| Walls, ramps, rubbers | Collision, slingshots, surfaces, wire ramps, control points and shape |
| Primitives, lights, flashers | Meshes, transforms, materials, rendering, shape and fading |
| Triggers, hit targets, spinners, gates | Activation, animation, limits, movement and collision |
| Plungers, decals, text boxes | Mechanical settings, placement, display and rendering |

Reviewed selection/group transforms, bulk property edits, collection editing, and conservative dependency-aware rename/removal are implemented for explicitly supported layouts. Wall/ramp/rubber, shaped playfield-light and supported flasher drag-point transforms include planar reflection through negative scale factors. Typed center edits support translation and reference alignment for flippers, bumpers, kickers, gates, plungers, spinners, timers, decals, point lights and point triggers, alongside primitive/hit-target centers and positioned flashers. Rename remains limited to unreferenced items with an empty script; removal is limited to eligible final catalog slots, with no cascade or reindexing. For authorized cross-table copies, map assets and dependencies explicitly. Grouped GI intensity edits preserve color and unrelated objects. Broader object-layout, lifecycle and 3D-transform coverage remains incomplete; unsupported optional fields fail closed and exact unrelated-record preservation is tested.

`vpx_plan_group_transform` covers common-pivot planar translation, rotation and scaling for explicit wall/ramp/rubber, canonical invisible polygon-trigger, shaped playfield-light and supported flasher selections, plus alignment to a separately identified unchanged reference by axis and min/center/max anchor. Negative scale factors reflect selected coordinates around the corresponding pivot axis. Typed center edits additionally cover translation, rotation, scaling and alignment of anchor coordinates for flippers, bumpers, kickers, gates, plungers, spinners, timers, decals, point lights, point triggers, positioned flashers, primitives and hit targets. Center-only transforms move the anchor while preserving object orientation and dimensions. Polygon trigger centers remain coupled to the control-point mean; noncanonical trigger centers fail validation. Reflections preserve control-point order, so reflected contours reverse winding; collision/runtime behavior is not verified. The operation returns a normal validated authoring sequence of at most 16 steps, preserves point Z and unrelated records, and refuses part-group members or unsupported layouts. Multi-object typed property edits can be composed with `vpx_plan_batch`; transforms for other object layouts, 3D operations and automatic dependency rewriting remain unsupported.

The initial TextBox lifecycle is also supported for append, configured duplication and tail removal. Coordinates use the 1000×750 backdrop space; creation places the first corner at x/y and defaults to a 100×50-unit rectangle, while duplication moves both corners and preserves the original rectangle dimensions. Read-only inspection covers display/rendering state; reviewed typed edits cover transparency, an explicitly stored DMD flag and font/background RGB. This does not add script/event wiring or display/runtime validation.

## 0.5 — auditing and optimization

Extend existing mesh audits, mesh previews and consistency checks. Rank findings by evidence, likely impact, uncertainty and modification risk.

| Candidate operations | Findings |
| --- | --- |
| `vpx_audit_textures`, `vpx_audit_audio`, `vpx_audit_materials` | Dimensions, sample sizes, redundant definitions and references |
| `vpx_find_duplicate_assets`, `vpx_find_unused_candidates` | Exact duplicates, potential orphans and unresolved script references |
| `vpx_audit_timers` (initial) | Stored enabled state/interval and lexical Timer event candidates; no scheduling/runtime claim |
| `vpx_audit_rendering` | Dynamic lights, reflections, geometry and rendering-quality evidence |
| `vpx_audit_performance`, `vpx_estimate_memory`, `vpx_plan_optimization` | Prioritized actions, decoded texture and mesh estimates, assumptions and tradeoffs |

Preserve UV seams, normals, winding, material assignment and collision semantics. Never auto-delete potential orphans. A generated regression includes an image referenced through a computed script name and confirms it is reported only as `potentially_unreferenced`, with a clear dynamic-name limitation; this does not prove that the asset is unused. Separate archive size, estimated decoded memory and measured runtime changes. Do not infer FPS improvements from static analysis.

`vpx_audit_assets` returns schema-v3 evidence, groups exact stored image/sound payload duplicates, reports potentially unreferenced image/material candidates from stored reference edges, and reports sounds without matching literal `PlaySound`/`StopSound` calls. It summarizes image dimensions/payload presence, sound payload-byte ranges/WAV profiles, finite material roughness/wrap-lighting/opacity ranges, and bounded direct observations for zero image dimensions, unlinked images without payload, empty sound payloads and zero WAV format fields. For known PNG/JPEG path extensions, bounded payload validation also reports decode-policy failures and stored-versus-decoded dimension mismatches; unknown formats are explicitly counted and skipped. Stored sound payloads and metadata are checked against the bounded plain-PCM policy; failures may be another format or unsupported parameters, not corrupt audio. These are structural checks only, not texture/audio/material/rendering quality verdicts. Sound payload bytes do not estimate decoded memory. Sound candidates are suppressed when script analysis is incomplete or any dynamic sound calls are present; ambiguous catalog names are reported as unassessed. Helper indirection and external/runtime references may still use a candidate. The tool never recommends automatic deletion. `vpx_audit_timers` reports stored timer enabled state, interval and backglass flag, plus lexical Timer event-handler candidates; it does not claim scheduling or execution. Schema-v2 `vpx_audit_performance` adds bounded mesh-review prioritization based on exact unused decoded vertex-buffer bytes and points to a per-primitive preview; it does not estimate final savings or optimize automatically. Dedicated texture/audio/material quality judgments, broader rendering analysis, and cross-domain optimization tradeoff recommendations remain outstanding.

Status update: schema-v3 `vpx_audit_performance` now includes domain-separated resource tradeoff profiles for mesh, image and sound measures. This closes the cross-domain comparison item above; dedicated quality judgments and broader rendering analysis remain outside the implemented scope.

## 0.6 — physics and gameplay

Compare flippers, gravity, friction, slope, rubber elasticity, ball mass and size settings. Inspect symmetry, collision geometry, ramp entrances and exits, potential traps, alignment and clearance. Identify nFozzy physics, Fleep sound integration, flipper correction, rubber dampening, dynamic ball shadows, rolling and drop sound routines through script and object evidence.

Report locations, confidence and missing links before considering migration. Compare two fixtures with one known flipper change and a partially integrated routine. Confirm actual ball behavior through controlled playtests.

Current static support includes `vpx_get_table_settings`, `vpx_physics_material_catalog`, selected typed-field comparison through `vpx_compare_coverage`, and `vpx_analyze_physics`. The analysis combines stored global settings, finite physics-material ranges, per-object physics/override/material-reference counts, and literal framework-name candidates with source line numbers. Candidate matches are not proof of framework integration, and the report provides no recommended physics target values. Dynamic script behavior, geometry quality, ball motion and gameplay equivalence are not established; controlled playtests remain separate.

## 0.7 — lighting and visuals

Candidate operations: `vpx_analyze_lighting`, `vpx_analyze_gi`, `vpx_analyze_flashers`, `vpx_analyze_materials`, `vpx_analyze_shadows`, `vpx_plan_lighting_adjustment`, `vpx_compare_render_settings`, `vpx_compare_screenshots`.

Inventory GI and flasher relationships, intensity distributions, fades, textures, transparency, reflections, materials and shadow integration. Propose separate desktop, cabinet and VR presets with tradeoffs. Test a scoped adjustment against protected fields. Compare supplied screenshots only with documented camera, lighting state and render settings. Flag incomparable captures.

Current support includes the read-only typed light/flasher and material catalog, exact native and selected decoded-field comparisons through `vpx_compare_coverage`, and schema-v4 `vpx_analyze_lighting`. The analysis inventories stored light/flasher/reflection metadata, shared state-source links and primitive/flasher rendering configuration (visibility, static/3D mesh, image/material/map settings), counts unresolved stored image/material links, and proposes median intensity/falloff values for visible desktop role groups with at least three peers. Configuration and missing-link counts are not renderer results; these VPX 10.8 desktop values are heuristic, unvalidated review candidates. The report does not infer GI behavior from state links or establish visual quality; dynamic/script-driven references are outside the missing-link counts. `vpx_compare_screenshots` reports exact pixel metrics only when two rooted PNG/JPEG captures have matching caller-supplied camera, render-settings and lighting-state metadata and dimensions. Metadata is not independently verified; no perceptual score, rendered-output prediction or gameplay equivalence is provided.

The current lighting report is schema-v4: unresolved image/material counts are additionally grouped by source type and stored relation. The performance report is schema-v3: its resource-tradeoff profiles compare stored and estimated measures for mesh, image and sound domains without a combined score or runtime-savings prediction.

## 0.8 — cabinet and dependency diagnostics

Start read-only. Compare two configured installations and report detected, required, missing and uncertain dependencies with supporting paths or script references.

| Integration | Inspect |
| --- | --- |
| DOF and SSF | Event mappings, conflicts, missing calls and positional sound |
| B2S and PinMAME | Backglass dependencies, ROM references and configuration |
| FlexDMD, UltraDMD and Freezy DMD | Initialization, legacy usage and configuration |
| VR and PuP-Packs | Room and mode detection, triggers and dependencies |
| External VBS | Resolution, compatibility and version differences |

Test a working 10.8 setup against a clean 10.9 setup with a deliberately missing dependency. Report uncertainty for dynamic paths. Require separate authorization for installation changes.

## 0.9 — controlled runtime testing

Evaluate an optional isolated local companion. Require explicit selection of a trusted table, executable and dependencies, bounded runtime, resource controls, cancellation and cleanup. Disable automatic execution of untrusted PR artifacts. Keep ordinary inspection independent of the companion.

Collect startup results, script errors, screenshots, available event traces, FPS, frame time and CPU/GPU/memory readings where supported. Compare repeated runs with matching host, settings and test conditions. Mark unavailable metrics explicitly. Test timeout, forced cleanup, failed initialization and successful launch. A launch smoke test cannot certify gameplay.

## 1.0 — release decision

- [ ] Publish target-specific script resolution and compatibility evidence with pinned rules, regression fixtures, explicit gaps and reproducible deployment records.

- [ ] Record results for at least 25 authorized representative tables, including known exclusions and supported layouts.
- [ ] Pass every supported mutation preservation regression and demonstrate recovery after injected failures.
- [ ] Validate extraction and assembly per supported layout. Reproduce versioned change sets and show all conflicts explicitly.
- [ ] Publish client and platform matrices covering Codex CLI, VS Code and selected additional clients, each backed by actual results.
- [ ] Document API stability, schema migration, setup, contributor workflows, limitations and troubleshooting.
- [ ] Verify versioned packages and checksums. Keep runtime support optional and isolated.
