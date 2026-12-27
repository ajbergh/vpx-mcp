# MCP tool reference

The current working tree registers **155 tools**. The live MCP `tools/list` input schemas define exact nested fields and enum values. See [How-to](HOW_TO.md) for requests, [Capabilities](CAPABILITIES.md) for limits, the [tutorial](TUTORIAL.md) for a worked example and [What can I do?](WHAT_CAN_I_DO.md) for tasks. Command-line equivalents and environment variables are in the [CLI and environment reference](CLI_REFERENCE.md).

Set `VPX_TOOL_PROFILES` to a comma-separated combination of `inspect`, `audit`, `author`, `optimize`, `project` and `cabinet` to filter tool discovery and reject calls to hidden tools. Unset or `full` keeps the complete inventory. The `cabinet` profile exposes static dependency evidence only; `runtime` is not currently supported.

## Request conventions

- Tool arguments are JSON objects. A question mark in this reference denotes an optional field, not a literal key suffix.
- Table paths are relative to VPX_TABLES_ROOT; external media and mesh paths are relative to VPX_ASSETS_ROOT.
- Object and asset indices are zero-based and revision-local; script lines start at 1. Pagination uses returned cursors and the same unchanged source/filters.
- Planners return complete review manifests; validators take the exact object as `plan`. Source-table writes retain their existing separate authorization/backup requirements. Project extraction and assembly write project artifacts only and require `VPX_ENABLE_PROJECT_WRITES=1`.
- Native calls return typed structured JSON; VPXTool adapter calls return a command report (command, exit_code, exit_success, status, stdout, stderr, truncated, json). Diagnostic nonzero exit codes require interpretation; parsed JSON can be null.
- `vpx_create_table` is write-capable/non-overwriting; `vpx_apply_source_edit` and `vpx_restore_backup` are destructive. Project extraction/assembly never modify source tables; round-trip and editor-save review use private staging or read-only comparisons.

## Discovery and core inspection

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_version` | `{}` | Check the embedded VPXTool version. |
| `vpx_list_tables` | `max_depth?, limit?` | Discover VPX files in the configured local table root; returns relative paths and file sizes. |
| `vpx_table_summary` | `path` | Structured native table summary: metadata, stored counts, lock state, script size and the stored format number with an explicit `format_version_supported` flag for 1072 and 1080. No media decoding. |
| `vpx_get_table_fingerprint` | `path` | Compute streaming SHA-256 and size of a source VPX for read-only change planning. Does not verify VPX integrity. |
| `vpx_get_table_info` | `path` | Read embedded table metadata. |
| `vpx_get_game_data` | `path` | Inspect global table settings. |
| `vpx_get_rom_name` | `path` | Identify the ROM name and the controller the script talks to. Reads the `cGameName` constant for any controller, not only VPinMAME, and returns `{ "rom", "source", "controller", "pinmame" }`: `rom` and `source` are null for a script without a ROM constant, `controller` is `pinmame`, `vpmu`, `spike2vpx`, `unspike`, `padspike2`, `spike2`, `none` or `unknown`, and `pinmame` tells whether VPinMAME helpers are used. |
| `vpx_describe_controller` | `path` | Describe the controller binding: `controller`, `evidence` lines, the `rom` constant, `pinmame_helpers`, `conversion_markers`, `script_includes`, and `system_hint` / `system_hint_basis` (unknown without a controller profile). Lexical, read-only. |
| `vpx_extract_script_symbols` | `path`, `profile?`, `offset?`, `limit?` | The script's device-symbol table: `counts` per kind (switch, pulse, driver, lamp, setlamp, gi, event, unresolved), one page of `sites` (integer `argument`, `access`, `line`, enclosing `sub`, `pattern`, `handler`) and `by_argument`. Integer literals only; expressions are `unresolved` and never evaluated. Profiles: `vpm-compatible` (default), `plain-light`. |
| `vpx_export_object_index` | `path`, `types?`, `include_points?`, `offset?`, `limit?` | One call with `(name, type, x, y)` for every game item, plus type-specific size shorthand, layer, part group, surface and collections. Default page 2,000 rows, maximum 20,000, 8 MB JSON ceiling. |
| `vpx_export_image` | `path`, `name`, `out` | Write one stored image payload by name to a fresh file under `VPX_OUTPUT_ROOT`; returns the file SHA-256, stored form, size and catalog fields. Ambiguous names are refused; a linked image is reported instead of a placeholder. |
| `vpx_audit_conversion` | `path` | Static audit of a converted script: `conversion-controller-mix`, `handler-target-missing`, `lamp-target-missing` and `rom-constant-unresolved`, with `rules_run` and the `rules_not_run` reasons (`device-range` needs a controller profile, `device-unmapped` a device map). |
| `vpx_create_backup` | `path`, `label` | Copy a table into `VPX_OUTPUT_ROOT/labelled-backups/` under a name derived from the label and the source SHA-256. Refuses to clobber, records both digests, and only reads the table. |
| `vpx_plan_script_replace` | `path`, `expected_source_sha256`, `script_file`, `expected_script_sha256?`, `expected_new_sha256?`, `simplify_whitespace?` | Plan a whole-script replacement from a script file below `VPX_ASSETS_ROOT` — no 8 KiB inline cap, bounded by the 8 MiB script limit. The manifest carries both SHA-256 values, byte and line counts, `Option Explicit` presence and the Sub/Function summary, and binds the file by digest instead of inlining its text. Apply it with `vpx_validate_change_plan` → `vpx_apply_source_edit`. |
| `vpx_diff_script_structure` | `original_path`, `modified_path`, `unified?` | Compare two tables' embedded scripts per `Sub`/`Function`/global block: `added`, `removed`, `changed`, `unchanged` with line counts and the first differing line, plus the device-symbol delta (arguments added, removed, or moved to another line). Optional unified diff, capped at 500 KB. |
| `vpx_plan_device_map` | `path`, `inventory`, `hints?`, `transform?`, `screen?`, `max_distance?`, `ambiguity_margin?` | Propose `device → object` rows from an emulator device inventory (`vpx-device-inventory-v1`) below `VPX_ASSETS_ROOT`: nearest acceptable object per device with `distance_units`, `alternatives`, and explicit `unresolved`/`ambiguous` lists. Hints (`{"switch.9": "Sw9"}`) override the coordinates. Never writes a map. |
| `vpx_validate_device_map` | `path`, `map`, `profile?`, `inventory?` | Check a device map (`vpx-device-map-v1`) against the table and the script symbols: `stale-table`, `stale-script`, `object-missing`, `object-shared`, `object-type-mismatch`, `number-unmapped`, `number-unused`, `duplicate-manual-reference`, `device-range` (with a controller profile) and `device-missing-row` (with an inventory). `notes` says what could not be checked. |
| `vpx_list_contents` | `path` | List paths in the extracted-table representation without extracting files. |
| `vpx_verify_table` | `path` | Check VPX signature or MAC integrity. Does not prove runtime compatibility. |
| `vpx_audit_table` | `path` | Report consistency and script findings; inspect exit status and output. |
| `vpx_optimize_preview` | `path` | Preview optimization via forced dry-run; does not rewrite the table. |
| `vpx_project_discover` | `max_depth?, limit?` | Discover valid versioned project manifests under `VPX_PROJECTS_ROOT` (`max_depth` 1–8, default 4; `limit` 1–1000, default 100); report invalid manifests separately. |
| `vpx_project_open` | `path` | Validate and read a `vpx-project.toml` using a root-relative project path. Does not execute manifest values. |
| `vpx_project_init` | `path, name, version, confirm, build_filename?` | Create a schema-v1 manifest in a new or existing project directory. The extraction destination stays absent. Requires `VPX_ENABLE_PROJECT_WRITES=1` and `confirm=true`. The default build filename is the project name followed by `.vpx`. |
| `vpx_project_check` | `path` | Return schema-v2 JSON and Markdown with `status`, `lifecycle`, `build_state`, receipt, drift codes, source preflight, VPX parse/MAC and aggregate static diagnostics. Require `status=passed` for the static build gate. |
| `vpx_project_extract` | `project, table` | Extract a table-root-relative VPX using VPXTool 0.40.6 and private staging. Validate the source tree and publish an extraction receipt. Requires project write opt-in and an absent extraction destination and receipt. |
| `vpx_project_assemble` | `project` | Assemble a verified private source snapshot. Compare current inputs and tool identities before publishing the candidate and `provenance.json` without overwrite. Requires project write opt-in. |
| `vpx_project_deployment_status` | `path, profile, deployed_table?, expected_deployment_sha256?` | Revalidate required build evidence and resolve the effective script. An optional copy under the table root must match the build bytes. Compare a previous deployment digest to detect drift. Returns `recorded`, `verified`, `stale` or `incomplete`. Read-only. |
| `vpx_project_roundtrip` | `project, table, repeat_assembly?` | Privately assemble and verify a source snapshot, then compare native streams and extracted trees. Schema v2 reports exact bytes, observed metadata, selected semantics, identified assets, measured loss, verified narrow normalization and unknowns. Set `repeat_assembly=true` to compare two independently verified candidates from the same snapshot. Requires VPXTool 0.40.6. |
| `vpx_project_review_editor_save` | `project, base_table, edited_table, expected_base_sha256, scope, query?` | Compare an editor save against a caller-pinned base. Classifies named changes against expected object/asset/field/script/setting scope; incidental, ambiguous and raw-stream changes remain visible. Read-only and never applies changes. |
| `vpx_project_create_working_copy` | `project, destination, profile?` | Assemble a verified base VPX from project source and publish a disposable `editor-copy.vpx` + `working-copy.json` into a fresh `VPX_OUTPUT_ROOT` directory. Requires `VPX_ENABLE_PROJECT_WRITES=1`. Never launches VPX. |
| `vpx_project_plan_import` | `project, working_copy, edited_table?, scope, profile?` | Revalidate base and effective script, compare an editor save against the working copy, classify in-scope, incidental, unsupported, verified-normalization, rename/ambiguity, unresolved-native and sidecar-shadowing findings. Read-only. |
| `vpx_project_select_changes` | `project, working_copy, edited_table?, scope, selected_ids?, excluded_ids?, acknowledge_unresolved_native?, description, profile?` | Select approved edits by object/field/subsystem, reject unsupported selections and unacknowledged unresolved native differences, and build a preview report. Read-only. |
| `vpx_project_export_changeset` | `project, working_copy, edited_table?, scope, selected_ids?, excluded_ids?, acknowledge_unresolved_native?, description, profile?` | Export a bounded, content-hashed `ImportChangeSet` (`vpx-mcp-editor-import-v1`) with preconditions, target identities, dependency evidence and optional 2–8 op `changeset::ChangeSet`. Read-only. |
| `vpx_project_apply_import` | `project, working_copy, output_name, changeset, expected_import_id, confirm_apply, ttl_seconds, candidate_source_directory?, profile?` | Revalidate base and effective script and apply only approved editor-import operations via a single-use no-clobber transaction to `VPX_OUTPUT_ROOT` (with optional fresh VPXTool source extraction). Requires `VPX_ENABLE_WRITES=1`. |
| `vpx_project_verify_import` | `project, working_copy, candidate_path, changeset, candidate_source_directory?, profile?` | Independently rebuild from `base.vpx` + `changeset`, compare logical/binary state against the published candidate, verify MAC, intended edits, preserved excluded fields and zero extra semantic edits. Read-only. |
| `vpx_project_reverse_import` | `project, working_copy, candidate_path, changeset, profile?` | Generate a preview-only rollback `ImportChangeSet` (and 2–8 op `portable_changeset` when applicable) from an applied candidate back to `base.vpx`. Read-only. |

The round-trip report retains its coarse `status` and raw `native_comparison`. Use `preservation.stream_findings` to join category evidence to a native stream's `index`. One stream can have multiple categories, for example a confirmed script change and an unexplained record loss in GameData. `unassessed_streams` counts changes beyond the native detail page. `reextraction_matches_source_snapshot` shows which project entries were absent after assembly and re-extraction. Each tree report counts all changes even when its detail page is full. Physical compound-file differences remain unassessed when binary hashes differ. [Preservation rules and evidence](GITHUB_PIPELINE.md#round-trip-preservation)

## Objects, geometry and meshes

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_find_game_items` | `path, query?` | Find game items by name, type or exact asset reference, with structured metadata and file-order pagination. No media payloads returned. |
| `vpx_get_game_item` | `path, index` | Read one game item's structured metadata and image/material/group references by zero-based file index. |
| `vpx_get_object_properties` | `path, index` | Inspect selected type-specific stored geometry, physics, rendering, flags and asset names. Supported properties cover flipper, bumper, light, flasher, primitive, kicker, ramp, rubber, wall, plunger, spinner, gate, trigger, hit target, timer, decal and text box. Never returns meshes or full drag-point arrays. |
| `vpx_get_editable_properties` | `path, index` | List finite stored numeric properties supported by the editor for one object, current values, policy bounds and exact BIFF record eligibility. Read-only; does not authorize writes. |
| `vpx_get_control_points` | `path, index, start?, limit?` | Read a bounded page of stored control points for walls, ramps, rubbers, triggers, lights or flashers. Returns coordinates, smoothing, texture/slingshot flags and source fingerprint; no generated mesh. Read-only. |
| `vpx_get_primitive_mesh` | `path, query` | Inspect an existing primitive base mesh by index and exact name; optional source hash and bounded vertex/triangle pages. Returns native bounds, hashes and index topology diagnostics. No animation decoding, export files or runtime validation. Read-only. |
| `vpx_audit_table_consistency` | `path, query` | Combined source-bound static mesh, control-point policy, reference, upstream audit and MAC evidence; independent cursors. |
| `vpx_audit_meshes` | `path, query` | Audit bounded item-slot pages for native primitive mesh complexity, topology diagnostics, failed slots and source-bound page totals. |
| `vpx_audit_performance` | `path, query` | Schema-v3 aggregate of source-bound static mesh, image and audio sizes with bounded estimates and incomplete coverage. Includes a cross-domain resource profile comparing stored payload and decoded estimates where available; measures use different bases and are not a combined savings score. Ranks bounded mesh-preview candidates by unused decoded vertex-buffer bytes and provides the next review step; these bytes are not guaranteed final savings. No runtime/FPS claims. |
| `vpx_audit_assets` | `path` | Schema-v3 audit: group exact stored image/sound payload duplicates; report potentially unreferenced assets and sound-call candidates; summarize image/sound metadata, finite material parameter ranges and up to 200 direct observations. Known PNG/JPEG payloads are validated under bounded decode policies; sound payloads/metadata are checked against the bounded plain-PCM policy. Unvalidated payloads and stored-versus-decoded image dimension mismatches are structural evidence, not quality verdicts. Unknown image formats are counted but not validated, and non-PCM-policy findings may represent another format or unsupported parameters. Dynamic/helper/external use may be missed and no deletion is implied. At most 64 sound profiles are returned. |
| `vpx_analyze_lighting` | `path` | Schema-v4 inventory of stored VPX 10.8 desktop light/flasher/reflection metadata, shared light state-source links, primitive/flasher rendering configuration counts (visibility, static/3D mesh, image/material/map settings), and unresolved stored image/material link counts grouped by source type and relation. Proposes median intensity/falloff values for visible role groups with at least three peers; values are unvalidated heuristic review candidates. Dynamic/script references are outside the missing-link counts. Inventoried settings do not establish renderer output, GI behavior or visual quality. Read-only. |
| `vpx_analyze_physics` | `path` | Summarize stored table physics settings, finite physics-material ranges, and per-object physics/override/material-reference coverage. Return literal candidate framework-name matches with line numbers, not proof of integration. Does not recommend physics targets or simulate gameplay. Read-only. |
| `vpx_audit_timers` | `path, query?` | Inventory stored timer enabled state, interval and backglass flag, plus lexical Timer event-handler candidates. Candidates do not prove execution or runtime scheduling. |
| `vpx_compare_screenshots` | `original_path, modified_path, original_metadata, modified_metadata` | Compare rooted PNG/JPEG screenshots only when caller-supplied capture metadata and dimensions match; report exact pixel metrics, not perceptual equivalence. |
| `vpx_audit_cabinet_dependencies` | `path, effective_profile?` | Correlate lexical integration hints with known component paths under optional `VPX_CABINET_INSTALL_A_ROOT` and `VPX_CABINET_INSTALL_B_ROOT` configuration. An explicit profile analyzes the resolved script and includes its identity. |
| `vpx_preview_mesh_optimization` | `path, query` | Source-bound, read-only exact full-vertex deduplication and unused-vertex candidate analysis; no apply. |
| `vpx_get_primitive_obj_page` | `path, query` | Return a bounded read-only OBJ text page for a static primitive base mesh. Requires exact source SHA-256 and part vertices or triangles; concatenate all vertex pages then triangle pages. No filesystem output, material library, animation or runtime execution. |
| `vpx_list_game_items` | `path` | List table elements and their references. |

## Assets, materials, collections and settings

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_collection_catalog` | `path, start_index?, limit?` | List collections with member counts and event/group flags; follow next_index for more rows. |
| `vpx_get_collection_members` | `path, collection_index, start_index?, limit?` | Read ordered collection members by collection index, with pagination. Member names are stored references, not validated objects. |
| `vpx_image_catalog` | `path, query?` | Structured embedded image metadata: stored dimensions, import extension, linked state and inline payload sizes. No image bytes returned. |
| `vpx_sound_catalog` | `path, query?` | Structured sound metadata: payload sizes, stored routing, offsets and WAV headers when applicable. No audio bytes returned. |
| `vpx_material_catalog` | `path, query?` | Paginated native rendering material catalog. Reports modern or legacy storage, not runtime rendering behavior. |
| `vpx_physics_material_catalog` | `path, query?` | Paginated physics material catalog: stored elasticity, falloff, friction and scatter. Reports modern or legacy storage. |
| `vpx_get_table_settings` | `path` | Structured stored playfield dimensions, physics profile and global settings. Does not resolve runtime INI overrides. |
| `vpx_inspect_replacement_asset` | `path (asset-relative)` | Inspect a replacement PNG, JPEG or canonical PCM WAV under explicitly configured VPX_ASSETS_ROOT. Returns format metadata and SHA-256, not media bytes. No table write. |
| `vpx_inspect_mesh_asset` | `path (asset-relative)` | Inspect a bounded self-contained triangulated OBJ or restricted glTF/GLB under VPX_ASSETS_ROOT. Requires indexed positions, UVs and finite unit normals. Returns native vertex/index hashes, counts and bounds; never follows material libraries or external files. Read-only. |
| `vpx_list_images` | `path` | List embedded image assets. |
| `vpx_list_sounds` | `path` | List embedded sound assets. |
| `vpx_list_materials` | `path` | List table materials. |
| `vpx_list_collections` | `path` | List object collections. |

## Script and dependency analysis

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_resolve_active_script` | `path, profile, previous?` | Inventory exact embedded and external byte identities and resolve the top-level script selected by a pinned player. Reports search order, missing roots, ambiguity, conflicts, shadowing and shared-folder scope. Supply previous evidence to compare origin and bytes. Read-only. |
| `vpx_read_script_page` | `path, start_line?, limit?, effective_profile?` | Read script text by numbered page. The default is embedded text. An explicit profile requires complete resolution. Continue with `next_line`. |
| `vpx_search_script` | `path, query (string), start_line?, limit?, effective_profile?` | Search script text using ASCII case-insensitive literal matching. May match comments and strings. The default is embedded text. |
| `vpx_get_script` | `path` | Read embedded VBScript as text. Never executes the script. |
| `vpx_list_script_functions` | `path, query?` | Inventory lexical VBScript Sub, Function and Property declarations with source lines. Not a semantic parser. |
| `vpx_analyze_event_handlers` | `path, query?` | Identify lexical VBScript event-handler candidates and correlate owner prefixes with stored table, object and collection names. No runtime binding validation. |
| `vpx_analyze_script_dependencies` | `path, query?, effective_profile?` | Find lexical dependency hints in embedded or explicitly resolved VBScript, including COM activation, sound, DOF, LoadVPM, script includes and dynamic code. Reports recognized simple literal arguments. |
| `vpx_audit_structured` | `path, query?` | Run the pinned VPin structured consistency audit, including AST-based VBScript diagnostics. Filter by scope, severity and code. Findings are not proof of runtime correctness; never executes script. |
| `vpx_get_dependency_graph` | `path, query?` | Paginated static graph of selected table, object and collection stored-name references. Not a complete script or runtime dependency graph. |
| `vpx_get_unified_dependency_graph` | `path, query?` | Combine stored table references and lexical VBScript event, explicit member receiver, literal sound, COM, music/file and DOF evidence. Filter related_name for one-hop impact review. Not a runtime resolver. |
| `vpx_find_asset_references` | `path, query?` | Reverse lookup of stored references by exact target_name in query; optionally filter target_kind. ASCII case-insensitive. |
| `vpx_find_missing_references` | `path, query?` | Find explicit stored references with no match in the selected catalog. Candidates for review, not proof of runtime failures; excludes unavailable catalogs. |
| `vpx_find_script_references` | `path, query?` | Find lexical script reference candidates for an exact target_name; includes event-owner, receiver and selected literal API evidence. Not exhaustive semantic references. |

A player `profile` contains `id`, `player_build`, `platform` (`windows`, `linux` or `macos`) and optional `application_root` and `preferences_root` aliases from `VPX_SCRIPT_ROOTS`. Build 2051 models Windows. Build 7328 models desktop lookup. A `previous` object contains `embedded_sha256`, `inventory_sha256` and the prior `selected` object from a resolution report. Optionally pass `table_sha256` from `table_fingerprint.sha256` and `search_policy_sha256`. The corresponding `table_changed` and `search_policy_changed` results are null when those inputs are omitted. The cabinet audit also accepts `effective_profile` and returns the selected identity when supplied. [Configuration and example](HOW_TO.md#check-build-and-deployment-evidence) · [Player coverage](COMPATIBILITY.md#implemented-script-resolution)

## Embedded Visual Pinball reference

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_read_vpinball_reference` | `chapter?, query?, start_line?, limit?` | Read or search vpx-mcp's own Visual Pinball 10.9 reference embedded in the binary (chapters `overview`, `physics`, `rendering`, `scripting`, `api`, `formats`, `changelog`), derived from the upstream `vpinball/vpinball` `docs/` folder at a pinned commit. `chapter` reads a chapter from `start_line` and continues with `next_line`; `query` returns lines where every whitespace-separated word appears (ASCII case-insensitive), with the nearest heading. No table path, no network, no execution. See [vpinball/README.md](vpinball/README.md). |

## Revision comparisons

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_list_compatibility_rules` | none | Combined catalog digest, all 41 IDs, versions, prerequisites, domains, severity, transition context, sources and manual actions. |
| `vpx_analyze_compatibility` | `schema_version, path, profiles, detectors?, domain?, severity?, offset?, limit?` | Version 1. Scan a relative table for 1–8 explicit script profiles. Returns full bounded snapshots, coverage, build assessments, script identities, markers and paginated local evidence with manual plans. [CLI and filtering](HOW_TO.md#scan-compatibility-offline). |
| `vpx_compare_table_compatibility` | `base_path, candidate` | Candidate is an analysis request. Scans both paths using its settings. Reports per-profile deployment digests, script selection drift and all four finding statuses. |
| `vpx_compare_player_versions` | `profiles, disabled_rule_ids?` | Compare reviewed catalog evidence for 1–8 explicit player build/platform profiles, independent of saved VPX layout. Reports the catalog SHA-256, issue-reported affected/unaffected points, source-reviewed fix/change points and unknown builds; disabled rules remain visible. Manual prompts only: no detector or player execution. |
| `vpx_compare_compatibility_findings` | `base, candidate` | Compare normalized finding snapshots under identical player profile, catalog, engine and analysis-configuration digests and stable check/version set. Returns deterministic JSON and Markdown with new, existing, resolved and unassessed findings plus per-check coverage. Resolved requires complete candidate coverage. Output uses stable IDs/reason codes, not paths or source text. Compares caller-supplied data only; no detector execution or evidence verification. Inputs are limited to 1,024 checks and 10,000 findings per snapshot. |
| `vpx_compare_native` | `original, modified, query?` | Compare two VPX files by exact non-MAC stream hashes, decoded script fingerprints/first differing line and selected stored table settings. Paginated changed stream slots, not stable object identity or a full semantic diff. Read-only. |
| `vpx_compare_objects` | `original, modified, query?` | Compare game items by unique ASCII-case-insensitive stored name and exact stream fingerprints. Reports added, removed, modified, moved-only, ambiguous and optionally unchanged groups; duplicate names are never paired. Not a runtime or field-level semantic diff. |
| `vpx_compare_assets` | `original, modified, query?` | Compare named images and sounds in two tables, using unique case-insensitive names within each kind and exact stored stream fingerprints. Duplicate names remain ambiguous. No payloads returned. |
| `vpx_compare_object_fields` | `original, modified, name, query?` | Compare selected decoded geometry, physics, rendering, flags, mesh metadata and references for one uniquely named object in two VPX tables. Returns paginated changed fields, per-domain change summaries and raw stream fingerprints. Duplicate names refused; unsupported, truncated or null fields limit coverage. Read-only. |
| `vpx_compare_coverage` | `original, modified, name?, query?` | Aggregate exact stream, named-object, named-asset and optional selected-field comparisons with explicit coverage gaps, pagination and ambiguity. Selected object fields include per-domain change summaries. Incomplete coverage is never presented as semantic equality. |
| `vpx_compare_tables` | `original, modified` | Compare two VPX tables semantically. A nonzero exit may indicate differences; review the report. |

## Property, script and reference planning

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_plan_script_edit` | `path, edit` | Preview one exact unique VBScript fragment replacement, bound to an expected source SHA-256. Returns a stateless manifest; no files modified, no apply authorization or runtime validation. |
| `vpx_plan_full_script` | `path, edit` | Preview initialization of an empty script or exact whole-script replacement. Requires current source SHA-256 and decoded script SHA-256. Old and new scripts limited to 8192 UTF-8 bytes each, bounded manifest. Never executes script; use vpx_validate_change_plan and reviewed apply workflow. |
| `vpx_validate_change_plan` | `path, plan` | Recompute a read-only script change manifest against the current source; reject stale or modified previews. Does not apply changes or approve execution. |
| `vpx_plan_property_edit` | `path, edit` | Preview one of 131 allowlisted numeric fields across supported object types. Requires exact source SHA-256, object index/name and expected stored value. Read-only preview; apply separately through reviewed copy or opt-in source publication. |
| `vpx_validate_property_plan` | `path, plan` | Recompute a property preview against its source, detecting stale or modified manifests. No property writes or apply authorization. |
| `vpx_plan_typed_property_edit` | `path, edit` | Preview changing an explicit stored boolean, RGB or timer integer object field. Values must be JSON booleans or arrays of three bytes. Exact source hash, old value and unique unlocked object required; noncanonical or absent records refused. Read-only. |
| `vpx_validate_typed_property_plan` | `path, plan` | Recompute a reviewed typed boolean or RGB object property plan against the current source. Read-only. |
| `vpx_plan_table_property_edit` | `path, edit` | Preview a single global stored physics property change: gravity_internal, friction, elasticity, elastic_falloff, slope_min_deg, slope_max_deg or global_difficulty. Requires exact source SHA-256 and expected f32 value. Read-only. |
| `vpx_validate_table_property_plan` | `path, plan` | Recompute a global table property preview against the current source. Reject stale or changed manifests. No write or approval authorization. |
| `vpx_plan_assign_reference` | `path, edit` | Preview assigning an existing uniquely named embedded image, rendering/physics material or named unlocked wall surface to a supported explicit object field (empty surface clears assignment). Requires exact current value and source hash; absent BIFF tags are refused. Read-only. |
| `vpx_validate_reference_plan` | `path, plan` | Recompute a reviewed image/material reference assignment against current source and catalog. Read-only. |
| `vpx_plan_table_reference_edit` | `path, edit` | Preview assigning an existing embedded image or rendering material to an explicit table-level reference. Requires exact old reference and source hash, unique exact catalog name, and canonical stored record. Read-only. |
| `vpx_validate_table_reference_plan` | `path, plan` | Recompute a reviewed table reference assignment against current source and catalog. Read-only. |

## Object and geometry planning

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_plan_create_game_item` | `path, edit` | Preview appending a new default flipper, bumper, kicker, light, plunger, spinner, gate, primitive, hit target, timer, decal or text box at a finite position. Text boxes use 1000x750 backdrop coordinates, x/y as the first corner and a canonical 100x50-unit rectangle. Requires a unique script-friendly stored name and matching source fingerprint; supported format version and canonical item slots only. No automatic script wiring, materials, collection membership or gameplay certification. Read-only source preview. |
| `vpx_plan_create_geometry` | `path, edit` | Preview creating a wall polygon, flat ramp path, rubber loop, ordinary flasher polygon, shaped playfield light or invisible trigger polygon from bounded XY control points. Checks dimensions, playfield bounds and control segment intersections; no runtime mesh or gameplay certification. Validate with vpx_validate_game_item_plan. Read-only. |
| `vpx_plan_duplicate_game_item` | `path, edit` | Preview duplicating a configured flipper, bumper, kicker, plunger, spinner, gate, playfield light (including supported shaped lights), primitive, hit target, playfield timer, playfield decal, text box, wall, ramp, rubber, ordinary playfield flasher or invisible polygon trigger in an empty-script table. Changes only clone name and XY center, translates both text-box corners from the first-corner anchor, or translates every geometry point from the first-point anchor (or stored trigger/light center); original stream and other bytes preserved. Grouped or collected originals refused. Use existing item-plan validation and reviewed apply workflow. |
| `vpx_validate_game_item_plan` | `path, plan` | Recompute a reviewed append-only object creation manifest. Checks exact source, generated stream fingerprint, count and name uniqueness. Read-only. |
| `vpx_plan_remove_game_item` | `path, edit` | Preview removing only the last canonical game-item slot. Requires an empty script, unique unlocked supported object, and no detected collection, group or named surface dependency; walls and flashers have additional name scans. No reindexing. Read-only. |
| `vpx_validate_remove_game_item_plan` | `path, plan` | Recompute a conservative tail-item removal manifest against the current source. Read-only. |
| `vpx_plan_control_point_edit` | `path, edit` | Preview selective XY and smoothing changes to existing wall/ramp/rubber/invisible polygon trigger/shaped playfield light/ordinary playfield flasher points, plus ramp Z. Requires canonical nested point records, exact source and point values, unlocked points and valid proposed control geometry. Read-only. |
| `vpx_plan_control_point_topology` | `path, edit` | Preview inserting or deleting one point, or a batch of 2–16 insert/delete actions with original-list indices, on a supported control polygon/path. Validate the final polygon atomically. Requires unlocked auto-textured non-slingshot points and canonical deleted records. Use existing point-plan validation and reviewed apply. Read-only. |
| `vpx_validate_control_point_plan` | `path, plan` | Recompute a reviewed control point edit against current source. Read-only. |
| `vpx_plan_primitive_mesh` | `path, edit` | Preview installation or replacement of a static primitive mesh using a reviewed OBJ or static glTF/GLB under VPX_ASSETS_ROOT. Requires exact source and mesh hashes, target name/index and expected use-mesh flag. Preserves nonmesh records. Animated/playfield/bounded primitives refused. Read-only. |
| `vpx_validate_primitive_mesh_plan` | `path, plan` | Recompute a reviewed primitive mesh plan against exact source and mesh input. Read-only. |

## Media, materials and collection planning

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_plan_image_replacement` | `path, edit` | Preview replacement of an existing uniquely named inline PNG/JPEG image by catalog index, with exact source and replacement SHA-256, matching format/dimensions/color/transparency. Read-only MCP preview; a separate reviewed local transaction can apply supported assets. |
| `vpx_plan_sound_replacement` | `path, edit` | Preview replacement of an existing uniquely named PCM WAV sound by catalog index and source/replacement hashes. Requires matching audio format parameters, records routing; duration may differ. Read-only MCP preview; a separate reviewed local transaction can apply supported assets. |
| `vpx_validate_asset_plan` | `path, plan` | Recompute a read-only image/sound replacement preview against both current inputs. Rejects stale or modified manifests; no apply authorization. |
| `vpx_plan_insert_asset` | `path, edit` | Preview inserting a unique named PNG/JPEG image or canonical PCM WAV sound from the configured asset root. Binds exact source and media fingerprints and generated stream. Format 1072 only; no automatic assignment. Read-only. |
| `vpx_validate_insert_asset_plan` | `path, plan` | Recompute a source-bound image or PCM sound insertion manifest, including input and generated stream hashes. Read-only. |
| `vpx_plan_remove_asset` | `path, edit` | Preview removing only the last embedded image or sound. Requires empty script, unique exact name, no linked images or unknown items, and no detected stored reference or name occurrence in other streams. Conservative refusal, not proof of runtime dependency absence. Read-only. |
| `vpx_validate_remove_asset_plan` | `path, plan` | Recompute a reviewed tail asset removal against current source and dependency policy. Read-only. |
| `vpx_plan_create_material` | `path, edit` | Preview creating a new legacy rendering/physics material in a version-1072 table with canonical legacy material arrays. Binds source and exact GameData changes. Modern/mixed material catalogs refused. Read-only. |
| `vpx_validate_material_plan` | `path, plan` | Validate a reviewed legacy material append plan by recomputing exact GameData changes. Read-only. |
| `vpx_plan_modern_material_edit` | `path, edit` | Preview appending or replacing a modern material in a format-1080 table with complete parallel compatibility rows. Omit expected_material to append; supply the complete expected original material to replace without renaming. Noncanonical target records refused. Read-only. |
| `vpx_validate_modern_material_plan` | `path, plan` | Recompute a reviewed modern material append or replacement against exact source bytes. Read-only. |
| `vpx_plan_collection_edit` | `path, edit` | Preview appending a collection or replacing its exact ordered membership and event/group flags without renaming. Requires empty script, exact source and canonical target, unique unlocked member objects. Read-only. |
| `vpx_validate_collection_plan` | `path, plan` | Recompute a reviewed collection edit against the exact current source. Read-only. |
| `vpx_plan_remove_catalog_entry` | `path, edit` | Preview canonical tail material or collection removal, with empty script and no retained name dependency. |
| `vpx_validate_remove_catalog_entry_plan` | `path, plan` | Recompute catalog tail-removal preview. |
| `vpx_plan_rename_game_item` | `path, edit` | Preview canonical unreferenced item rename; all detected dependencies block. |
| `vpx_validate_rename_game_item_plan` | `path, plan` | Recompute reviewed item rename. |

## Transactions, publication and recovery

| Tool | Arguments | Purpose |
| --- | --- | --- |
| `vpx_plan_batch` | `path, operations` | Compose 2–8 validated same-source previews into an ordered batch, including typed, reference, point, multiple item/media appends, one tail item removal, or an exclusive GameData-bound collection/material/table-reference/asset-removal operation. Reject duplicate/exclusive stream conflicts and structural plus script combinations. Each operation has kind and plan. Read-only. |
| `vpx_validate_batch_plan` | `path, plan` | Recompute an ordered batch preview against its current source and replacement assets. No writes or approval authorization. |
| `vpx_plan_group_transform` | `path, edit` | Plan a 2D translation, rotation, scaling or alignment for 2–8 explicitly selected wall/ramp/rubber, invisible polygon-trigger, shaped playfield-light or supported flasher shapes; negative scale factors reflect them around the pivot axis. Typed center edits cover translation, rotation, scaling and alignment of anchor coordinates for flippers, bumpers, kickers, gates, plungers, spinners, timers, decals, point lights/triggers, positioned flashers, primitives and hit targets. Center transforms leave object orientation and dimensions unchanged. Polygon trigger centers remain coupled to the control-point mean. Alignment uses a separately identified unchanged reference item, axis and min/center/max anchor. Returns a validated sequence of up to 16 steps; grouped, ambiguous, locked and unsupported items are refused. Reflections preserve point order and reverse contour winding; collision/runtime behavior is unverified. |
| `vpx_changeset_create` | `path, description, plan` | Package a validated same-source batch preview as a portable schema-v1 change set with a deterministic content ID. No approval or writes. |
| `vpx_changeset_inspect` | `changeset` | Verify the envelope ID and summarize its source fingerprint and typed operations without opening a table. |
| `vpx_changeset_validate` | `path, changeset` | Recompute the embedded batch preview against current source and assets; reject tampering, unsupported schemas and stale bases. Preview-only. |
| `vpx_changeset_reverse` | `path, changeset` | Build a new preview-only inverse only when the current script and supported scalar properties match the exact proposed result. Structural, asset and ambiguous reversals are refused. |
| `vpx_changeset_apply` | `path, output_name, changeset, expected_changeset_id, confirm_apply, ttl_seconds` | Revalidate and publish to a new file under `VPX_OUTPUT_ROOT` through a single-use transaction. Requires `VPX_ENABLE_WRITES=1`, exact content ID, explicit confirmation and a 1–3600 second TTL; never overwrites the source or destination. |
| `vpx_merge_analyze` | `path, left_changeset, right_changeset` | Revalidate two portable change sets against one exact base; report duplicate edits, overlapping scripts, same-target conflicts and combined-plan validation. Read-only; unsupported operations require manual review. |
| `vpx_merge_plan` | `path, description, left_changeset, right_changeset` | Build a provenance-bound, preview-only merge after conflict analysis; deduplicate identical edits, merge disjoint supported script fragments and rerun combined batch validation. |
| `vpx_merge_validate` | `path, merge_plan` | Revalidate merge ID, parent provenance, merged envelope and exact common base. Preview-only. |
| `vpx_merge_apply` | `path, output_name, merge_plan, expected_merge_id, confirm_apply, ttl_seconds` | Apply an exact reviewed merge through a single-use no-clobber transaction to `VPX_OUTPUT_ROOT`. Requires `VPX_ENABLE_WRITES=1` and explicit confirmation. |
| `vpx_merge_validate_candidate` | `path, candidate_path, merge_plan` | Rebuild privately from the common base, verify candidate MAC and compare exact fingerprints. Reports differences without mutation. |
| `vpx_plan_authoring_sequence` | `path, edit` | Simulate 2–8 ordered typed authoring steps on private temporary VPX copies. Later steps can refer to objects or assets created earlier. Every step binds the original source SHA-256, exact expected values and complete intermediate stream-state evidence. No source or public output writes. Use reviewed apply only after approval. |
| `vpx_validate_authoring_sequence` | `path, plan` | Repeat the private authoring simulation and verify all ordered reviewed evidence against the exact current source and media inputs. No public writes. |
| `vpx_get_write_capabilities` | `{}` | Report whether opt-in MCP source writes are enabled and the required confirmation/backup policy. Does not modify files. |
| `vpx_apply_source_edit` | `path, request` | DESTRUCTIVE: replace the existing source VPX at its current path with a verified reviewed single-operation, independent batch or dependent sequence manifest. Requires explicit host enablement, matching reviewed_plan_id, confirm_source_write=true, current source fingerprint and mandatory retained backup. Close Visual Pinball/editor first. Never executes scripts. An interrupted call may have changed the file; inspect before retrying. |
| `vpx_create_table` | `path, request` | Create a new empty native VPX in the table root, using the pinned VPin default template. Requires both write flags, valid backup root and confirm_create=true. Single safe filename only, never overwrites any file; no existing source to back up. No runtime execution. |
| `vpx_list_backups` | `path, query?` | List source-write backup records for an exact relative VPX path in the configured backup root. Paginated metadata only; does not verify bytes or infer publication history. Read-only, available with writes disabled. |
| `vpx_inspect_backup` | `path, backup_directory` | Inspect one source-write backup: verify original and candidate hashes/MAC, compare current source fingerprint and report restore eligibility. Read-only; not authenticated provenance. |
| `vpx_restore_backup` | `path, request` | DESTRUCTIVE: restore verified original bytes from a root-bound backup only if the current source still matches that backup's candidate. Both write flags, expected current and backup SHA-256, confirm_restore=true, and mandatory new recovery backup required. Close external editors; inspect before retrying interrupted calls. |

## Planner / validator pairing

Shared validators: both script planners use `vpx_validate_change_plan`; image/sound replacement use `vpx_validate_asset_plan`; default item/geometry creation and duplication use `vpx_validate_game_item_plan`; point value/topology edits use `vpx_validate_control_point_plan`. All other plan families have their corresponding named validator above. Save the full manifest, not a summary or reconstructed JSON.

Apply through [reviewed writes and recovery](WRITES_AND_RECOVERY.md). Do not interpret a plan ID as an approval credential.

[Documentation index](README.md)
