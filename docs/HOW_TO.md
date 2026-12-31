# Practical how-to guide

This is the task-oriented guide for VPX MCP. It assumes you have a working local connection ([Getting started](GETTING_STARTED.md)), a trusted development copy named `Development.vpx`, and no write flags enabled unless explicitly needed. If this is your first session, the [tutorial](TUTORIAL.md) is a gentler start; [What can I do with VPX MCP?](WHAT_CAN_I_DO.md) maps tasks to sample prompts.

The JSON blocks are **tool arguments**, not terminal commands or complete JSON-RPC messages. In an AI client, ask the assistant to call the named tool with those arguments. For every example, replace paths, indices, names, values and SHA-256 placeholders with actual inspection results. Illustrative numeric values are not gameplay recommendations.

For any edit: **inspect → fingerprint → plan → review → validate → choose publication mode → verify**. A plan is not permission to write. See [Reviewed writes and recovery](WRITES_AND_RECOVERY.md) for the publication steps used throughout this guide.

## 1. Inspect and diagnose a table

### Discover the table and its objects

Start with `vpx_list_tables` (`{"limit":20}`), then use `vpx_table_summary`, `vpx_get_table_settings` and `vpx_get_table_fingerprint` with `{"path":"Development.vpx"}`. The summary reports stored catalog counts, not independently verified counts.

Search for all flippers with `vpx_find_game_items`:

```json
{
  "path": "Development.vpx",
  "query": {"item_type": "Flipper", "limit": 10}
}
```

Filters can include `name_contains`, `item_type` and `reference`; filters are combined with AND. Continue with the returned `next_index` as `query.start_index`, keeping the same filters. Use the zero-based index returned by the tool in `vpx_get_game_item`, `vpx_get_object_properties` and `vpx_get_editable_properties`:

```json
{"path":"Development.vpx","index":12}
```

Do not treat an index as a permanent identity: it belongs to the inspected table revision. Optional or unsupported properties may be absent, null or marked ineligible. Stored values may differ from engine runtime overrides.

### Inspect assets and collections

Use `vpx_image_catalog`, `vpx_sound_catalog`, `vpx_material_catalog` and `vpx_physics_material_catalog` with an optional name filter:

```json
{"path":"Development.vpx","query":{"name_contains":"playfield","limit":25}}
```

Use `vpx_collection_catalog` with `{"path":"Development.vpx","limit":25}`, then `vpx_get_collection_members` with `{"path":"Development.vpx","collection_index":0,"limit":25}`. Collection members preserve stored order.

### Audit references and script

1. Call `vpx_verify_table` for integrity evidence and `vpx_audit_structured` for structured upstream consistency/AST findings.
2. Call `vpx_find_missing_references` to locate unmatched stored references. Use the unified dependency graph to add lexical script evidence.
3. Search the script using `vpx_search_script`; inspect exact lines using `vpx_read_script_page`. Use `vpx_list_script_functions`, `vpx_analyze_event_handlers` and `vpx_analyze_script_dependencies` to investigate candidate handlers and external API use.
4. Cross-check findings against the actual table and script before proposing a fix.

For example, investigate references to a specific embedded image using `vpx_find_asset_references`:

```json
{"path":"Development.vpx","query":{"target_kind":"image","target_name":"PlayfieldTexture","limit":25}}
```

Inspect sound calls using `vpx_search_script`:

```json
{"path":"Development.vpx","query":"PlaySound","start_line":1,"limit":50}
```

Script line numbers start at 1. Lexical analysis pages use both `next_line` and `next_offset` as the next query's `start_line` and `start_offset` when present. A literal search can match comments and strings. The AST audit is static and does not compile or execute the script. A missing stored reference, unmatched handler or unused-asset suggestion is evidence to investigate, not permission to delete or rename anything.

Example prompt:

> Audit Development.vpx without editing it. Identify the five highest-confidence issues, include item names/indices or script lines, distinguish stored reference evidence from lexical candidates, and suggest a reviewed remediation plan. Do not run Visual Pinball.

## 2. Tune physics, appearance and global settings

### Adjust an object property

Call `vpx_get_editable_properties` for the target item. The numeric `fields` array provides the exact enum, stored value, policy bounds and preview eligibility. Use an eligible field only.

Example for `vpx_plan_property_edit`:

```json
{
  "path": "Development.vpx",
  "edit": {
    "expected_source_sha256": "<current table SHA-256>",
    "index": 12,
    "expected_name": "LeftFlipper",
    "property": "flipper_strength",
    "expected_value": 2200,
    "new_value": 2400
  }
}
```

Review the source fingerprint, target identity, old/new values and plan ID. Pass the entire returned plan to `vpx_validate_property_plan` as `{path, plan}`. Then follow the chosen [publication workflow](WRITES_AND_RECOVERY.md). Reinspect the property afterward and compare against the original copy.

### Edit a Boolean or color

Use the `typed_fields` array from editable-property discovery. The `vpx_plan_typed_property_edit` tool uses `field`, not `property`, and JSON booleans or three-byte RGB arrays:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "index":3,
    "expected_name":"InsertLight",
    "field":"light_color",
    "expected_value":[255,169,87],
    "new_value":[0,128,255]
  }
}
```

Validate with `vpx_validate_typed_property_plan`. Boolean edits follow the same shape with `true` or `false` rather than quoted strings. Do not assume that optional fields are stored on every table.

### Configure a timer

Use the same typed planner with `field: timer_interval`, integer `expected_value` (e.g. 100) and integer `new_value` (e.g. 250). The proposed interval must be 1–600000 ms. Use `timer_enabled` with Boolean values to enable or disable a timer in a separate plan or ordered sequence. No event code is created or executed.

### Audit timers

Call `vpx_audit_timers` with `{"path":"Development.vpx","query":{"start_index":0,"limit":50}}`. It reports each timer's stored enabled state, interval and backglass flag, plus lexical `Timer` event-handler candidates. Continue from `next_index` on the same unchanged source; row `index` is the timer's source game-item index. Event candidates do not prove execution, scheduling, reachability or gameplay behavior.

### Adjust a global property

Inspect `vpx_get_table_settings` first. Call `vpx_plan_table_property_edit`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","property":"friction","expected_value":0.3,"new_value":0.5}}
```

Validate with `vpx_validate_table_property_plan`. Supported global fields are listed in [Capabilities](CAPABILITIES.md). Slope limits must remain ordered. Values are stored f32 values, not recommended gameplay settings; external physics overrides may alter effective behavior.

## 3. Review and edit VBScript

### Check build and deployment evidence

Set an existing `VPX_PROJECTS_ROOT` disjoint from the table, output and asset roots. Enable `VPX_ENABLE_PROJECT_WRITES=1` for initialization, extraction and assembly. Use a generated or authorized table under `VPX_TABLES_ROOT`.

1. Call `vpx_project_init` with `{"path":"Demo","name":"Demo","version":"1.0.0","confirm":true}`. The default source path is `src/table`, and the build is `build/Demo.vpx`.
2. Call `vpx_project_extract` with `{"project":"Demo","table":"Original.vpx"}`, then review the extracted files.
3. Call `vpx_project_assemble` with `{"project":"Demo"}`. Call `vpx_project_check` with `{"path":"Demo"}` and require `status=passed` for the static build check. Keep the candidate and receipt together when archiving a build.

To resolve an effective script, configure only the roots the operator authorizes. In the MCP server environment section of a TOML client configuration:

```toml
VPX_SCRIPT_ROOTS = '{"app":"C:/VPX-Development/Player","prefs":"C:/VPX-Development/Prefs/10.9"}'
```

Send the player build explicitly. `vpx_resolve_active_script` accepts this request:

```json
{
  "path": "Demo/Variant.vpx",
  "profile": {
    "id": "desktop",
    "player_build": 7328,
    "platform": "windows",
    "application_root": "app",
    "preferences_root": "prefs"
  }
}
```

Use the same profile for `vpx_project_deployment_status` with project `path` and optional `deployed_table` relative to the table root. The deployed copy must have the same bytes as the verified candidate. Omit that field to inspect the build's own directory. Save the returned `deployment_sha256` and supply it as `expected_deployment_sha256` to recheck the deployment. A changed sidecar can make deployment stale while the build check still passes. Resolve coverage gaps before using `effective_profile` in the page, search, dependency or cabinet diagnostic tools. Existing script edits always target the embedded script. [Search order and limitations](COMPATIBILITY.md#implemented-script-resolution)

Read the relevant source lines, search for the exact fragment and inspect the surrounding event handlers. Never execute script obtained from an untrusted table.

For a uniquely occurring fragment, call `vpx_plan_script_edit`:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "old_text":"Const Value = 1",
    "new_text":"Const Value = 2"
  }
}
```

The fragment planner requires a nonempty unique old fragment, exact text including line endings, and a distinct proposed fragment. Each fragment is capped at 4096 UTF-8 bytes.

For a short full-script initialization or replacement, call `vpx_plan_full_script` with the SHA-256 of the **decoded script**, not the full VPX hash. For an empty script:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "expected_script_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "new_text":"Option Explicit\r\nConst NewValue = 7\r\n"
  }
}
```

For a nonempty script obtain the exact decoded text/hash; do not hash a truncated display or normalize line endings. Full old and new scripts are each capped at 8192 UTF-8 bytes. Both script planners use `vpx_validate_change_plan`.

Review the complete manifest, then publish. The application path rejects upstream AST parser errors and verifies decoded script readback. It does not prove that COM dependencies, event bindings or gameplay work. Avoid clearing a real table's script merely to circumvent a structural safety check.

Before replacing or releasing a script, lint it for traps that fail on the Windows VBScript host while passing on Wine, and for shapes that fail silently: `vpx_audit_script_dialect { "path": "Development.vpx" }` or `vpx-mcp --script-lint Development.vpx --json lint.json` (exit `3` on findings). Each finding names its line, fix and source; the rule catalogue is [Script lint](SCRIPT_LINT.md). For the table side, `vpx_audit_table_conventions { "path": "Development.vpx" }` or `vpx-mcp --table-conventions Development.vpx` checks timer intervals, the timers' layer and flasher names against the script ([Table conventions](TABLE_CONVENTIONS.md)).

## 4. Create, duplicate and remove table objects

### Start a new table (optional)

With the explicit MCP write flags and disjoint output root enabled, call `vpx_create_table` using a new filename at the root:

```json
{"path":"NewTable.vpx","request":{"confirm_create":true}}
```

This creates a minimal version-1072 VPX without overwriting another file. There is no original file to back up; the generated template is not a complete playable game. Inspect it and obtain its SHA-256 before planning edits. If working read-only, begin with an existing disposable table instead.

### Append a standard object

Call `vpx_plan_create_game_item` with a unique name, supported kind and XY position in stored playfield units:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","kind":"flipper","name":"NewFlipper","x":100.0,"y":200.0}}
```

The eleven standard kinds are flipper, bumper, kicker, light, plunger, spinner, gate, primitive, hit_target, timer and decal. Timers start disabled with a 100 ms interval. Decals start as image/manual-size playfield decals. The remaining properties are pinned VPin defaults. Validate with `vpx_validate_game_item_plan`. For custom polygons/paths use the geometry planner below.

### Create a custom wall or ramp

Call `vpx_plan_create_geometry`:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "name":"UpperDeck",
    "geometry":{
      "kind":"wall",
      "points":[{"x":100,"y":100},{"x":300,"y":100},{"x":300,"y":300},{"x":100,"y":300}],
      "height_bottom":0,
      "height_top":50,
      "collidable":true
    }
  }
}
```

Or create a ramp with the following geometry object inside the same request:

```json
{
  "kind":"ramp",
  "points":[{"x":400,"y":800},{"x":450,"y":600},{"x":500,"y":400}],
  "height_bottom":0,
  "height_top":60,
  "width_bottom":80,
  "width_top":80,
  "left_wall_height":25,
  "right_wall_height":25,
  "smooth":true,
  "collidable":true
}
```

Use 2–128 points for ramps and 3–128 for closed geometry; do not repeat the closing point. See the [geometry matrix](CAPABILITIES.md#geometry-authoring) for rubber, trigger and flasher fields. Bounds, degenerate segments, duplicates and intersections are checked; actual curved-path clearance and collision behavior are not. Validate using `vpx_validate_game_item_plan`.

### Create a shaped playfield light

Use the geometry planner with `kind: shaped_light`, `points`, an independent `center: {x,y}`, `intensity`, `falloff_radius` and `smooth`. Both center and points must lie within the stored playfield bounds. Other light settings use pinned defaults; inspect them before tuning. The independent center is preserved in point edits and translated with the polygon during duplication.

### Duplicate a configured item

Use `vpx_plan_duplicate_game_item`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","index":0,"expected_name":"OriginalFlipper","name":"ClonedFlipper","x":400.0,"y":350.0}}
```

The source must meet the empty-script, unlocked, unique-name and collection/group restrictions. Simple objects use center/position anchors; walls, ramps, rubbers and ordinary flashers use first-point anchors; shaped lights and supported polygon triggers use their stored centers. Primitive Z and other non-position data are retained. Script handlers and collection membership are not duplicated. Validate using the same game-item plan validator.

### Remove an eligible last object

Use `vpx_plan_remove_game_item` with `expected_source_sha256`, `index` and `expected_name`. Only a supported final canonical slot is eligible; scripts must be empty/whitespace and detected collection, group or named surface references must not block removal. Wall/flasher removal has additional conservative name scans. Validate using `vpx_validate_remove_game_item_plan`.

Do not infer that an arbitrary object is unused from an empty graph. Non-tail removal and cascade deletion are not implemented.

### Rename an eligible unreferenced object

Use `vpx_plan_rename_game_item` with `{path, edit: {expected_source_sha256, index, expected_name, new_name}}`, then `vpx_validate_rename_game_item_plan`. Only an unlocked, canonical, uniquely named item with no detected group, collection, surface or other old/new name dependency is supported, and the script must be empty. The planner modifies only the wide NAME record and checks reverse-byte equality. It refuses referenced objects instead of rewriting dependencies. No automatic script or event-handler rename.

## 5. Edit existing control-point geometry

Use `vpx_get_control_points` with `{"path":"Development.vpx","index":18,"start":0,"limit":64}`. Inspect stored XYZ, smooth flags, auto-texture, slingshot and lock state. Use the returned source fingerprint and current point values.

### Move points or change smoothing

Call `vpx_plan_control_point_edit`:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "index":18,
    "expected_name":"UpperDeck",
    "changes":[{
      "point_index":1,
      "expected":{"x":300,"y":100,"z":0,"smooth":false},
      "proposed":{"x":320,"y":100,"z":0,"smooth":false}
    }]
  }
}
```

Use exact old values. Ramp Z can be edited; other supported point types have stricter Z restrictions. Polygon triggers require a canonical center equal to the arithmetic point mean; edits update it. Shaped light edits preserve the independent light center.

### Insert, delete or replace points

Use `vpx_plan_control_point_topology`. A single insertion has `action: insert`, `before_index`, `expected_count` and `point`. A single deletion has `action: delete`, `point_index`, `expected_count` and `expected`.

For multiple actions, use the batch topology form:

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<current table SHA-256>",
    "index":18,
    "expected_name":"UpperDeck",
    "topology":{
      "action":"batch",
      "expected_count":4,
      "operations":[
        {"action":"delete","point_index":1,"expected":{"x":300,"y":100,"z":0,"smooth":false}},
        {"action":"insert","before_index":1,"point":{"x":320,"y":100,"z":0,"smooth":false}}
      ]
    }
  }
}
```

Batch indices refer to the **original list**, not the list after each action. Multiple insertions at one boundary retain order. The final geometry is checked atomically. Only unlocked, auto-textured, non-slingshot points and canonical deleted records qualify. Both point and topology plans use `vpx_validate_control_point_plan`. Retained point records are preserved; runtime tessellation is not tested.

## 6. Manage media, materials, references and collections

### Inspect and import media

Set `VPX_ASSETS_ROOT` in the client environment (no write flags are needed to inspect). Place a trusted PNG/JPEG or canonical PCM WAV in that directory. Call `vpx_inspect_replacement_asset` with `{"path":"textures/lane.png"}`; retain its file fingerprint.

Use `vpx_plan_insert_asset`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","asset_name":"LaneTexture","asset_path":"textures/lane.png","expected_asset_sha256":"<media SHA-256>"}}
```

Validate with `vpx_validate_insert_asset_plan`. Insertion is append-only and does not automatically assign the new asset.

### Replace an existing image or sound

Use the image or sound catalog to identify its exact slot/name, then call `vpx_plan_image_replacement` or `vpx_plan_sound_replacement`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","index":12,"expected_name":"PlayfieldTexture","replacement_path":"textures/playfield.png","expected_replacement_sha256":"<media SHA-256>"}}
```

Both use `vpx_validate_asset_plan`. Image replacements must match the supported stored/decoded format, size, color and transparency rules. PCM sound replacement must retain supported format characteristics and routing; duration can differ. See [media restrictions](CAPABILITIES.md#media-and-materials).

To remove an eligible final asset, use `vpx_plan_remove_asset` with source hash, `asset_kind` (image or sound), index and exact name; validate with `vpx_validate_remove_asset_plan`. Empty script and conservative reference/name checks are mandatory.

### Create a material

For a version-1072 table, use `vpx_plan_create_material`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","material":{"name":"LaneMaterial","base_rgb":3359829,"is_metal":false,"shininess":0.5,"friction":0.3,"elasticity":0.8}}}
```

Validate with `vpx_validate_material_plan`. For version 1080, use `vpx_plan_modern_material_edit` instead. Provide the complete material specification (all fields below); omit `expected_material` for append.

```json
{
  "name":"LaneMaterial",
  "base_rgb":3359829,
  "glossy_rgb":16777215,
  "clearcoat_rgb":16777215,
  "refraction_tint_rgb":16777215,
  "is_metal":false,
  "wrap_lighting":0,
  "shininess":0.5,
  "glossy_image_lerp":0,
  "thickness":0.5,
  "edge":1,
  "edge_alpha":1,
  "opacity":1,
  "opacity_active":false,
  "elasticity":0.8,
  "elasticity_falloff":0,
  "friction":0.3,
  "scatter_angle":0
}
```

Wrap it as `{path, edit: {expected_source_sha256, material}}`. To replace a modern material, supply the complete original `modern_edit_spec` returned by `vpx_material_catalog` as `expected_material`, retaining the exact name. Null indicates no losslessly representable edit spec. Canonical target rows and aligned compatibility catalogs are additionally required. Validate with `vpx_validate_modern_material_plan`. Colors are packed 0xRRGGBB integers; use the actual material policy, not generic PBR assumptions.

### Assign textures, materials or surfaces

Call `vpx_plan_assign_reference`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","index":18,"expected_name":"UpperDeck","field":"wall_top_image","expected_value":"","new_value":"LaneTexture"}}
```

For a flipper on a raised wall, use field `flipper_surface` and the exact existing wall name. Only surface assignments can be cleared with an empty new value. The target must be a unique unlocked wall with stored points and finite top height. This is stored-name validation, not runtime containment or collision-height verification.

Validate with `vpx_validate_reference_plan`. Table-level references use `vpx_plan_table_reference_edit` and `vpx_validate_table_reference_plan`; omit object index/name and supply a field such as `playfield_image`. Inspect current table settings before planning.

### Organize a collection

Use `vpx_plan_collection_edit`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","collection":{"name":"LaneParts","items":["UpperDeck","NewFlipper"],"fire_events":false,"stop_single_events":false,"group_elements":false}}}
```

Omit `expected_collection` for creation; supply the full old collection for same-name replacement. Members must be exact uniquely named unlocked items. Collection changes require an empty script. Validate with `vpx_validate_collection_plan`. Collection renaming is not implemented. Use the catalog removal planner below for eligible final collections.

### Remove an eligible final material or collection

Call `vpx_plan_remove_catalog_entry` with `{path, edit: {expected_source_sha256, kind: "material" or "collection", index, expected_name}}`. Validate with `vpx_validate_remove_catalog_entry_plan`. Only the last canonical row/slot is supported, and every retained narrow/wide name occurrence blocks removal. Empty script and unique unlocked members (collections) are mandatory. Never remove a material or collection merely because a lexical audit did not find usage. No reindexing or cascade.

## 7. Import, inspect and export primitive meshes

### Import a custom model

The importer accepts static, self-contained, pre-triangulated Wavefront OBJ and a restricted glTF 2.0/GLB subset. For glTF/GLB, export a single identity-node mesh with packed indexed triangles, positions, normals and UVs; embed the buffer and omit materials, transforms and animations. No external files are followed. Create a small test asset under the media root (e.g. `models/triangle.obj`):

```obj
v 0 0 1
v 1 0 1
v 0 1 1
vt 0 0
vt 1 0
vt 0 1
vn 0 0 1
f 1/1/1 2/2/1 3/3/1
```

Inspect with `vpx_inspect_mesh_asset` and `{"path":"models/triangle.obj"}`. Review native counts, hashes and bounds. Then target an existing primitive (or create one using the object planner).

Call `vpx_plan_primitive_mesh`:

```json
{"path":"Development.vpx","edit":{"expected_source_sha256":"<current table SHA-256>","index":25,"expected_name":"RampSupport","expected_use_3d_mesh":false,"mesh_path":"models/triangle.obj","expected_mesh_sha256":"<OBJ SHA-256>"}}
```

For replacement of an existing custom mesh, the expected flag is true. Verify current object state rather than guessing. Validate with `vpx_validate_primitive_mesh_plan`. Static canonical meshes only; animated, playfield, locked, explicitly bounded and incomplete/mixed primitive layouts are excluded.

### Inspect an embedded native mesh

Use `vpx_get_primitive_mesh`:

```json
{"path":"Development.vpx","query":{"index":25,"expected_name":"RampSupport","expected_source_sha256":"<current table SHA-256>","part":"vertices","start":0,"limit":128}}
```

Omit part for summary, or choose vertices/triangles. Continue with next_start, keeping the same source hash. The summary includes buffer hashes, local bounds, unused vertices, degenerate/duplicate triangles, boundary/nonmanifold index edges and nonunit normals. Index seams are not spatially welded; do not infer watertightness or collision safety. Animation frames are counted but not decoded.

### Audit mesh complexity across a table

Call `vpx_audit_meshes` with `{path, query: {expected_source_sha256, start_index: 0, limit: 8}}`. Continue at `next_index` with the same hash. Sum only disjoint `page_totals`, retain failed slot counts, and prioritize large vertex/triangle counts or explicit degeneracy and unused-vertex diagnostics. Do not equate an index boundary with a physical hole or count it as a collision failure.

### Preview mesh optimization

Call `vpx_preview_mesh_optimization` with `{path, query: {index, expected_name, expected_source_sha256}}` and no page fields. It compares original and candidate decoded buffer sizes and hashes. Exact duplicate full vertex records can be merged, unused records discarded, and triangle corner attributes are verified unchanged. Distinct UVs/normals remain distinct. No faces are removed; changed index topology is not a collision-equivalence guarantee. This tool has no apply endpoint; do not treat a candidate hash as a reviewed edit.

### Export an OBJ for external editing

Call `vpx_get_primitive_obj_page` with the same query shape and mandatory source hash. Fetch all vertex pages followed by all triangle pages. Concatenate the returned `obj_text` chunks in order and save the result yourself as a trusted OBJ file. The tool itself writes no files.

Export reflects Z, flips V and reverses winding; coordinates are local base geometry, not world transforms. Materials, textures and animation are not exported. Reinspect an edited OBJ before replacement; byte-identical reimport is not guaranteed.

## 8. Build a subsystem in one reviewed sequence

Choose the orchestration model before generating manifests:

- **Independent batch**: use `vpx_plan_batch` with 2–8 already reviewed individual plans from the same revision, supplied as `operations: [{kind, plan}, ...]`. For example, combine a global physics edit and an independent object property edit. Full manifests must be JSON objects. Conflict and GameData ownership rules apply. Eligible numeric/append-only batches use one staging copy. Validate with `vpx_validate_batch_plan`.
- **Dependent sequence**: use `vpx_plan_authoring_sequence` with 2–8 typed edit requests, supplied as `edit: {expected_source_sha256, steps: [{kind, edit}, ...]}`. Each step binds the original table hash; indices/expected values describe the preceding private state. The server simulates and verifies each step. Validate with `vpx_validate_authoring_sequence`.

### Worked sequence: create a raised deck, flipper, surface and collection

Assume a trusted empty-script table with N existing game items and no colliding names. The sample uses index 11, assuming N = 10. Replace 11 with the actual integer N+1 (the flipper's index after the wall append). Replace all SHA placeholders with the same original SHA-256.

```json
{
  "path":"Development.vpx",
  "edit":{
    "expected_source_sha256":"<original SHA-256>",
    "steps":[
      {"kind":"geometry_append","edit":{
        "expected_source_sha256":"<original SHA-256>","name":"SequenceDeck",
        "geometry":{"kind":"wall","points":[{"x":100,"y":100},{"x":300,"y":100},{"x":300,"y":300},{"x":100,"y":300}],
                    "height_bottom":0,"height_top":50,"collidable":true}}},
      {"kind":"item_append","edit":{
        "expected_source_sha256":"<original SHA-256>","kind":"flipper","name":"SequenceFlipper","x":200,"y":200}},
      {"kind":"object_reference","edit":{
        "expected_source_sha256":"<original SHA-256>","index":11,"expected_name":"SequenceFlipper",
        "field":"flipper_surface","expected_value":"","new_value":"SequenceDeck"}},
      {"kind":"collection","edit":{
        "expected_source_sha256":"<original SHA-256>",
        "collection":{"name":"SequenceParts","items":["SequenceDeck","SequenceFlipper"],
                      "fire_events":false,"stop_single_events":false,"group_elements":false}}}
    ]
  }
}
```

1. Inspect original count, names, format and bounds, then submit the sequence.
2. Review every `evidence` entry (resolved intent and before/after state SHA-256), final state and plan ID. The chain must be contiguous.
3. Validate the unchanged plan. A failed step means no usable sequence plan; resolve the underlying issue rather than bypassing it.
4. Explicitly approve one copy or source publication. Inspect final objects, reference graph and collection members. For a source edit retain the returned backup directory.

Sequences also support earlier media/material insertion, mesh installation, exact subsequent property edits, repeated GameData changes, descending tail removals and a final full/fragment script edit. Script edits must be last. Each step retains its original single-operation restrictions. For the complete allowed kinds see [Capabilities](CAPABILITIES.md#transactions). Resource limits can refuse large workflows; split into fresh reviewed transactions rather than weakening checks.

## 9. Compare and verify your result

Place both trusted revisions under the read-only table root (copy the output there manually if needed). Do not configure overlapping roots for writing.

Call `vpx_compare_native`:

```json
{"original":"Before.vpx","modified":"After.vpx","query":{"limit":25}}
```

Use `vpx_compare_objects` and `vpx_compare_assets` with the same paths and `query.include_unchanged:false`. These match unique stored names, not permanent IDs. For selected field differences use:

```json
{"original":"Before.vpx","modified":"After.vpx","name":"LeftFlipper","query":{"limit":25}}
```

with `vpx_compare_object_fields`. Follow pagination cursors. Stream hash differences are byte evidence, not gameplay equivalence. Re-run relevant property/geometry/asset inspections, the structured audit and MAC verification. A clean MAC does not establish runtime correctness.

For restore and interruption handling see [Reviewed writes and recovery](WRITES_AND_RECOVERY.md). If you manually test a trusted table in Visual Pinball, do so separately using a disposable copy and your own permission to execute its script; the MCP server does not launch it.

## 10. Look up how Visual Pinball 10.9 behaves

Ask for `vpx_read_vpinball_reference` before guessing. It needs no table path.

```json
{"query": "gate height 56"}
```

Each hit reports its chapter, line, the nearest heading and the text. To read a chapter, name it and page with `next_line`:

```json
{"chapter": "physics", "start_line": 1, "limit": 80}
```

Chapters are `overview`, `physics`, `rendering`, `scripting`, `api`, `formats` and `changelog`; the response lists them with their line counts. The text is vpx-mcp's own summary of the upstream Visual Pinball docs at a pinned commit, not the upstream documents, and it is static reference only: confirm anything table-specific with the tools above and the running player. See [the reference folder](vpinball/README.md).

## 11. Convert a table to another emulated system

The full checklist for an emulator-system conversion (for example SAM/VPinMAME to VPMU/Spike 3) is [VPX MCP changes for emulator-system conversion workflows](VPMU_CONVERSION_WORKFLOW.md); its §5 is the runnable session. With `VPX_TABLES_ROOT` and `VPX_OUTPUT_ROOT` set:

Table paths in these commands follow one rule: absolute paths are used as given, and relative paths resolve against `VPX_TABLES_ROOT` when set (otherwise the current directory). Large-script replacement planning also needs `VPX_ASSETS_ROOT` set to an existing directory disjoint from `VPX_OUTPUT_ROOT`; `vpx-mcp --doctor` reports `large_script_replacement` readiness and the remedy when it is missing.

1. **Describe and back up.** `vpx-mcp --describe-controller <table> --json controller.json` reports the controller object the script creates, its `cGameName` and, when a bundled or configured controller profile matches the ROM, a `system_hint`. Configure local profiles with `VPX_CONTROLLER_PROFILES=<dir-or-file>` or pass `--profile-file`; see [`examples/controller-profiles/custom-profile.example.json`](../examples/controller-profiles/custom-profile.example.json). `vpx-mcp --backup-create <table> --label "pre-conversion" --json backup.json` keeps a labelled copy under `VPX_OUTPUT_ROOT/labelled-backups`. MCP: `vpx_describe_controller`, `vpx_create_backup`.
2. **Read both sides.** `vpx-mcp --script-symbols <table> --json before.symbols.json` lists every numbered `Controller.Switch`, `PulseSw`, `SolCallback`, `Lampz.*` site with its line and enclosing `Sub`; `vpx-mcp --object-index <table> --out objects.json` gives every game item with `(name, type, x, y, z?)` plus selected raw properties (ball Z, kicker enabled/orientation, timer interval/enabled, visibility states). MCP: `vpx_extract_script_symbols`, `vpx_export_object_index`.
3. **Join devices to objects.** Export the target system's device inventory (`schemas/device-inventory-v1.schema.json`) and run `vpx-mcp --device-map plan <table> --inventory inventory.json --sample switch.9=Sw9 --sample switch.22=Sw22 --json map.plan.json`. A plan never writes a map: review `rows`, `unresolved` and `ambiguous`, add `--hint kind.number=Object` where a human decides, and write the map you accept (`schemas/device-map-v1.schema.json`). `vpx-mcp --device-map audit <table> --map map.json` checks it against the table, the script symbols and the bundled or configured profile matching the map's ROM (or pass `--profile-file profile.json`). MCP: `vpx_plan_device_map`, `vpx_validate_device_map`.
4. **Rewrite the script outside vpx-mcp**, then replace it through the reviewed path: `vpx-mcp --script-replace plan --table <table> --vbs new.vbs --json plan.json`, then `vpx-mcp --script-replace apply --table <table> --plan plan.json --approve` with `VPX_ENABLE_MCP_WRITES=1` and `VPX_ENABLE_SOURCE_WRITES=1` (backup kept, digests re-verified). `vpx-mcp --script-structure-diff old.vbs new.vbs --json diff.json` shows per-`Sub` change classes and the symbol delta.
5. **Check statically.** `vpx-mcp --conversion-audit <table>` runs the conversion rules (`conversion-controller-mix`, `handler-target-missing`, `lamp-target-missing`, `rom-constant-unresolved`, and `device-range` when a bundled or external controller profile matches the ROM; exit `3` on findings). Add `--profile <id|profile.json>`, `--profile-file`, `--inventory` and `--device-map` to run `device-unmapped` and external profiles; `rules_not_run` names the missing input. For script lint, use `--script-lint <table> --baseline lint.json` to fail only on new findings. `vpx-mcp --device-map audit <table> --map map.json --expect-converted` re-checks the map against the converted script: the script digest difference is the conversion, so `stale-script` becomes a note and the symbol cross-check uses the current script. `vpx-mcp --verify-table <table> --json > verify.json` checks structure and MAC plus bounded `script_lint` and `geometry_preflight` summaries.
**Bulk tree authoring, validation and round-trip checks.** The embedded `vpx-mcp assemble <tree> <output.vpx>` flow works for bulk extracted-tree edits. Preview it with `vpx-mcp assemble --dry-run --json <tree> [output.vpx]` or `vpx-mcp --assemble-validate <tree> --json validation.json` (bounded schema/semantics findings without writing a table). For a reviewed MCP write, use `vpx_apply_assemble_tree` with a safe `directory` under `VPX_PROJECTS_ROOT` (or `root: "assets"` under `VPX_ASSETS_ROOT`), a fresh `output_name` under `VPX_OUTPUT_ROOT`, `confirm_apply: true` and `VPX_ENABLE_WRITES=1`; it validates, stages, verifies MAC/structured fields and publishes no-clobber. After extraction/assembly compare the original and candidate with `vpx-mcp --verify-roundtrip <original.vpx> <candidate.vpx> --json roundtrip.json` (alias `--verify-identical`), which separates the expected empty `CustomInfoTags`/MAC writer normalization from unexplained stream drift. Use `vpx-mcp --list-game-items <table> --json` with `--type`/`--name`/`--without-handlers` filters for structured object checks, and `--script-lint <table> --baseline lint.json` to gate only new script findings.

6. **Optionally observe a run** (CLI only, opt-in): with `VPX_ENABLE_PLAYER_SESSION=1`, `vpx-mcp --player-session --request session.json --json report.json --runtime-request receipt.json`, then `vpx-mcp --player-log --json log.json` and `vpx-mcp --runtime-receipt < receipt.json`. The request includes `player.build` (numeric, minimum 7328) and a `keys` map; `vpx-mcp --player-session --keymap-example` prints a copy-ready default map. Use `wait` steps for long boot/attract delays, and remember consecutive `wait_log` steps with the same pattern advance through successive matches. Relative table paths resolve by the shared rule and are validated before launch; early exits report command line, working directory, exit code and stdout/stderr tails. Captures report `basis`, `rect`, width/height/bytes/format and SHA-256, and accept `format: "jpeg"`/`max_width`; `script_file_io_failures` summarizes table-side file I/O errors. `vpx-mcp --window-capture --window scoreview --table <table> --out lcd.png` copies the ScoreView rectangle from the table's `.ini`/`.nix` sidecar. The request also supports deterministic `nvram_fixture` snapshots (restore/seed; explicit unavailable/credit/start state otherwise), `observation` stuck-ball thresholds, `background` hidden/offscreen play with isolated `-PrefPath`/ini and no foreground key injection (use a separate desktop/session if a host cannot advance hidden/offscreen physics), and declarative `ball_inject`/`switch_pulse`/`expect_switch`/`expect_coil`/`expect_ball`/`stuck_ball` steps/assertions returning a bounded timeline/findings (assertion failure exits `3`). For isolated parallel test jobs use `vpx-mcp --runtime-pool --request pool.json --jobs N` (raw worker executable jobs, not player-session JSON requests; per-job workdirs/table copies, prefs/ini, private PinMAME folder and logs; timeouts/cancellation; GPU/audio/focus remain shared). The receipt is data, not a certification.

Nothing here proves gameplay correctness: the audits are static, `verify` covers structure/MAC plus bounded static script-lint and geometry preflight (not runtime behavior), and a receipt records what a session observed. A device map records the rows a reviewer accepted; `--expect-converted` only states that the script digest difference to the map is the conversion itself.

## Scan compatibility offline

Point the scanner at an authorized table directory, a player application directory and the resolved preferences directory. The aliases identify the real search roots for that deployment. Missing roots make effective-script checks incomplete. A standalone scan needs no VPXTool. MCP uses the same request with `vpx_analyze_compatibility`.

```powershell
$env:VPX_TABLES_ROOT = 'C:\Tables'
$env:VPX_SCRIPT_ROOTS = @{app='C:\VisualPinball'; prefs='C:\PlayerProfile'} | ConvertTo-Json -Compress
$exe = '.\target\release\vpx-mcp.exe'
$profile = @{id='desktop'; player_build=7328; platform='windows'; application_root='app'; preferences_root='prefs'}
$scan = @{schema_version=1; path='New.vpx'; profiles=@($profile); limit=10}
& $exe --list-compatibility-rules
$result = $scan | ConvertTo-Json -Depth 8 | & $exe --analyze-compatibility | ConvertFrom-Json
$result.profiles[0].markdown
$result.profiles[0].evidence.playtest
@{base_path='Old.vpx'; candidate=$scan} | ConvertTo-Json -Depth 8 | & $exe --compare-table-compatibility
```

`--generate-compatibility-snapshot` returns the same envelope. Extract `profiles[i].snapshot` from each revision and pass the pair as `base` and `candidate` to `--compare-compatibility-findings`. Retain both envelopes privately for deployment evidence. The direct pair tool also flags possible simultaneous object renames. A selection change includes its location. Re-scan before using a plan and discard it if the deployment digest changes.

Version 1 accepts 1–8 distinct lowercase profile IDs using letters, digits and hyphens. Use `detectors` for a list of check IDs or `domain` for a catalog domain. Combining them requires every requested ID to belong to the domain. Unrequested checks appear in `excluded_detectors`. The execution engine may still compute shared observations. `severity` filters the evidence page only. Use zero-based `offset` and `limit` from 1 to 40 (default 20). Continue at each profile's `next_offset` until null. The snapshot is independent of pagination. At most 1,024 findings divided evenly across requested profiles are retained. Truncation marks affected checks incomplete.

New scan commands accept one JSON document on stdin (64 KiB worker envelope) and write JSON to stdout. List takes no input. Exit 0 means complete requested coverage, even with findings. Exit 3 returns partial evidence. Exit 2 indicates invalid input or an operational failure. A full scan without a configured community index usually returns 3. Check coverage for every mandatory ID. The existing supplied-snapshot command keeps its own exit codes.

For optional community matching, configure `VPX_COMMUNITY_INDEX` to an absolute regular JSON file (up to 1 MiB) and `VPX_COMMUNITY_SHA256` to its independently trusted lowercase SHA-256. Use `{"schema_version":1,"entries":[{"original":"<sha256>","replacement":"<sha256>"}]}`. Place approved replacements alongside the index as `<replacement>.vbs` (up to 8 MiB). Only a unique original and verified replacement produce a match. Missing, stale, linked or ambiguous inputs leave coverage incomplete. No replacements are installed. Keep paths, names, reports and scripts private.

## Where to go next

- [Documentation index](README.md) — every guide by task.
- [Tool reference](TOOL_REFERENCE.md) — all 164 tools and input conventions.
- [Convert a table to another emulated system](#11-convert-a-table-to-another-emulated-system) — the workflow changes and the runnable session behind it.
- [Capabilities](CAPABILITIES.md) — fields, formats and limits behind each tool.
- [Reviewed writes and recovery](WRITES_AND_RECOVERY.md) — publishing and rollback.
- [CLI and environment reference](CLI_REFERENCE.md) — command-line builders and variables.
- [Companion MCPs and tools](COMPANION_MCPS.md) — PhotoCraft, Blender, editor MCP servers.
- [Troubleshooting](TROUBLESHOOTING.md) · [FAQ](FAQ.md) · [Glossary](GLOSSARY.md)
