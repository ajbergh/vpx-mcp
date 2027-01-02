# Capabilities and compatibility

The server exposes 164 MCP tools, including 153 read-only and eleven write-capable tools. The project profile includes initialization, extraction and assembly writes plus read-only discovery, project checks, deployment, round trips and editor review. Project checks return schema-v2 JSON and Markdown with lifecycle, build state, provenance, static diagnostics and explicit runtime coverage. The inspect and cabinet profiles expose the effective script resolver. Its current scope is top-level override selection for Windows build 2051 and desktop build 7328. `vpx_compare_player_versions` reports explicit build evidence without consulting table layout; evidence gaps and disabled rules remain visible. `vpx_compare_compatibility_findings` produces a deterministic diff for caller-supplied snapshots and requires matching profile, engine, catalog, configuration and check identities; it does not execute or verify detectors. Script reads are bounded to 8 MiB and search probes to 10,000 entries per directory. `vpx_verify_table` and `vpx_get_table_info` return structured records (structured verify includes bounded `script_lint` and `geometry_preflight` summaries with compile line/column findings and truncation notes); independent MCP reads queue for bounded slots; `vpx_get_write_capabilities` reports environment roots, effective write gates and available/blocked surfaces, and the server can start without `VPX_*` roots for capability discovery. Embedded `capture` resolves player/config inputs non-interactively, embedded table commands warn about sidecar `.vbs` shadowing, and unknown expanded-JSON keys report file/key/fix/allowed-key guidance. Extracted-tree validation (`--assemble-validate`/`assemble --dry-run [--json]`), reviewed bulk assembly (`vpx_apply_assemble_tree`), structured game-item listing (`--list-game-items`), deterministic round-trip reporting (`--verify-roundtrip`) and the twenty-rule script lint round out the surface. Player-session supports bounded self-driver sidecars, optional scenario macro sugar (`scenario` or `macros` names `boot_smoke`, `press_start`, `plunge`, `flipper_test` and `drain_check` expand to ordinary declarative steps before validation; unknown names are invalid input), planned switch steps, a rolling 64-marker `VPX_MCP_STATE` observation tail with truncation reporting, runtime-error summaries, deterministic NVRAM fixtures (atomic writes/restore and observed credit/start markers or explicit unavailable), background hidden/offscreen mode with isolated preferences/ini (fails closed on non-Windows and verifies hidden windows on Windows), declarative ball-inject/switch/assertion steps, timestamped stuck-ball observation summaries and an isolated parallel worker pool (`--runtime-pool`, bounded jobs launching raw worker executables with per-job workdirs/table copies, prefs/ini, private PinMAME folder and logs; not player-session JSON requests; shared GPU/audio/focus constraints remain; real gameplay evidence still requires an external VPX host, and if hidden/offscreen play does not advance physics on a host use a separate desktop/session). Embedded capture supports validated playfield viewport/crop/timing controls, structured progress events, fail-closed `--during-play` (attract-mode capture only; use player-session for play-time captures) and table-specific output paths (plus `--out` and legacy `media/table.<ext>` compatibility) with path-safety checks and batch duplicate-output refusal. Static geometry preflight (`--assemble-validate`, `assemble --dry-run`, structured verify and `vpx_apply_assemble_tree`) reports height-aware ramp/wall collider interference and narrow gaps (comparing contact Z ranges including ball-radius clearance and naming both Z ranges in findings), spline/endpoint risks, legal two-point walls as warning/info with concrete polygon examples, two-point Rubber bands as info, duplicate/degenerate walls and trigger heights; `--geometry-kicker-aim` opts into a bounded advisory `kicker.aim-blocked` info check for a kicker aim ray entering a collidable wall at overlapping Z. It is static stored-geometry analysis, not physics simulation. Read-only spatial tools (`vpx_query_nearby_objects`, `vpx_report_collisions`) and CLI parity expose nearest colliders and gaps (CLI validation failures exit `2`, corrupt/unreadable tables and output errors exit `4`). Script lint includes bounded VBScript compile/syntax preflight (duplicate declarations, block terminators/nesting, malformed statements and detectable `Option Explicit` names, with line/character columns, a 200-finding cap and `findings_truncated`); duplicate local declarations and procedure/accessor rules, numeric literals/Long suffixes, contextual keywords and named `:=` arguments are handled statically without execution. `vpx_get_script` pages by decoded byte offset with decoded/stored byte counts, decoded/stored SHA-256, encoding and line-ending metadata; `vpx_read_script_page` accepts 1–2,000 lines; `vpx_extract_script` writes exact stored bytes to a fresh `VPX_OUTPUT_ROOT` file. `vpx_audit_script_dialect` is class-scope aware and supports exclusions, severity overrides, baselines and severity summaries. Controller profiles may be loaded locally with `VPX_CONTROLLER_PROFILE`/`VPX_CONTROLLER_PROFILES` or `profile_file`, and conversion/device-map audits name missing profile, inventory or map inputs in `rules_not_run`. `vpx_export_object_index` includes stored Z and selected raw startup/visibility properties. [Player profiles and scope](COMPATIBILITY.md#implemented-script-resolution)

The Phase 1 headless simulation runner (`--headless-sim`, opt-in `VPX_ENABLE_HEADLESS_SIM=1`, engine only from `VPX_PLAYER_EXE`) runs a disposable table copy via `-HeadlessSim`, parses the bounded `vpxsim/1` JSONL stream and reports engine/script/physics observations, script errors, assertions and receipts; `capture`/controller steps fail closed and engine M1 actions may be spec-only. Phase 2 extends `--runtime-receipt` to validate `source: "headless_sim"` receipts separately as engine/simulation evidence (`simulation_verified`/`simulation_diagnostic`/`rejected`, `runtime_tested: false`, explicit `not_applicable` capabilities); headless receipts with captures, NVRAM or player/control evidence are rejected, and headless evidence is never accepted as a player receipt. Phase 3 adds three gated MCP runtime tools (`vpx_headless_sim_run`, `vpx_headless_sim_read`, `vpx_headless_sim_validate`) that are absent from the default registry and registered only when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set; `vpx_headless_sim_run` launches only `VPX_PLAYER_EXE` on a disposable copy under `VPX_OUTPUT_ROOT`, while `vpx_headless_sim_read`/`vpx_headless_sim_validate` are read-only under `VPX_OUTPUT_ROOT` with traversal/symlink/8 MiB bounds. The opt-in player-session MCP tool (`vpx_player_session_run`) is also absent by default and is registered only when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_PLAYER_SESSION=1` are set; it accepts an inline request object or a relative request path under `VPX_OUTPUT_ROOT`, validates the table under `VPX_TABLES_ROOT`, never modifies the source table and returns the same structured session report and runtime receipt request as CLI `--player-session` (with scenario/macro sugar).
`vpx_list_streams` and the embedded `ls --streams` return a deterministic, read-only inventory of the raw CFB streams in a table: absolute stream path, stored size and SHA-256 digest, sorted by path. The inventory is bounded to 4,096 returned streams, 512-byte printed paths, 100,000 inspected streams and 256 MiB hashed, with explicit `limits`, `truncated`, `truncation_reason` (`stream_count`, `response_budget` or `byte_budget`) and per-row `path_truncated` flags. Stored bytes are hashed without parsing, repairing or writing the table; unreadable or non-VPX containers are refused.

The compatibility rule catalog is validated as strict, version-2 data at server startup. Its WAV and wall rules link to the [native inventory](../data/compatibility-detectors-v1.json). The audit profile exposes read-only compatibility tools for listing checks, scanning and comparing tables. [Scan limits and examples](HOW_TO.md#scan-compatibility-offline). See the [tested evidence matrix](COMPATIBILITY_MATRIX.md) and [sanitized executable report](COMPATIBILITY_EVIDENCE.json).

Schema-v3 `vpx_audit_performance` aggregates source-bound static mesh, image and audio sizes with explicit estimates and incomplete coverage; it ranks at most 64 mesh-preview candidates by exact unused decoded vertex-buffer bytes and emits cross-domain resource profiles for comparing stored payload sizes with bounded decoded estimates where available. These are different measures, not a combined savings score or runtime prediction. Schema-v3 `vpx_audit_assets` groups exact stored image/sound payload duplicates, flags potentially unreferenced assets, and summarizes stored image/sound/material metadata. Bounded observations cover zero image dimensions, unlinked images without payload, empty sound payloads, zero WAV format fields, unvalidated encoded PNG/JPEG payloads, stored-versus-decoded image dimension mismatches, and payloads not validated under the bounded plain-PCM policy; finite material parameter ranges are also reported. Unknown image formats are counted but not validated, and non-PCM-policy findings may represent another format or unsupported parameters rather than corrupt audio. These are structural checks, not quality verdicts; helper indirection, external dependencies, render settings and runtime use remain outside this report. Sound candidates are withheld when calls are dynamic or parsing is incomplete; ambiguous names are unassessed. Sound byte totals are not decoded-memory estimates and no removal is implied. Schema-v4 `vpx_analyze_lighting` reports stored lights, flashers, reflection-related flags, shared light state-source links, primitive/flasher rendering configuration, and counts unresolved stored image/material links grouped by source object type and stored relation. It proposes within-table median intensity/falloff values for visible desktop role groups with at least three peers. These are unvalidated review candidates, not GI classification or visual-quality claims; dynamic references are outside the missing-link counts. `vpx_analyze_physics` reports stored global physics settings, finite physics-material ranges, per-object override/reference coverage and literal framework-name candidates. It does not infer framework integration or recommend target values. `vpx_audit_timers` reports stored timer state/interval and lexical event candidates; it does not infer scheduling or runtime behavior. `vpx_compare_screenshots` compares bounded PNG/JPEG screenshots only when caller-supplied camera/render/lighting metadata and dimensions match; it reports pixel metrics, not perceptual or gameplay equivalence. `vpx_audit_cabinet_dependencies` correlates static integration hints with candidate files under up to two explicitly configured installation roots; dynamic paths remain uncertain and missing known paths are not proof of absence. `vpx_plan_group_transform` plans bounded 2D translation, rotation, scaling and explicit-reference alignment for 2–8 selected walls, ramps, rubbers, invisible polygon triggers, shaped playfield lights or supported flashers; negative scale factors reflect the selected coordinates around the corresponding pivot axis. Trigger centers remain coupled to the control-point mean; supported center-only objects receive translation, rotation, scaling and alignment through reviewed typed property steps. Center-anchor transforms alter anchor coordinates only, leaving object orientation and dimensions unchanged. Reflections retain control-point order, so reflected contours reverse winding; collision/runtime behavior is not verified. Transforms for other object layouts, part-group members and 3D geometry remain unsupported. Change sets can be applied only as reviewed, no-clobber copies; reversal is limited to script and allowlisted scalar property edits whose proposed state and exact inverse can be verified. Three-way analysis validates both change sets against one exact base, reports duplicates and conflicts, and refuses to imply merge safety for unsupported operations. Merge plans preserve parent IDs, combine only supported edits, and require independent rebuilt-candidate validation. Counts are allowlist sizes, not promises that all fields are present or editable in every table. Use the live MCP schema and preview eligibility; unsupported, missing or noncanonical raw records fail closed.

`vpx_plan_script_renumber` plans a device-number renumbering of the embedded script from a device map (`schemas/device-map-v1.schema.json`) and the C2 symbol table, writing a fresh script file below `VPX_OUTPUT_ROOT` plus the C6 structure diff and symbol delta; it rewrites only the integer arguments of `Controller.Switch`, `PulseSw`, `SolCallback`, `SolMask`, `Controller.Lamp`, `Lampz.*` and `SetLamp`, refuses ambiguous anchors, unresolved expressions, unmapped sites, non-unique targets and zero-change plans, and never applies the script to the table. The old number of a map row comes from its optional `old_number`, or uniquely from a matching registered handler literal or the object name's trailing number; both map bindings (`table.sha256` and optional `script_sha256`) must match the table.

`vpx_analyze_lighting` schema v4 groups unresolved stored image and material references by source object type and stored relation, in addition to the overall counts. These groups cover stored links resolved against table catalogs, not dynamic/script-driven references. Stored configurations do not establish renderer output or rendering quality.

`vpx_plan_group_transform` also supports translation, rotation, scaling and explicit-reference alignment of center anchors through typed `VCEN` component edits for flippers, bumpers, kickers, gates, plungers, spinners, timers, decals, point lights and point triggers, plus positioned flashers. Primitive and hit-target centers use their existing typed position fields. Center transforms move only anchor coordinates; object orientation and dimensions remain unchanged. Shape-based items continue using control-point transforms. A group selection expands to at most 16 validated sequence steps.

## Embedded Visual Pinball reference

`vpx_read_vpinball_reference` serves vpx-mcp's own Visual Pinball 10.9 reference, embedded in the binary from `docs/vpinball/` and derived from the upstream `vpinball/vpinball` `docs/` folder at a pinned commit (`e1e5aea…`, 25 December 2026): the chapters `overview`, `physics`, `rendering`, `scripting`, `api` (the script API surface: properties, types, access and method signatures), `formats` and `changelog`. It reads a chapter by `chapter` and `start_line` (continued with `next_line`) or searches all chapters with `query` (every word must appear on a line, ASCII case-insensitive; hits carry the nearest heading; results are cut at `limit`, default 50, maximum 200 and reported as `truncated`). It takes no table path, reads no files at run time and uses no network. The response names the pinned upstream commit and states that the text is our own summary, not the upstream documents; the upstream text is not copied because its licence cannot be adopted by this MIT repository — see [vpinball/README.md](vpinball/README.md) and [CINEMAGI.md](CINEMAGI.md) for the baked-light method the chapters refer to.

## Tool discovery profiles

Set `VPX_TOOL_PROFILES` to a comma-separated combination of `inspect`, `audit`, `author`, `optimize`, `project`, `cabinet` and `runtime` to limit the discovered tool inventory. The `author` profile includes portable change-set creation, inspection and validation; they do not authorize application. The `project` profile includes manifest discovery, static CI reports, staged extraction/assembly, round-trip checking and editor-save review under `VPX_PROJECTS_ROOT`. Extraction and assembly create only project artifacts and separately require `VPX_ENABLE_PROJECT_WRITES=1`; profile selection does not authorize them. The `cabinet` profile groups read-only ROM, stored-reference, lexical script-dependency and configured-installation comparison evidence. Configure optional roots with `VPX_CABINET_INSTALL_A_ROOT` and `VPX_CABINET_INSTALL_B_ROOT`; only known component candidate locations are checked. The `runtime` profile selects only the gated runtime tools: the three headless-simulation tools when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1` are set, and `vpx_player_session_run` when both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_PLAYER_SESSION=1` are set; no other profile includes runtime tools. Unset or `full` keeps all available tools visible for backward compatibility (including each gated runtime tool only when its own gates are set). Hidden tools are also denied when called directly; the setting does not grant source-write authorization.

## Object lifecycle

| Type | Creation | Duplication | Tail removal | Control-point editing |
| --- | --- | --- | --- | --- |
| Flipper | Default | Center | Yes | — |
| Bumper | Default | Center | Yes | — |
| Kicker | Default | Center | Yes | — |
| Light | Default or shaped polygon | Center, including supported shaped playfield lights | Yes | Shaped playfield |
| Plunger | Default | Center | Yes | — |
| Spinner | Default | Center | Yes | — |
| Gate | Default | Center | Yes | — |
| Primitive | Default + static OBJ/glTF/GLB install | XY, preserves Z | Yes | Mesh tools instead |
| Wall | Polygon | First point | Yes, extra dependency checks | Yes |
| Ramp | Path | First point | Yes | Yes, including Z |
| Rubber | Closed loop | First point | Yes | Yes |
| Trigger | Invisible polygon | Canonical center | Yes | Supported invisible polygon |
| Flasher | Ordinary playfield polygon | First point | Yes, extra dependency checks | Supported ordinary playfield |
| Hit target | Default | XY, preserves Z | Yes | — |
| Timer | Default disabled, 100 ms | Playfield center | Yes | — |
| Decal | Default image/manual-size | Playfield center, canonical FONT only | Yes | — |
| Text box | Default 100x50-unit rectangle within 1000x750 backdrop coordinates | Translates both corners from x/y first-corner anchor | Yes | — |

Creation/duplication names follow the identifier policy (1–31 ASCII characters, starting with a letter). Appends use canonical final slots. Duplication requires an empty/whitespace script, unique unlocked ungrouped origin outside collections; cloned objects retain their other stored configuration but not event wiring. Removal is tail-only, empty-script, unique and dependency-gated; no slot reindexing. Wall/flasher checks include conservative scans for name occurrences in unrelated streams. Specialized light, trigger, primitive and flasher layouts may be refused. Decal and TextBox FONT descriptors are preserved exactly; only supported version-1 tag-only framing is accepted for selective edits.

Reviewed rename supports a uniquely named unlocked canonical item in an empty-script table, with exact old/new identifier and no group, collection, surface or other narrow/wide name occurrence in retained bytes (including target non-NAME records). Existing dependencies, case-only changes and unknown layouts are refused; no cascade or script rewrite. This is not a proof of runtime/external reference absence.

## Format policy

| Operation | 1072 | 1080 | Notes |
| --- | --- | --- | --- |
| New minimal table | Yes | No | Version 1072 template only |
| Default item / geometry / embedded media append | Yes | Yes | Version-matched isolated template; no conversion |
| Supported duplication and tail removal | Yes | Yes | Exact canonical layout and dependency checks |
| Legacy material append | Yes | No | Complete canonical MATE/PHMA or empty catalog |
| Modern material append / replace | No | Yes | Aligned MATR/MATE/PHMA or empty catalog; exact old canonical rows |
| Collection append / replace | Yes | Yes | Empty script, exact members |
| Static primitive mesh install / replace | Yes | Yes | Restricted canonical static layout |
| Other property / reference / script edits | Layout-dependent | Layout-dependent | Each planner verifies exact applicable records and source |

Read-only inspection can parse other layouts supported by pinned VPin or VPXTool; there is no claim of blanket compatibility with all Visual Pinball releases, standalone/mobile or cabinet configurations. Stored format numbers are not a certification of a particular Visual Pinball runtime version.

## Editable object fields

| Object | Numeric | Boolean/RGB/integer | References |
| --- | ---: | ---: | ---: |
| flipper | 13 | 3 | 4 |
| bumper | 8 | 7 | 2 |
| light | 11 | 5 | 1 |
| kicker | 5 | 2 | 2 |
| primitive | 25 | 5 | 2 |
| flasher | 8 | 3 | 2 |
| plunger | 18 | 0 | 1 |
| spinner | 5 | 0 | 1 |
| gate | 7 | 0 | 1 |
| wall | 7 | 0 | 6 |
| ramp | 13 | 0 | 3 |
| rubber | 9 | 0 | 3 |
| trigger | 1 | 0 | 1 |
| hit target | 14 | 4 | 3 |
| timer | 0 | 2 | 0 |
| decal | 3 | 0 | 3 |
| text box | 0 | 4 | 0 |
| **Total** | **147** | **35** | **35** |

219 combined object fields: 149 numeric (stored f32), 29 Boolean, five RGB, one signed integer and 35 references. Numeric/typed discovery: `vpx_get_editable_properties`. Reference eligibility: exact existing explicit record, matching type, name, source and catalog destination. Reference names use the schema enum rather than arbitrary property paths. Bounds are conservative tool policy and not runtime recommendations. RGB values are JSON triplets; material colors instead use packed 0xRRGGBB.

### Flipper

Numeric: `flipper_strength`, `flipper_mass`, `flipper_elasticity`, `flipper_friction`, `flipper_start_angle`, `flipper_end_angle`, `flipper_height`, `flipper_return`, `flipper_ramp_up`.

Boolean/RGB: `flipper_visible`, `flipper_enabled`, `flipper_reflection_enabled`.

References: `flipper_image`, `flipper_material`, `flipper_rubber_material`, `flipper_surface`.

### Bumper

Numeric: `bumper_force`, `bumper_radius`, `bumper_threshold`, `bumper_height_scale`, `bumper_orientation`, `bumper_ring_speed`.

Boolean/RGB: `bumper_cap_visible`, `bumper_base_visible`, `bumper_ring_visible`, `bumper_socket_visible`, `bumper_hit_event`, `bumper_collidable`, `bumper_reflection_enabled`.

References: `bumper_cap_material`, `bumper_surface`.

### Light

Numeric: `light_intensity`, `light_fade_speed_up`, `light_fade_speed_down`, `light_falloff_radius`, `light_falloff_power`, `light_transmission_scale`, `light_depth_bias`, `light_mesh_radius`, `light_bulb_halo_height`.

Boolean/RGB: `light_visible`, `light_show_bulb_mesh`, `light_reflection_on_ball`, `light_color`, `light_color2`.

References: `light_surface`.

### Kicker

Numeric: `kicker_radius`, `kicker_orientation`, `kicker_scatter`, `kicker_hit_accuracy`.

Boolean/RGB: `kicker_enabled`, `kicker_fall_through`.

References: `kicker_material`, `kicker_surface`.

### Primitive

Numeric: `primitive_rotation_x`, `primitive_rotation_y`, `primitive_rotation_z`, `primitive_translation_x`, `primitive_translation_y`, `primitive_translation_z`, `primitive_object_rotation_x`, `primitive_object_rotation_y`, `primitive_object_rotation_z`, `primitive_elasticity`, `primitive_friction`, `primitive_depth_bias`, `primitive_position_x`, `primitive_position_y`, `primitive_position_z`, `primitive_size_x`, `primitive_size_y`, `primitive_size_z`.

Boolean/RGB: `primitive_visible`, `primitive_hit_event`, `primitive_collidable`, `primitive_reflection_enabled`, `primitive_backfaces_enabled`.

References: `primitive_image`, `primitive_material`.

### Flasher

Numeric: `flasher_height`, `flasher_rotation_x`, `flasher_rotation_y`, `flasher_rotation_z`, `flasher_modulate_vs_add`, `flasher_depth_bias`, `flasher_position_x`, `flasher_position_y`.

Boolean/RGB: `flasher_visible`, `flasher_display_texture`, `flasher_color`.

References: `flasher_image_a`, `flasher_image_b`.

### Plunger

Numeric: `plunger_width`, `plunger_height`, `plunger_z_adjust`, `plunger_stroke`, `plunger_speed_pull`, `plunger_speed_fire`, `plunger_mech_strength`, `plunger_park_position`, `plunger_scatter_velocity`, `plunger_momentum_xfer`, `plunger_rod_diam`, `plunger_ring_gap`, `plunger_ring_diam`, `plunger_ring_width`, `plunger_spring_diam`, `plunger_spring_gauge`, `plunger_spring_loops`, `plunger_spring_end_loops`.

References: `plunger_surface`.

### Spinner

Numeric: `spinner_rotation`, `spinner_height`, `spinner_length`, `spinner_damping`, `spinner_elasticity`.

References: `spinner_surface`.

### Gate

Numeric: `gate_length`, `gate_height`, `gate_rotation`, `gate_elasticity`, `gate_friction`, `gate_damping`, `gate_gravity_factor`.

References: `gate_surface`.

### Wall

Numeric: `wall_threshold`, `wall_slingshot_force`, `wall_slingshot_threshold`, `wall_elasticity`, `wall_elasticity_falloff`, `wall_friction`, `wall_scatter`.

References: `wall_top_image`, `wall_side_image`, `wall_top_material`, `wall_side_material`, `wall_slingshot_material`, `wall_physics_material`.

### Ramp

Numeric: `ramp_height_bottom`, `ramp_height_top`, `ramp_width_bottom`, `ramp_width_top`, `ramp_left_wall_height`, `ramp_right_wall_height`, `ramp_left_wall_height_visible`, `ramp_right_wall_height_visible`, `ramp_threshold`, `ramp_elasticity`, `ramp_friction`, `ramp_scatter`, `ramp_depth_bias`.

References: `ramp_image`, `ramp_material`, `ramp_physics_material`.

### Rubber

Numeric: `rubber_height`, `rubber_hit_height`, `rubber_elasticity`, `rubber_elasticity_falloff`, `rubber_friction`, `rubber_scatter`, `rubber_rotation_x`, `rubber_rotation_y`, `rubber_rotation_z`.

References: `rubber_image`, `rubber_material`, `rubber_physics_material`.

### Trigger

Numeric: `trigger_hit_height`.

References: `trigger_surface`.

### Hit target

Numeric: `hit_target_rotation`, `hit_target_threshold`, `hit_target_elasticity`, `hit_target_elasticity_falloff`, `hit_target_friction`, `hit_target_scatter`, `hit_target_depth_bias`, `hit_target_drop_speed`, `hit_target_position_x`, `hit_target_position_y`, `hit_target_position_z`, `hit_target_size_x`, `hit_target_size_y`, `hit_target_size_z`.

Boolean: `hit_target_visible`, `hit_target_hit_event`, `hit_target_collidable`, `hit_target_reflection_enabled`.

References: `hit_target_image`, `hit_target_material`, `hit_target_physics_material`.

### Timer

Boolean: `timer_enabled`. Integer: `timer_interval` (1–600,000 ms; exact old signed i32 value).

### Decal

Numeric: `decal_width`, `decal_height`, `decal_rotation`.

References: `decal_surface`, `decal_image`, `decal_material`.

### Text box

The read-only object-property snapshot reports both backdrop-space corners, bounded display text and font name, font/background RGB, intensity, alignment, transparency/DMD flags and timer state. Typed edits support `text_box_transparent`, `text_box_is_dmd` (only when its explicit record exists), `text_box_font_color` and `text_box_back_color`; text, intensity, alignment and corners remain read-only.


## Global fields and table references

Seven global numeric fields: `gravity_internal`, `friction`, `elasticity`, `elastic_falloff`, `slope_min_deg`, `slope_max_deg`, `global_difficulty`.

Nine table-level image/material reference fields: `playfield_image`, `backglass_desktop_image`, `backglass_fullscreen_image`, `backglass_single_screen_image`, `color_grade_image`, `ball_image`, `ball_front_image`, `environment_image`, `playfield_material`.

Slope ordering must remain valid; nonempty unique destinations and existing explicit records are required for table references. Only the nine object surface fields support clearing a reference. Surface targets must be uniquely named unlocked walls with stored points and finite top height; no runtime height or containment inference.

## Geometry authoring

`vpx_plan_create_geometry` accepts `geometry.kind` and the required fields below, in addition to a list of XY points. Coordinates are in stored playfield units.

| Kind | Points | Other fields |
| --- | --- | --- |
| wall | 3–128 closed | height_bottom, height_top, collidable |
| ramp | 2–128 open | height_bottom, height_top, width_bottom, width_top, left_wall_height, right_wall_height, smooth, collidable |
| rubber | 3–128 closed | height, thickness (integer), smooth, collidable |
| trigger | 3–128 closed | hit_height, enabled |
| flasher | 3–128 closed | height, alpha (integer 0–100), visible, smooth |
| shaped_light | 3–128 closed | center (XY), intensity (0–1000), falloff_radius (1–1000), smooth |

No repeated closing point. Degenerate/duplicate/intersecting control geometry is refused. This does not certify smooth interpolated shapes, mesh collision or clearance.

Existing wall, ramp, rubber, invisible polygon trigger, shaped playfield light and ordinary playfield flasher points can be inspected, edited and have topology changed under their specific policy. Ramp Z edits are supported. Trigger center must equal the point mean and is coupled to edits; light center is independent. Backglass/linked/display flasher layouts and unsupported trigger shapes are refused. Single insert/delete or batch of 2–16 topology actions; final cap 128 points. Topology requires auto-textured, non-slingshot, unlocked points and canonical deleted records.

## Media and materials

| Asset | Supported operations | Restrictions |
| --- | --- | --- |
| PNG/JPEG | Inspect external, insert, compatible replace, tail remove | 32 MiB encoded; 8-bit supported image types; up to 4096 pixels per dimension. Replacement requires matching actual format, dimensions, decoded color and transparency class; linked, hashed (MD5H), animated PNG and LZW layouts excluded. |
| PCM WAV | Inspect external, insert, compatible replace, tail remove | Canonical 44-byte header; mono/stereo; 8/16-bit; 8–192 kHz; consistent alignment/length, no extra chunks or odd-byte payload. Replacement matches rate/channels/bit depth; routing preserved. |
| Legacy material | Append | Name plus five settings; rendering and physics rows created together, version 1072. |
| Modern material | Append, same-name replace | Name plus 17 settings; version 1080, canonical aligned catalogs; use catalog modern_edit_spec for old values. |
| Collection | Append, same-name ordered membership/event/group edit | 1024 members maximum, empty script, exact unique unlocked members; single-event suppression requires collection events. |

Media insertion uses generated names/metadata and neutral sound routing offsets. No automatic transcoding, resampling, or assignment. Asset removal requires empty script, known item catalog, no linked images and no detected stored or narrow/wide name references; conservative false positives are possible. Material and collection tail removal is supported for exact canonical rows/streams with empty script, known items and no retained narrow/wide name occurrences. Legacy and modern compatibility rows are removed together, and collections require unique unlocked members. Conservative substring matches can refuse benign cases.

## Mesh authoring and inspection

| Capability | Policy |
| --- | --- |
| External OBJ inspection/import | Self-contained UTF-8, 8 MiB, 65,535 expanded vertices, 100,000 triangle faces, 4096-byte lines, bounded finite components, explicit positive declared v/vt/vn, unit normals; no external directives, duplicate/degenerate triangles or implicit triangulation. |
| Static glTF/GLB import | Single self-contained buffer, identity node and indexed triangle primitive; packed float32 positions/normals/UVs, u16/u32 indices, no external URIs, materials, animations, sparse accessors or transforms. Local units, reflected Z, reversed winding, top-left UV convention. 8 MiB input cap. |
| Static primitive replacement | Exact source and mesh hashes, target identity and expected mesh flag; known canonical records, bounded zlib, preserve all nonmesh records. Animated, locked, playfield, explicitly bounded and mixed/incomplete meshes excluded. |
| Existing native mesh inspection | 131,072 vertices, 100,000 triangles, compressed/uncompressed base mesh, 16/32-bit indices; bounded inflation, 1–256 rows per page. |
| OBJ text export | Exact source hash, vertex pages then triangle pages; local base geometry, inverse coordinate conversion, no files written, no animation/material/transform export. |

Diagnostics are index topology, not welded topology or runtime collision proof. Export may not reimport byte-identically; imported vertex order and deduplication can differ. FBX, animated mesh import and automated optimization application are not implemented. The read-only optimization preview merges only byte-identical complete referenced vertices and discards unused vertices, retaining every triangle corner attribute/order; it reports native candidate hashes and decoded-byte savings, not compressed size or gameplay gains.

Table mesh audit (`vpx_audit_meshes`) scans 1–16 stored slots per page, with a 10,000-slot cap and bounded raw item reads. Returns per-primitive status, summary and page-only totals (mesh vertices/triangles, decoded/stream sizes and quality diagnostics); failures remain visible. Aggregate disjoint pages at the same source hash for table totals. These counts do not predict runtime rendering cost.

## Transactions

Both orchestration modes accept 2–8 operations and a 48 KiB manifest policy.

Independent batch kinds (15): `script`, `object_property`, `table_property`, `asset`, `asset_append`, `collection`, `material_append`, `modern_material`, `table_reference`, `asset_remove`, `typed_property`, `object_reference`, `control_points`, `item_append`, `item_remove`.

All plans bind one original revision; conflicting targets and overlapping hash-bound streams are refused. Item appends may share a batch or one tail item removal may occur, not both. Structural appends exclude scripts. Collection/material/table-reference/asset-removal plans are exclusive GameData writers; asset removal additionally excludes object references and asset replacement. Numeric/append-only batches can use one staging copy; other independent batches use private intermediate copies.

Dependent sequence kinds (23): `item_append`, `geometry_append`, `item_duplicate`, `item_remove`, `asset_append`, `image_replacement`, `sound_replacement`, `asset_remove`, `material_append`, `modern_material`, `collection`, `catalog_remove`, `item_rename`, `object_property`, `typed_property`, `object_reference`, `table_property`, `table_reference`, `control_points`, `point_topology`, `primitive_mesh`, `full_script`, `script_fragment`.

All step edits use the original source hash but expected indices/values refer to the actual previous private state. The complete state chain and reviewed intent are recomputed; script edits must be last. This permits referencing newly created objects/assets, repeated GameData changes and multiple descending tail removals when every individual policy passes. Dependent sequences use a single private stage for supported item/media appends, tail removals, numeric/typed/reference/geometry edits, material and collection changes/removals. Image/sound replacements, mesh and script edits also use the private stage; all 23 step kinds are implemented, with sequences bounded to 16 steps. The final private stage is published directly without a second full copy. Sequences remain capped at 512 MiB per table stage and 2 GiB cumulative stage sizes; media input 32 MiB, mesh inputs 8 MiB. Limits are not measured I/O or memory ceilings.

## Command-line builders

These commands are independent of the MCP tool surface; each prints one JSON
report and is described with its arguments in the
[CLI and environment reference](CLI_REFERENCE.md). None of them launches Visual
Pinball or a table script. Write gates apply per surface: `vpx-mcp --help` and
`vpx-mcp --capabilities` list each variable, the surface enforcing it and the
`VPX_ENABLE_MCP_WRITES` + `VPX_ENABLE_SOURCE_WRITES` pairing. The embedded
VPXTool passthrough is ungated, so `importvbs` writes a table with no write
variable set.

| Builder | Scope | Limits and boundaries |
| --- | --- | --- |
| `--design-compile` | Typed machine design → new 1080 or 1072 candidate with an ownership manifest and verified MAC | Design JSON up to 256 KiB; profile `blank` needs no resources, `vpw-basic`/`vpw-modules` require a local package under `VPX_VPW_RESOURCES_ROOT` and never fall back to blank. A run directory is owned by one attempt: ownership conflicts, changed designs and non-empty destinations stop regeneration. |
| `--layout-check` | Static clearance, lane and shot-graph analysis; optional SVG overlay | Reports `pass` or `needs_evidence` (exit code 3); geometry and declared design fields only — no simulation. |
| `--repair-plan` | Allowlisted layout-field repairs with a bounded search budget (1–3) | Proposes only; never applies. Nudges are capped at 80 stored units and minimum flipper length is enforced. |
| `--controller-adapter` | Device-manifest validation and mock-trace replay | Up to 1,024 devices; no hardware probe or player session. |
| `--controller-codegen` | Deterministic switch/coil/lamp binding helpers; optional `--adapter-out` manifest validation and mock replay | No ROM embedded; no player session; adapter-blocked result exits 3 after writing both outputs. |
| `--vpw-parts` | Resolve and place parts from a pinned local catalog | Request up to 1 MiB; up to 2,048 parts and 2,048 placements. |
| `--blender-jobs` | `plastic_extrusion`, `wire_sweep`, `neutral_proxy` meshes with validation receipts | Request up to 256 KiB; contour ≤ 256 points, centreline ≤ 512 points, sides ≤ 32, mesh ≤ 8 MiB, triangle ceiling 100,000, timeout ≤ 900 s. Requires a local Blender 5.x. |
| `--photocraft-recipe` | Headless PhotoCraft batch on one master, one derived PNG/JPEG | Request up to 256 KiB; up to 32 steps; master up to 512 MiB; output ceiling 256 MiB; timeout ≤ 1800 s. The master is hashed before and after and never written. |
| `--cinemagi-plan` | Deterministic `GcBindAll` block plus baked-light plan and host-script audit | Request up to 256 KiB; host script ≤ 8 MiB; lamps ≤ 1,024, binds ≤ 256 per lamp, manual rows ≤ 4,096, exceptions ≤ 1,024, table lights ≤ 1,001; fade 1–60,000 ms, gain 0.001–100. Static audit only; see [CinemaGI](CINEMAGI.md). |
| `--runtime-control`, `--runtime-receipt`, `--evidence-check` | stdin → stdout records for a player session or separate headless simulation receipt validation | Input ≤ 1 MiB; up to 64 observations/failures in a control record, 512 steps and 20,000 events in a receipt, 256 sources and 512 landmarks in an evidence check. Player support is Visual Pinball 10.9 build 7328 or newer; `source: "headless_sim"` receipts validate `vpxsim/1` simulation evidence separately with `runtime_tested: false` and no player/rendering/NVRAM claims. |
| `--vpin-differential` | Field-by-field comparison of the VPin and embedded VPXTool expansion of one table | Read-only; optional fresh `--json` report. |
| `--vpw-resources-doctor` | Read-only classification of the local VPW package | Reads only `VPX_VPW_RESOURCES_ROOT` (plus optional `VPX_VPW_TABLES_ROOT`, `VPX_PLAYER_EXE` for reporting). |

## Inspection and transport limits

| Area | Limit / behavior |
| --- | --- |
| Table discovery | Depth 1–20, up to 1000 returned tables; bounded directory traversal |
| Native object pages | Up to 25 items |
| Collections, assets, graph pages | Up to 100 rows |
| Script page | Up to 200 lines, 1024 UTF-8 bytes per displayed line |
| Script lexical analysis | 8 MiB decoded script, 4096 tokens per statement, up to 100 rows |
| Script edits | 4096 bytes per fragment, 8192 per full old/new script |
| Control-point pages | 1–128 rows |
| Native worker | Two concurrent workers, 64 KiB request, 4 MiB stdout, 16 KiB stderr, 120 s read deadline, 600 s write deadline |
| VPXTool adapter | Two concurrent commands, 512 KiB per output stream, 120 s deadline |

Paging bounds responses, not all parser allocations; use trusted files. No OS memory sandbox. See [security](../SECURITY.md), [how-to](HOW_TO.md) and [tool reference](TOOL_REFERENCE.md).
