# What can I do with VPX MCP?

VPX MCP gives your AI assistant a structured, read-only-by-default toolkit for
Visual Pinball X tables, plus optional reviewed editing, a set of command-line
builders and three opt-in gated headless-simulation MCP runtime tools. This page
maps **what you want to do** to the prompt you can give, the tools or commands
behind it, and what the result does and does not prove.

By default the server never launches Visual Pinball, never executes VBScript and
never touches the network. The gated runtime tools (`vpx_headless_sim_run`,
`vpx_headless_sim_read`, `vpx_headless_sim_validate`) are absent unless both
`VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set; their runs
launch only `VPX_PLAYER_EXE` on a disposable copy under `VPX_OUTPUT_ROOT`. All
table paths are relative to `VPX_TABLES_ROOT`.

## Understanding and diagnosing a table

| I want to… | Ask your assistant | Tools | Limits |
| --- | --- | --- | --- |
| See what is in a table | "Summarize Development.vpx, list its game items, images, sounds and materials." | `vpx_table_summary`, `vpx_list_tables`, `vpx_find_game_items`, `vpx_image_catalog`, `vpx_sound_catalog`, `vpx_material_catalog`, `vpx_collection_catalog` | Counts are stored catalog counts, not verified renders. |
| See how a flipper, light, primitive… is configured | "Show me the stored and editable properties of item 12." | `vpx_get_game_item`, `vpx_get_object_properties`, `vpx_get_editable_properties`, `vpx_get_table_settings` | Indices belong to this revision; unsupported fields may be absent. |
| Find broken references and suspicious script | "Audit it: missing references, structured audit, event handlers, unused assets." | `vpx_verify_table`, `vpx_audit_structured`, `vpx_find_missing_references`, `vpx_find_asset_references`, `vpx_find_script_references`, `vpx_analyze_event_handlers`, `vpx_analyze_script_dependencies`, `vpx_get_unified_dependency_graph` | Static and lexical evidence only; dynamic script references may be missed. |
| Read and search the script | "Where is PlaySound used and what does the lamp routine look like?" | `vpx_get_script`, `vpx_extract_script`, `vpx_read_script_page`, `vpx_search_script`, `vpx_list_script_functions`, `vpx_resolve_active_script` | Never executes the script; a `.vbs` beside the table overrides the embedded one. Paged reads report byte/SHA-256/encoding/line-ending metadata; export writes exact stored bytes. |
| Compare two revisions | "What changed between Before.vpx and After.vpx?" | `vpx_compare_native`, `vpx_compare_objects`, `vpx_compare_assets`, `vpx_compare_object_fields`, `vpx_compare_coverage` | Byte and field evidence, not gameplay equivalence. |
| Review lighting, physics, timers, meshes and media | "Which lights exist, what does the physics configuration look like, which timers are declared?" | `vpx_analyze_lighting`, `vpx_analyze_physics`, `vpx_audit_timers`, `vpx_audit_meshes`, `vpx_audit_performance`, `vpx_audit_assets` | Metadata inventories with explicit caveats; no renderer results or runtime measures. |
| Compare screenshots | "Compare these two screenshots taken with the same camera and settings." | `vpx_compare_screenshots` | Only with matching caller-supplied camera/render/lighting metadata; pixel metrics, not perception. |
| Check compatibility with a player build | "Run the compatibility scan and tell me what is affected and what is unknown." | `vpx_analyze_compatibility` (41 static checks), `vpx_compare_table_compatibility`, `vpx_compare_player_versions`, `vpx_compare_compatibility_findings`, `vpx_list_compatibility_rules`, `vpx_resolve_active_script` | Static checks and explicit profiles (desktop 7328, Windows 2051); incomplete coverage is not a pass. |

| Run a headless simulation from MCP (gated runtime profile) | "Run a bounded headless simulation of Stub.vpx and validate its receipt." | `vpx_headless_sim_run`, `vpx_headless_sim_read`, `vpx_headless_sim_validate` | Off by default: needs both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1`, `VPX_PLAYER_EXE`, and `VPX_OUTPUT_ROOT`. Engine/script/physics evidence only; no renderer, screenshots, controller/NVRAM emulation or full player compatibility; source table is never modified. See the [Headless simulation MCP runbook](HEADLESS_SIM_RUNBOOK.md). |

## Changing a table (reviewed, opt-in)

| I want to… | Ask your assistant | Tools | Limits |
| --- | --- | --- | --- |
| Tune a number, Boolean, colour or timer | "Propose changing LeftFlipper strength from 2200 to 2400." | `vpx_plan_property_edit` / `vpx_plan_typed_property_edit` → validators → publish | Values are stored values, not gameplay recommendations. |
| Change a global table setting | "Raise the playfield friction to 0.5." | `vpx_plan_table_property_edit`, `vpx_validate_table_property_plan` | Ordered slope limits and allowlisted globals only. |
| Patch the script | "Replace this exact fragment" / "initialise this script" | `vpx_plan_script_edit`, `vpx_plan_full_script`, `vpx_validate_change_plan` | Exact text, 4096-byte fragments, 8192-byte full scripts, empty-script rules for structural edits. |
| Build or reshape geometry | "Add a wall here", "move this drag point", "insert a point" | `vpx_plan_create_game_item`, `vpx_plan_create_geometry`, `vpx_plan_duplicate_game_item`, `vpx_plan_control_point_edit`, `vpx_plan_control_point_topology`, `vpx_plan_group_transform`, `vpx_plan_rename_game_item`, `vpx_plan_remove_game_item` | Canonical records, unlocked tables, conservative dependency checks; no cascading rename or non-tail deletion. |
| Manage media, materials and collections | "Insert this PNG as a new image and assign it to the decal." | `vpx_inspect_replacement_asset`, `vpx_plan_image_replacement`, `vpx_plan_sound_replacement`, `vpx_plan_insert_asset`, `vpx_plan_create_material`, `vpx_plan_modern_material_edit`, `vpx_plan_collection_edit`, `vpx_plan_remove_catalog_entry`, `vpx_plan_remove_asset` | PNG/JPEG and canonical PCM WAV only; external inputs come from `VPX_ASSETS_ROOT`. |
| Work with 3D meshes | "Audit mesh complexity, preview deduplication, export this primitive as OBJ." | `vpx_audit_meshes`, `vpx_preview_mesh_optimization`, `vpx_inspect_mesh_asset`, `vpx_get_primitive_mesh`, `vpx_get_primitive_obj_page`, `vpx_plan_primitive_mesh` | Static OBJ and restricted glTF/GLB; size and triangle budgets. |
| Automate several changes | "Combine these three edits in one dependent sequence." | `vpx_plan_batch`, `vpx_validate_batch_plan`, `vpx_plan_authoring_sequence`, `vpx_validate_authoring_sequence` | 2–8 operations, one verified publication. |
| Publish the change | "Apply the validated plan as a new file / to the source." | copy: `--approve-reviewed-plan` + `--apply-transaction`; change sets: `vpx_changeset_create`/`vpx_changeset_apply`; merges: `vpx_merge_*`; in place: `vpx_apply_source_edit` or `vpx_restore_backup` | Read-only by default. Copy output needs `VPX_ENABLE_WRITES=1`; in-place needs both MCP write flags and keeps a backup. |
| Undo or recover | "Which backups exist? Restore the previous version." | `vpx_list_backups`, `vpx_inspect_backup`, `vpx_restore_backup` | Restore replaces the source and keeps a recovery backup. |

## Project workflows

| I want to… | Tools / commands | Notes |
| --- | --- | --- |
| Keep a table as a versioned project | `vpx_project_discover`, `vpx_project_open`, `vpx_project_init`, `vpx_project_extract`, `vpx_project_assemble`, `vpx_project_check`, `vpx_project_roundtrip`, `vpx_project_deployment_status` | Manifest-driven source/build folders under `VPX_PROJECTS_ROOT`; extraction and assembly need `VPX_ENABLE_PROJECT_WRITES=1`. |
| Review an editor save | `vpx_project_create_working_copy`, `vpx_project_plan_import`, `vpx_project_select_changes`, `vpx_project_export_changeset`, `vpx_project_apply_import`, `vpx_project_verify_import`, `vpx_project_reverse_import`, or the `--editor-import` CLI | Classifies in-scope, incidental and unresolved changes; never a gameplay test. |
| Run the static build gate in CI | `vpx_project_check` | Schema-v2 report; `status=passed` is required for the gate. |

## Building a table from scratch (command line)

These commands create new artifacts from typed JSON inputs; none of them opens
Visual Pinball. Each prints one JSON report and uses exit codes `0` success,
`2` invalid input, `3` blocked, `4` execution or output error.

| I want to… | Command | Example input |
| --- | --- | --- |
| Compile a typed machine design into a new 1072/1080 table | `--design-compile --design <machine.json> --run-root <fresh dir>` | `examples/design/machine.json` |
| Check layout clearance and the shot graph | `--layout-check --design <machine.json> [--svg <file>]` | same design |
| Repair allowlisted layout fields | `--repair-plan --design <machine.json> --out <fresh.json> [--budget 1..3]` | design with layout findings |
| Validate a hardware manifest and replay a mock trace | `--controller-adapter --request <hardware.json>` | see [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#controller-adapter-phase-08-static-slice) |
| Place parts from a pinned part catalog | `--vpw-parts --request <parts.json> [--assets-root <dir>]` | see [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#vpw-component-reuse-phase-09-non-blender-slice) |
| Inventory local VPW resources | `--vpw-resources-doctor` | `VPX_VPW_RESOURCES_ROOT` |
| Generate Blender assets (plastic, wire, neutral proxy) | `--blender-jobs --request <job.json> --out-root <fresh dir>` | `examples/blender/*.json` |
| Edit a photo master headlessly | `--photocraft-recipe --request <recipe.json> --read-root <dir> --out-root <fresh dir>` | `examples/photocraft/playfield-preview.json` |
| Generate and audit baked-light binds | `--cinemagi-plan --request <plan.json> [--host-script <table.vbs>] [--out <fresh.vbs>]` | `examples/cinemagi/strip-lighting.json` |
| Compare two VPX parsing paths field by field | `--vpin-differential <table.vpx> [--json <report>]` | any trusted table |
| Record or verify a real player session | `--runtime-control`, `--runtime-receipt`, `--evidence-check` | `examples/runtime/strip-boot-and-input/` |
| Run a display-less headless simulation (CLI only, opt-in) | `--headless-sim --request <session.json> [--json <fresh report>] [--runtime-request <fresh receipt>] [--out-root <folder>]` (needs `VPX_ENABLE_HEADLESS_SIM=1`, engine from `VPX_PLAYER_EXE`) | `docs/HEADLESS_SIM_ROADMAP.md` | Engine/script/physics/light-state evidence only; no renderer, screenshots, controller/NVRAM emulation or full player compatibility; `capture`/controller steps fail closed and actions may be spec-only on engine M1. `--runtime-receipt` validates `source: "headless_sim"` separately (`simulation_verified`/`simulation_diagnostic`/`rejected`, `runtime_tested: false`) and rejects it as a player receipt. |

See the [CLI reference](CLI_REFERENCE.md) for every argument and environment
variable, and [the from-scratch roadmap progress](https://github.com/ajbergh/vpx-mcp/blob/main/internal/VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md)
for what is implemented and what is still open.

## Learning about Visual Pinball itself

Ask `vpx_read_vpinball_reference` — for example "what changed in the 10.9
physics profile?", "what is the default gate height?" or "how do the VPM core
scripts wire up FastFlips?". It serves vpx-mcp's own summary of the upstream
Visual Pinball 10.9 documentation at a pinned commit, with search and paged
chapter reads, and needs no table. See [the reference folder](vpinball/README.md).
For a baked-light lighting method built on the same documentation, see
[CinemaGI](CINEMAGI.md).

## Workflow automation without an AI client

- `--doctor` checks the environment and prints a JSON report (no tables listed).
- `--compare-compatibility-findings` reads a snapshot-comparison request on stdin
  and writes one versioned JSON report.
- `--table-review` and `--editor-import` expose the project build and editor-save
  review flows to scripts.
- `python scripts/tool_inventory.py --server <exe>` reconciles the tool inventory
  with the published documentation.

## What VPX MCP will not do

- The default MCP server never launches Visual Pinball, PinMAME or a table script,
  and it does not certify gameplay, physics or compatibility with a real machine.
  Only the opt-in CLI runtime commands (`--player-session` with
  `VPX_ENABLE_PLAYER_SESSION=1`, and `--headless-sim` with
  `VPX_ENABLE_HEADLESS_SIM=1`) and the gated MCP runtime tools (registered only
  when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set,
  engine only from `VPX_PLAYER_EXE`) may launch a configured runtime on trusted
  copies; their reports are data, not certification.
- It does not edit arbitrary records: unsupported, ambiguous or non-canonical
  data is refused rather than guessed.
- It does not cascade renames, delete non-tail objects or rewrite script
  references when you rename or remove something.
- It does not fetch anything from the network, and it is not a sandbox for
  untrusted tables — use trusted copies.
- It does not replace your backups. Keep your own copy of anything you care
  about.

## Companion tools

PhotoCraft, Blender, the VPX Editor MCP server and optional document or video
helpers can sit beside VPX MCP or behind its command line. See
[Companion MCPs and tools](COMPANION_MCPS.md) for how they fit together, how to
install them and which ones VPX MCP drives itself.

