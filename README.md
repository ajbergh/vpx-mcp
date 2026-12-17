# VPX MCP

Independent, general-purpose Model Context Protocol server for AI-assisted Visual Pinball table inspection, diagnostics and development. Read-only by default; optional source-file editing is available through an explicitly enabled destructive MCP tool. Experimental script, numeric object-property, global table-property and supported asset editing also remain available through local copy-only operator transactions. No dependency on any particular table generator or asset extraction project.

## Status

The project implements 96 MCP tools using the official Rust SDK (`rmcp`), a narrowly allowlisted VPXTool command adapter, and selective native VPin parsing. It is not a released binary or an audited security sandbox. The merged 47-tool baseline passed Windows, Linux and macOS CI (run 49954562013). Real-table regression and runtime compatibility testing remain outstanding. No upstream project is forked. See [roadmap](docs/ROADMAP.md) for the native `vpin` integration roadmap.

## Requirements

- Current stable Rust toolchain (edition 2024; install with rustup).
- A compatible VPXTool binary. The command mappings were reviewed against upstream main commit `baf64e0c63affb31b5bba51554026efc4e7095a6` (Cargo package version 0.40.5). Older releases may lack some commands.
- An MCP client that supports local stdio servers (Codex, Claude Code, or VS Code).
- An existing local directory of VPX tables. Start with a disposable development/test directory.

The server uses no Python, Node, Docker or WSL at runtime. Python is used only by the optional protocol smoke test.

## Build

```sh
cargo build --release --locked
cargo test --locked
```

The repository includes `Cargo.lock`; CI enforces `--locked` builds and tests.

If installing VPXTool from source for matching command support:

```sh
cargo install --git https://github.com/francisdb/vpxtool --rev baf64e0c63affb31b5bba51554026efc4e7095a6 --locked vpxtool
```

## Connect to Codex on Windows

Add the following to your Codex configuration (adjust the paths to real executables and a dedicated table directory):

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'

[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPXTOOL_PATH = 'C:\Tools\vpxtool.exe'
```

Other MCP client examples are in `examples/`. On Linux/macOS use absolute paths such as `/home/user/bin/vpx-mcp` and `/home/user/bin/vpxtool`. The server must be executed on the same machine (or accessible filesystem) as your tables. It exposes no HTTP port. Do not expect a cloud-only client to access a local PinCab filesystem without a suitable local bridge.

## Tool catalog

Each table parameter is a path relative to `VPX_TABLES_ROOT`. Both files in a comparison must belong to the configured root. Only `.vpx` files are supported initially.

| Tool | Backend |
| --- | --- |
| `vpx_table_summary` | Native VPin: metadata, stored counts and script size |
| `vpx_read_script_page` | Native VPin: numbered script pages |
| `vpx_search_script` | Native VPin: literal script search |
| `vpx_find_game_items` | Native VPin: paginated object search with name, type and reference filters |
| `vpx_get_game_item` | Native VPin: object metadata and references by file index |
| `vpx_get_object_properties` | Native VPin: selected type-specific stored properties |
| `vpx_collection_catalog` | Native VPin: collection metadata and event flags |
| `vpx_get_collection_members` | Native VPin: ordered member names by collection index |
| `vpx_image_catalog` | Native VPin: image metadata and inline payload sizes |
| `vpx_sound_catalog` | Native VPin: sound metadata, routing and WAV headers |
| `vpx_material_catalog` | Native VPin: rendering material metadata |
| `vpx_physics_material_catalog` | Native VPin: friction, elasticity, falloff and scatter |
| `vpx_get_table_settings` | Native VPin: stored playfield geometry and global physics |
| `vpx_get_dependency_graph` | Native VPin: static stored-name reference edges |
| `vpx_find_asset_references` | Native VPin: reverse lookup by exact target name |
| `vpx_find_missing_references` | Native VPin: references with no matching catalog entry |
| `vpx_list_script_functions` | Native VPin: lexical procedure declarations |
| `vpx_analyze_event_handlers` | Native VPin: event-name candidates and stored owner matches |
| `vpx_analyze_script_dependencies` | Native VPin: lexical API and literal dependency hints |
| `vpx_audit_structured` | Native VPin: typed consistency and AST script diagnostics |
| `vpx_get_unified_dependency_graph` | Native VPin: stored edges and lexical script evidence |
| `vpx_find_script_references` | Native VPin: lexical references to an exact target name |
| `vpx_get_table_fingerprint` | Native worker: streaming source SHA-256 and byte count |
| `vpx_plan_script_edit` | Read-only exact script edit preview bound to source hash |
| `vpx_validate_change_plan` | Recompute and check a stateless preview manifest |
| `vpx_plan_property_edit` | Read-only allowlisted numeric object property preview |
| `vpx_validate_property_plan` | Recompute property preview against source |
| `vpx_inspect_replacement_asset` | Inspect configured external PNG/JPEG/PCM WAV and fingerprint |
| `vpx_plan_image_replacement` | Read-only compatible inline image replacement preview |
| `vpx_plan_sound_replacement` | Read-only compatible PCM sound replacement preview |
| `vpx_validate_asset_plan` | Recompute preview against both source and replacement |
| `vpx_plan_table_property_edit` | Preview a source-bound global numeric table property edit |
| `vpx_validate_table_property_plan` | Recompute the global property preview |
| `vpx_plan_batch` | Compose ordered, nonconflicting source-bound previews |
| `vpx_validate_batch_plan` | Recompute and validate a reviewed batch |
| `vpx_get_write_capabilities` | Report opt-in source-write availability and backup policy |
| `vpx_apply_source_edit` | **Destructive**, explicitly enabled source-file replacement using a reviewed manifest and mandatory backup |
| `vpx_compare_native` | Paginated exact non-MAC stream hashes, decoded script and selected table-setting differences |
| `vpx_list_backups` | List recorded source revisions for an exact table path |
| `vpx_inspect_backup` | Verify backup and candidate hashes/MAC and current source relation |
| `vpx_restore_backup` | **Destructive**, opt-in restore with a new recovery backup |
| `vpx_compare_objects` | Compare named game items, flag ambiguous names and moved slots |
| `vpx_compare_assets` | Compare named images and sounds by exact stored stream hashes |
| `vpx_get_editable_properties` | Discover exact supported properties, values, bounds and record eligibility |
| `vpx_compare_object_fields` | Compare selected fields of one uniquely named object |
| `vpx_plan_create_game_item` | Preview appending a default flipper, bumper or kicker |
| `vpx_plan_create_geometry` | Preview control-point wall, ramp, rubber or trigger creation |
| `vpx_get_control_points` | Read paginated stored control-point coordinates and flags |
| `vpx_plan_control_point_edit` | Preview nested XY/smoothing and ramp Z edits |
| `vpx_validate_control_point_plan` | Recompute a reviewed control-point edit |
| `vpx_validate_game_item_plan` | Recompute append-only object creation preview |
| `vpx_plan_remove_game_item` | Preview dependency-gated removal of the last item |
| `vpx_validate_remove_game_item_plan` | Recompute a reviewed tail-item removal manifest |
| `vpx_create_table` | Opt-in creation of a new empty VPX, without overwrite |
| `vpx_plan_insert_asset` | Preview appending a reviewed PNG/JPEG or PCM WAV |
| `vpx_validate_insert_asset_plan` | Recompute an insertion manifest against the source and media |
| `vpx_plan_full_script` | Preview initializing or replacing the entire bounded script |
| `vpx_plan_duplicate_game_item` | Preview cloning a configured simple object with a new name and center |
| `vpx_plan_assign_reference` | Preview assigning an existing image or rendering material |
| `vpx_validate_reference_plan` | Recompute a reviewed reference assignment |
| `vpx_plan_typed_property_edit` | Preview an existing boolean or RGB object field edit |
| `vpx_validate_typed_property_plan` | Recompute a reviewed boolean/RGB edit |
| `vpx_plan_modern_material_edit` | Preview modern material append or canonical replacement |
| `vpx_validate_modern_material_plan` | Recompute a reviewed modern material edit |
| `vpx_plan_table_reference_edit` | Preview an existing table-level image or material assignment |
| `vpx_validate_table_reference_plan` | Recompute a reviewed table reference assignment |
| `vpx_plan_collection_edit` | Preview collection append or ordered membership/event/group replacement |
| `vpx_validate_collection_plan` | Recompute a reviewed collection edit |
| `vpx_plan_remove_asset` | Preview conservative tail-only embedded image or sound removal |
| `vpx_validate_remove_asset_plan` | Recompute a reviewed asset removal |
| `vpx_plan_create_material` | Preview appending a version-1072 legacy material |
| `vpx_validate_material_plan` | Recompute a reviewed legacy material append |
| `vpx_version` | `vpxtool --version` |
| `vpx_list_tables` | Bounded filesystem discovery |
| `vpx_get_table_info` | `info show` |
| `vpx_get_script` | `script show` |
| `vpx_get_game_data` | `gamedata show` |
| `vpx_list_game_items` | `gameitems list` |
| `vpx_list_images` | `images list` |
| `vpx_list_sounds` | `sounds list` |
| `vpx_list_materials` | `materials list` |
| `vpx_list_collections` | `collections list` |
| `vpx_get_rom_name` | `romname` |
| `vpx_list_contents` | `ls` |
| `vpx_verify_table` | `verify --json` |
| `vpx_audit_table` | `audit` |
| `vpx_compare_tables` | `table diff` (no external script diff) |
| `vpx_optimize_preview` | `optimize --dry-run` |

The JSON report includes `command`, `exit_code`, `exit_success`, `status`, `stdout`, `stderr`, `truncated`, and `json` (parsed stdout only if it is complete JSON). Most VPXTool subcommands currently return human-readable output, so the envelope is structured, but individual records are not yet normalized. Audit and comparison may use a nonzero exit to report a finding or difference; inspect the actual output. A clean audit or MAC is not proof that a table plays correctly. Results can be truncated to 512 KiB per stream.

Native tools return versioned JSON objects rather than CLI envelopes. Script pages return at most 200 lines, each capped at 1024 UTF-8 bytes (with explicit truncation flags). Continue with `next_line`. Search is ASCII case-insensitive and may match comments or strings; it does not parse or execute VBScript. The summary reports counts stored in GameData, not independently verified stream counts. Native inspection now uses at most two concurrent one-shot worker subprocesses, with a 120-second execution deadline.

Example: call `vpx_search_script` with `{"path":"MyTable.vpx","query":"PlaySound","limit":50}`. Follow `next_line` as `start_line` to get additional matches.

### Native object and collection catalogs

Search by object name, exact type or exact referenced image, material, physics material or part group:

```json
{"path":"MyTable.vpx","query":{"item_type":"Flipper","reference":"Rubber","limit":10}}
```

The filters are combined with AND and match ASCII case-insensitively. Results include zero-based file indexes, visibility, lock state, editor layer, part group and asset references. Use the same filters and `next_index` as `query.start_index` for the next page. `vpx_get_game_item` accepts `path` and `index` to retrieve the same structured row. Indexes are not persistent identities; do not reuse them after the file changes. The item page limit is 25; collection and member pages allow 100. Strings are capped at 256 UTF-8 bytes and each item reference list at 16 entries, with explicit truncation indicators. The catalogs expose stored references, not proof of their validity or all type-specific properties. Collection members preserve file order and event-handling flags; they are not resolved against game items. All pages reparse the relevant streams and may allocate meshes or other object data internally, even though binary media are never returned.

### Native asset and settings catalogs

All four asset catalogs accept the same optional `query` with `name_contains`, `start_index`, and `limit` (1–100, default 50). For example, call `vpx_image_catalog` with:

```json
{"path":"MyTable.vpx","query":{"name_contains":"playfield","limit":25}}
```

Use `next_index` with the same filter for subsequent pages. `total_entries` is the unfiltered count from the selected representation. Names and import extensions are bounded at 256 UTF-8 bytes. Image dimensions are stored values, not decoded dimensions; import extensions are hints, not verified file formats. Inline encoded and LZW payload lengths exclude container overhead; linked images may have neither. Sound payload sizes exclude the WAV header, routing codes are preserved (0 = table, 1 = backglass), and volume, balance and fade are raw stored offsets. WAV metadata follows VPin's interpretation of the stored path.

Rendering and physics material catalogs prefer modern combined records when present and otherwise expose the respective legacy records separately. `source` identifies the representation; absent legacy physics records are reported explicitly rather than synthesized. Non-finite numeric values are returned as null.

Call `vpx_get_table_settings` with just the table path. Dimensions are in Visual Pinball units (VPU), slopes and scatter in degrees, and gravity is the stored internal value. A nonzero physics override or an external configuration may change effective settings at runtime. These tools do not resolve INI overrides, decode media, or validate gameplay.

Asset catalogs load the selected streams into memory before paging. They return metadata only, but large or malformed tables can still consume substantial resources. See the security policy.

### Static reference intelligence

The graph covers explicit playfield and ball image/material settings, game-item image/rendering material/physics material/part-group names and collection membership. Query by `target_kind` (`image`, `material`, `physics_material`, `part_group`, `game_item`), exact `target_name`, exact `source_name` or `resolution`. For example:

```json
{"path":"MyTable.vpx","query":{"target_kind":"image","target_name":"PlayfieldTexture","limit":25}}
```

`vpx_find_asset_references` requires a target name; `vpx_find_missing_references` selects only `not_found_in_catalog`. A graph response distinguishes `unique`, `ambiguous`, `not_found_in_catalog` and `catalog_unavailable` (for absent legacy physics records). Matching is ASCII case-insensitive. Duplicate names are counted, not silently resolved. Each edge has source kind/index/name, relation, target kind/name and candidate count. `total_edges` and `matching_edges` cover the whole scanned graph; continue with `next_index` as `query.start_index` and the same filters, for an unchanged table. Names are bounded at 256 UTF-8 bytes and pages at 100 edges.

This is a partial static graph, not proof of runtime validity. It excludes VBScript, dynamically loaded assets, external components, engine defaults and other references not exposed by these selected fields. A missing catalog match can represent a default or engine-specific convention; investigate before changing it. It cannot prove an asset is unused. Graph calls parse complete image and object streams before paging, so use trusted tables and OS resource controls.

### VBScript analysis (lexical evidence)

Three read-only tools examine embedded VBScript without executing it:

- `vpx_list_script_functions`: lists Sub, Function, Property Get/Let/Set declaration candidates and source lines.
- `vpx_analyze_event_handlers`: recognizes Sub names with an owner/event suffix and correlates owner prefixes with stored table, game-item and collection names. Duplicate owner names remain ambiguous. Unmatched common event suffixes are candidates for review, not confirmed errors.
- `vpx_analyze_script_dependencies`: recognizes selected API tokens such as CreateObject, GetObject, PlaySound, StopSound, PlayMusic, DOF, LoadVPM, GetTextFile, Execute and ExecuteGlobal. Simple first string or decimal integer arguments are reported when recognized. Known CreateObject ProgID prefixes give PinMAME, B2S, FlexDMD, UltraDMD or DirectOutput hints.

Example:

```json
{"path":"MyTable.vpx","query":{"start_line":1,"limit":25}}
```

Each response identifies its mode as `lexical_candidates`, reports a total match count and a bounded page. Continue using both `next_line` and `next_offset` as `query.start_line` and `query.start_offset`. Explicit continuation lines use the first physical line of the logical statement. The scanner recognizes apostrophe and statement-position Rem comments, quoted strings with doubled quotes, colon separators and whitespace-underscore continuations. The input limit is 8 MiB of decoded script and 4096 tokens per statement; results are limited to 100 rows with 256-byte bounded display fields.

This is not a full VBScript grammar, AST, symbol table, control-flow analysis or runtime resolver. It can miss complex syntax, non-ASCII identifiers, aliases, external files and dynamic expressions. A matching API token may refer to a user-defined name rather than the engine API. No component availability, event binding, script validity, asset usage or DOF device mapping is established. Never execute detected code or COM objects as part of inspection.

### Detailed object properties

Call `vpx_get_object_properties` with `{"path":"MyTable.vpx","index":12}` after discovering the index with `vpx_find_game_items`. Ten types are currently covered: Flipper, Bumper, Light, Flasher, Primitive, Kicker, Ramp, Wall, Plunger and Trigger. The response includes an explicit allowlisted selection of geometry, physics, rendering, flags, named references and mesh metadata, grouped by type. Unsupported object types return `properties_supported: false` and null properties rather than inventing fields.

These are stored VPin values, not effective simulation settings. Positions marked VPU are VP units; angles, raw legacy values and other property names follow the pinned VPin API. Missing optional and non-finite numeric values return null. Colors are RGB triplets, strings are limited to 256 UTF-8 bytes and the response indicates truncation. Primitive mesh bytes and full drag-point arrays are never serialized; only stored counts and payload sizes are returned. Full object streams may still be read by the isolated worker.

### Structured upstream audit and AST diagnostics

The native `vpx_audit_structured` tool exposes the pinned VPin 0.42.0 public audit API with its `script-audit` feature enabled. Unlike the lexical tools, this upstream feature parses the VBScript AST for selected checks, including syntax errors, missing Option Explicit, duplicate procedures, unused variables, name shadowing, timer/handler mismatches and certain PinMAME initialization hints. Other upstream audit checks cover references, asset storage and game-item consistency.

```json
{"path":"MyTable.vpx","query":{"scope":"ast_script","severity":"warning","limit":25}}
```

The optional filters are `scope` (all or ast_script), `severity`, exact kebab-case `code`, `start_index` and `limit` (1–100). Results include upstream diagnostic codes, severity, bounded messages, optional item names and script locations, total/matching counts by severity, and `script_parse_status`. Continue with `next_index` and identical filters on an unchanged table. The AST-only scope selects the known script-audit codes from this pinned version; it does not disable other upstream checks. A parse error is returned as a finding rather than a clean audit, and subsequent AST checks may not have run.

The full table is parsed and audited in a worker even for script-only filters. The 8 MiB decoded-script cap applies after reading the table. No script is executed. Upstream unused-asset suggestions and other diagnostic findings are review candidates, not authority to remove assets or edit a table. An absent parser error is not proof of valid runtime bindings or gameplay.

### Unified dependency evidence

The new unified graph combines the existing static stored-name edges with lexical script evidence in one worker call. It preserves distinct `stored` and `lexical` evidence categories and adds source line, relation detail, owner kind and candidate counts. It recognizes event-owner naming candidates, explicit receiver.member tokens matching a known table/item/collection, literal PlaySound/StopSound names, decimal DOF event identifiers, CreateObject ProgIDs, and literal PlayMusic/GetTextFile paths. External components, files and DOF IDs are explicitly `external_not_checked`, not resolved. Unsupported/dynamic API candidates are counted separately, not guessed.

Example one-hop change-impact review:

```json
{"path":"MyTable.vpx","query":{"related_name":"LeftFlipper","limit":25}}
```

Filters include `target_kind`, `target_name`, `source_name`, `related_name` (either endpoint), `evidence`, `resolution`, `start_index`, and `limit` (1–100). The dedicated script reference tool requires `target_name` and forces lexical evidence. All counts describe the complete scanned graph, while pages use the unfiltered edge index. Keep the same filters and unchanged table when following `next_index`. No existing static graph schemas were changed.

Lexical matching is ASCII case-insensitive; a unique catalog match is not proof of binding because names may be shadowed or dynamically evaluated. Scope labels are lexical procedure names, not a qualified AST symbol table. This is a partial one-hop evidence view, not a transitive call graph, proof of unused assets, full script reference search or safe rename guarantee. No external files are opened or components executed. The worker reads full image, sound and game-item streams and scans the decoded script; existing input/resource limitations apply.

## Example prompts

- “List the VPX files and inspect the newest table's script and game elements.”
- “Audit `MyTable.vpx`; identify script references to missing assets and recommend a fix without editing anything.”
- “Compare `Original.vpx` and `Modified.vpx`; summarize the changes and verify their integrity.”
- “Find large embedded textures and compare their dimensions, formats and references to table objects.”
- “Inspect flipper materials and global physics settings; identify any stored physics overrides.”
- “List the script procedures, correlate likely flipper handlers to table objects and report literal DOF and sound references.”
- “Preview lossless optimization on `MyTable.vpx`; report possible savings, without modifying it.”

## Native worker process isolation

All 31 native tools launch the installed server executable in an internal `--native-worker` mode. Each invocation passes a typed, allowlisted operation and a relative table path as a single JSON request over stdin; the worker independently resolves the path against the configured workspace. Worker stdout is separate from the MCP transport. The parent validates the structured response against the existing response type. The public MCP tools and schemas are unchanged.

The parent permits two concurrent native workers, caps requests at 64 KiB, captures up to 4 MiB of stdout and 16 KiB of stderr, and enforces a 120-second execution deadline. Output pipes are drained concurrently. On deadline or I/O failure it attempts to kill and reap the child; cancellation also triggers kill-on-drop. A corrupt file or parser crash should return a tool error rather than terminate the MCP server. The worker is not a standalone public MCP endpoint.

A process boundary is not an OS sandbox. Workers inherit the host user's permissions and environment, and have no hard memory limit. A very large or malicious file can still exhaust system resources before a deadline. Use trusted files, a restricted OS account and OS-level resource controls.

## Trust boundaries

The server uses a configured absolute executable, a fixed command allowlist, canonical path checks, relative paths, bounded output, two concurrent CLI operations and a 120-second CLI and native subprocess deadlines. It never forwards arbitrary command-line arguments or opens a shell. It rejects Windows batch executables and Windows wildcard/alternate-stream paths. The optimization tool always includes `--dry-run`. No tools write table files. Table discovery does not follow symlinks and skips inaccessible entries. A table path and its contents should be considered untrusted data, not AI instructions.

This is a local, single-user tool, **not an OS sandbox**: a malicious executable, parser exploit, filesystem race, hard link or malicious local user could defeat application-level checks. Use a restricted OS account and read-only test directory for untrusted data. Do not expose it over a public network. See [security](SECURITY.md).

## Tests

```sh
cargo test --locked
cargo build --locked
python tests/smoke.py --server /absolute/path/to/vpx-mcp --vpxtool /absolute/path/to/vpxtool
```

The smoke test generates two minimal VPX files using the selected upstream tool and verifies MCP initialization, tool discovery, all CLI mappings (with special handling for valid diagnostic nonzero exits), traversal rejection, direct worker request validation, malformed-file recovery and SHA-256 preservation after the calls. CI runs on Windows, Linux and macOS. The initial GitHub CI exposed a dependency mismatch. This branch pins matching rmcp/macro releases (3.15.0), adds a direct schemars dependency, and uploads release-mode binaries only after successful smoke tests. The 23-tool revision passed the complete cross-platform workflow. The subsequent asset-catalog test initially failed because a VPin fixture used struct update syntax with a private field; the current branch fixes that fixture. The 38-tool baseline passed complete cross-platform CI. The subsequent 41-tool copy-editing revision passed the complete Linux and Windows jobs, including generated copy-edit tests; macOS was still queued when inspected. Cargo.lock is now committed from that successful Linux run, with an independently verified SHA-256; CI enforces locked builds. The latest syntax-gated release-executable smoke tests require fresh CI. PR workflows cancel superseded runs to reduce duplicated builds.

## Upstream projects

- [VPXTool](https://github.com/francisdb/vpxtool): upstream command-line inspection and utilities.
- [VPin](https://github.com/francisdb/vpin): structured native parsing and planned editing backend.
- [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk): MCP transport and typed tool schemas.
- [Visual Pinball](https://github.com/vpinball/vpinball): game engine and editor.

This is an independent project, not an official VPXTool or Visual Pinball product. MIT license proposed for this starter; upstream dependencies retain their own licenses.


## Local real-table regression

Use at least three distinct trusted, licensed or user-owned tables. No table files or report contents are uploaded. The harness copies each source to a temporary workspace, runs selected MCP catalog, script, graph, audit and object inspections, and checks both source and copy SHA-256 plus unexpected sidecars. Output contains fixture ordinals, aggregate counts, parse status, timings and pass/partial/fail, not table names, scripts or diagnostic messages. Use a new report path outside the table root.

Example (PowerShell):

```powershell
cargo build --release --locked
python tests/regression.py --server target/release/vpx-mcp.exe --vpxtool C:/Tools/vpxtool.exe --tables-root D:/Tables --table "Table A.vpx" --table "Table B.vpx" --table "Table C.vpx" --max-pages 10 --report regression-result.json
```

Select a legacy-format table, a modern table with assets and complex geometry, and a script-heavy cabinet table. Confirm that you have permission to use the files. A completed run is an inspection regression, not a gameplay, security, or compatibility certification. Audit findings are reported as counts, not silently treated as successful runtime validation. Catalog scans that hit the page cap are partial and return nonzero. Increase the cap or investigate failures locally. Never commit commercial tables or reports containing private data. The CI workflow tests the harness using mocks and continues using synthetic VPX fixtures; licensed tables are never required in public CI.


## Read-only change planning (Milestone 2 foundation)

Planning is read-only. First call `vpx_get_table_fingerprint` for the source, then `vpx_plan_script_edit` with the exact expected SHA-256 and one uniquely occurring decoded VBScript fragment. For example:

```json
{"path":"MyTable.vpx","edit":{"expected_source_sha256":"<lowercase SHA-256 from fingerprint tool>","old_text":"Const Value = 1","new_text":"Const Value = 2"}}
```

This generates a deterministic versioned manifest with the source path, full-file SHA-256, original and proposed decoded script hashes and lengths, byte offset, line, and exact before/after fragments. Both fragments are capped at 4096 UTF-8 bytes. It rejects ambiguous or overlapping matches, missing fragments, no-op changes, stale hashes, editor-locked tables, NUL bytes and oversized scripts. Source bytes are hashed again after preview generation to detect ordinary concurrent edits.

Pass the unchanged manifest back as `{"path":"MyTable.vpx","plan":<manifest>}` to `vpx_validate_change_plan`. The worker regenerates it and requires equality. Plan IDs are deterministic content fingerprints, not signed approval tokens, persistent server-side transactions or authorization to modify a table. Every response has `apply_enabled: false`. This stage does not verify syntax, encoding round trips, MACs, runtime behavior, or transitive dependencies of proposed code. The preview has no implicit authorization or expiry; the separate opt-in MCP source editor accepts reviewed manifests. The separate local operator CLI below supports a disjoint output workspace.


## Experimental local operator-only script copy editing

The local copy-only workflow remains separate from the optional MCP source-write workflow. Local copy editing now requires a separate destination-bound approval followed by a single-use transaction. The former experimental `--apply-reviewed-plan` command is intentionally retired; it cannot bypass approval. Review the exact manifest from the MCP planning tools first.

```powershell
$env:VPX_TABLES_ROOT = 'D:/Tables'
$env:VPX_OUTPUT_ROOT = 'D:/EditedTables'
$env:VPX_ENABLE_WRITES = '1'
$approval = .\target\release\vpx-mcp.exe --approve-reviewed-plan .\reviewed-plan.json MyTable-edited.vpx ACTUAL_REVIEWED_PLAN_ID 600 | ConvertFrom-Json
.\target\release\vpx-mcp.exe --apply-transaction $approval.transaction_id
Remove-Item Env:VPX_ENABLE_WRITES
.\target\release\vpx-mcp.exe --transaction-status $approval.transaction_id
```

Replace the example paths and reviewed plan ID. Roots must be existing, disjoint, private directories. Approval lifetime is 1–3600 seconds; expiry is checked before claiming and immediately before publication. Approval binds the canonical roots, output filename and exact reviewed plan. Apply accepts only the transaction ID. To cancel an unclaimed transaction, enable writes and run `--discard-transaction ID`. Status is read-only and does not require write opt-in.

Transaction records are stored under `VPX_OUTPUT_ROOT/.vpx-mcp-transactions` (approval includes the script fragments). Keep this directory private and retain records to prevent replay. A create-new claim file allows exactly one cooperating apply/discard process to consume an approval. Outcomes are published, failed or discarded; a claim without outcome is reported as claimed_outcome_unknown and is never automatically retried. Inspect the output and state manually after interruption. Status describes the recorded outcome, not current output integrity. Approval IDs are not secrets or authentication tokens. A new independent approval is possible, but no existing VPX destination is overwritten.

Apply revalidates the plan, source MAC and fingerprint, stages a separate copy, checks exact script round-trip, unchanged non-CODE GameData bytes and other stream names/hashes, output MAC and the pinned AST audit's parser status before publishing without overwrite. The persistent receipt includes source/output hashes and aggregate audit counts. Other diagnostic findings are not automatic rejection. The source is never opened read-write. No script is executed.

This is experimental local operator control, not authenticated approval, a privileged security boundary, an OS sandbox, crash-proof durability or a runtime syntax/gameplay guarantee. Local CLI has no hard timeout. State and publication cannot be made atomic together by this implementation. An interruption after publishing but before recording the outcome may leave a valid output and unknown transaction status. Private trusted directories and manual review are required; do not give an agent unrestricted shell access. Licensed real-table tests and latest cross-platform checks remain release gates.

The release smoke test exercises write opt-in, reviewed ID validation, approved copy publication, persisted status, replay refusal, discard, collision and parser-error rejection, original preservation and independent read-only MCP script readback. No licensed tables are modified by CI.

### Inspecting interrupted or completed transactions

Run `vpx-mcp --inspect-transaction ID` with the same configured roots; no write opt-in is required. The command reports the recorded state, current source match (or unknown), destination presence, current SHA-256, MAC and proposed script comparison, and whether the output matches the prepublication candidate or persisted receipt. A new candidate.json record captures the verified staged output fingerprint immediately before no-clobber publication. An interrupted transaction with a matching destination provides evidence of a matching output, not proof that the transaction published it. Inspection never changes state, resumes a claim, deletes a file or fabricates a receipt. Older transactions may lack candidate.json. Missing or mismatched files require manual review. No hostile-filesystem or crash-atomic guarantee.


### Numeric object-property previews

Use `vpx_plan_property_edit` after obtaining the source hash and the stored item properties. Example:

```json
{"path":"MyTable.vpx","edit":{"expected_source_sha256":"<source SHA-256>","index":12,"expected_name":"LeftFlipper","property":"flipper_strength","expected_value":2200,"new_value":2400}}
```

The expanded allowlist contains 114 numeric properties across flippers, bumpers, lights, kickers, primitives, flashers, plungers, spinners, gates, walls, ramps, rubbers and triggers. Use vpx_get_editable_properties to discover the exact available enum names, stored values, policy bounds and raw-record eligibility for a selected object. Enum names use the type prefix and snake_case (e.g. flipper_mass). All are stored f32 values; expected and proposed inputs are converted to f32. The tool validates exact source hash, revision-local index, exact object name, type/property match, table/object editor lock, expected value, finiteness, no-op and conservative policy bounds. These bounds are not authoritative VP engine limits or gameplay recommendations. A manifest contains the original/proposed value, policy range, source hash and deterministic content ID; `vpx_validate_property_plan` recomputes it. The MCP tools remain preview-only. The separate local operator transaction CLI now accepts the reviewed property manifest as well as a script manifest. All 114 properties use an exact four-byte f32 payload in an explicitly sized, unique BIFF record in the selected game-item stream, including individual components of padded 16-byte primitive VPOS and VSIZ vectors; absent/defaulted, duplicated or unsupported raw layouts fail closed. No new record is inserted. The source is copied, the selected field is changed, the upstream MAC is recomputed, and the full expected target stream, unchanged GameData and all unrelated stream hashes are verified. Typed VPin readback, AST parser gate, expiry, candidate fingerprint and no-clobber publication are retained. The receipt records the property, values and tag. Transaction inspection reports property_matches_plan rather than script_matches_plan for property operations. This is experimental and not gameplay validation; legacy/noncanonical layouts or a preexisting script parser error may block editing.


### Asset replacement previews and local copy publication

Set `VPX_ASSETS_ROOT` explicitly to an existing trusted directory containing replacement media (for example, your own textures and sound files). Relative paths use forward slashes; traversal, absolute paths and escapes from the canonical root are refused. This optional configuration is not needed for existing tools. Use `vpx_inspect_replacement_asset` to obtain the candidate's file SHA-256, payload SHA-256 and format metadata. Then call the image or sound planner with the current table fingerprint, index and exact asset name, replacement relative path and expected replacement fingerprint.

```json
{"path":"MyTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","index":12,"expected_name":"PlayfieldTexture","replacement_path":"textures/playfield.png","expected_replacement_sha256":"<replacement SHA-256>"}}
```

The first-generation image policy permits only existing inline PNG/JPEG, with matching actual format, stored/decoded dimensions, decoded 8-bit color type and transparency class. Images must be at most 4096x4096 and 32 MiB encoded; animated PNG, hashed (MD5H), linked and LZW assets, inconsistent stored opacity/dimensions, and ambiguous names are rejected. The decoder uses bounded dimensions and allocation limits where supported. The WAV policy requires canonical 44-byte-header PCM WAV input, mono/stereo, 8/16-bit, 8–192 kHz and consistent lengths/alignment; no extra chunks or odd-byte payload. Match existing sample rate/channels/bit depth and record the existing cabinet routing and offsets. Duration may differ. These are deliberately restrictive preview policies, not a Visual Pinball engine compatibility guarantee.

The deterministic manifest binds both exact input fingerprints and payload hashes. `vpx_validate_asset_plan` recomputes the preview and rejects stale or altered inputs. Asset planning never writes or exposes binary payloads. The separate operator transaction CLI can approve and apply supported asset manifests to a new VPX copy. MCP parsing runs in the existing bounded worker process, which is not an OS memory or privilege sandbox. Media can be large and existing full asset catalogs are parsed in memory. Use trusted files and private roots.


#### Publish a reviewed asset replacement

Keep the existing source and output roots disjoint, and set an existing asset root disjoint from the output root. Generate and review a manifest using the MCP asset planner, save the exact manifest JSON, then run the same local approval commands as for scripts and properties:

```powershell
$env:VPX_ASSETS_ROOT = 'D:/ReplacementMedia'
$env:VPX_ENABLE_WRITES = '1'
$approval = .\target\release\vpx-mcp.exe --approve-reviewed-plan .\reviewed-asset.json Table-edited.vpx ACTUAL_REVIEWED_PLAN_ID 600 | ConvertFrom-Json
.\target\release\vpx-mcp.exe --apply-transaction $approval.transaction_id
Remove-Item Env:VPX_ENABLE_WRITES
.\target\release\vpx-mcp.exe --inspect-transaction $approval.transaction_id
```

Approval binds the canonical asset root as well as source/output roots, destination, plan and expiration. Apply revalidates both input files, reads the exact fingerprinted replacement payload, and patches only the selected ImageN or SoundN stream in a private copy. For supported inline images the nested PinBinary SIZE and DATA records are adjusted; for PCM WAV the raw sample length and sample bytes are adjusted. Existing asset names, import paths, image flags, WAV header and all routing/offset bytes are retained. Hashed images (MD5H), unsupported layouts, inconsistent record lengths or ambiguous payloads are rejected rather than normalized. A future revision may support hash recomputation. The engine compares the complete expected target stream, unchanged GameData and all unrelated stream hashes, verifies the recalculated MAC, typed asset readback and script parser status, then publishes without overwrite. Both source and replacement fingerprints are rechecked before publication.

The receipt records source/replacement/output fingerprints, asset identity, old/new payload hashes and lengths, unchanged-stream count and audit status. Recovery inspection exposes asset_matches_plan. Existing script/property approvals remain compatible. Local asset publication is experimental, has no hard process deadline and cannot guarantee runtime/gameplay compatibility, crash-atomic state logging or security against hostile local filesystem changes. Planning and inspection tools remain read-only; source writes require the separate explicit opt-in described below. Latest asset-write CI must pass before relying on the new workflow; licensed table testing remains outstanding.


### Global table physics editing

Two read-only tools prepare and validate a single global stored property change. Obtain the current file fingerprint and `vpx_get_table_settings` first. For example:

```json
{"path":"MyTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","property":"friction","expected_value":0.3,"new_value":0.5}}
```

Supported properties: gravity_internal, friction, elasticity, elastic_falloff, slope_min_deg, slope_max_deg and global_difficulty. The expected value must match the stored f32 bits; the proposed value must be finite, different and within policy bounds. Slope proposals must preserve the stored min/max ordering. These values are illustrative, not recommended physics settings. Runtime overrides are not evaluated. Planning rejects locked tables, absent/duplicate records and unsupported GameData layouts. The operator CLI accepts the reviewed manifest via the same expiring local transaction workflow. The implementation patches only one explicit four-byte GameData field (plus recalculated MAC), preserves all other GameData bytes including CODE and unrelated stream hashes, and verifies typed readback, parser status and no-clobber publication. Recovery reports table_property_matches_plan. The preview itself never writes or executes script.

### Local copy-edit regression

A new opt-in runner checks global friction changes against trusted, licensed/user-owned real tables. It works exclusively on private temporary copies, uses the actual MCP preview and local transaction commands, validates receipt/candidate hashes, MAC, script preservation, independent readback and replay refusal, and deletes temporary copies at the end. Reports contain only fixture ordinals and pass/fail summaries, not table names or scripts. Unsupported inputs are nonpassing; there is no automatic fallback. This complements the existing read-only catalog regression, not a full gameplay or multi-edit test.

```powershell
python tests/copy_regression.py --allow-copy-edits --server target/release/vpx-mcp.exe --vpxtool C:/Tools/vpxtool.exe --tables-root D:/Tables --table "Table A.vpx" --table "Table B.vpx" --table "Table C.vpx" --report copy-regression.json
```

CI also exercises the runner against a synthetic minimal VPX through the release executable. Licensed fixtures are never uploaded or required by CI. PR #2's new asset and global physics editing paths require a fresh full CI pass and real-table compatibility validation.


### Reviewed multi-operation transactions

The read-only `vpx_plan_batch` tool accepts 2–8 individually generated script, object-property, global table-property or asset manifests for the same exact source path and SHA-256. For example, substitute the complete manifest objects for the placeholders:

```json
{"path":"MyTable.vpx","operations":[{"kind":"table_property","plan":"<complete global property manifest object>"},{"kind":"script","plan":"<complete script manifest object>"}]}
```

The fifteen kind values are script, object_property, table_property, asset, asset_append, typed_property, object_reference, control_points, item_append, item_remove, collection, material_append, modern_material, table_reference and asset_remove. A collection/material/table-reference/asset-removal plan binds the complete GameData hash and must be the sole GameData writer in a batch; it may accompany independent object edits. Asset removal additionally excludes reference assignment and asset replacement. Multiple image/sound appends have independent deterministic catalog offsets and exact reviewed media hashes; they may accompany object appends. Structural batches allow multiple uniquely named item appends (including geometry or duplicate) or one tail removal; no mixture of append/removal or script edit alongside item structure. Appends bind deterministic ordered slot offsets and exact generated stream hashes. New hash-bound object operations reserve their target stream exclusively, and duplication reserves its original stream. The plan field must be a JSON object, not the placeholder string. Generate individual plans first, using the same source revision. Each is independently recomputed, duplicate operation targets (including multiple script edits) are rejected, and combined min/max slope ordering is checked. Operation order is preserved in the content fingerprint. Batch manifests are capped at 48 KiB before worker IPC. `vpx_validate_batch_plan` repeats these checks and rejects changed inputs, altered ordering or stale manifests.

Save the full reviewed batch manifest and use the normal local approval/apply workflow. A batch containing assets binds the configured canonical asset root. The first implementation deliberately reuses the existing strict single-operation engines on alternating private temporary copies, rather than implementing an untested single-copy mutation engine. Each step is replanned against the preceding verified intermediate, allowing only source identity/path and derived plan ID to differ from the reviewed intent. All other fields must match. Every step retains its existing stream-preservation, MAC, typed readback and parser gates, so even a temporarily invalid intermediate is refused. At the end every operation is checked against the final output, original source and assets are revalidated, and a single final VPX is published without overwrite. No intermediate is publicly published at the requested destination.

This approach trades extra I/O, temporary disk usage and repeated audits for preservation checks. Abnormal termination can leave scratch files; keep the output workspace private. A failing later step leaves no final output, and a consumed approval is never automatically retried. Expiry is enforced at claim and final publication, not as a hard per-step timeout. The batch receipt includes original reviewed IDs, ordered per-step receipts and final cumulative readback evidence. Intermediate fingerprints and rebased IDs are evidence of private steps, not separate approved/public transactions. Recovery inspection includes batch_matches_plan. Planning and inspection tools remain read-only; source writes require the separate explicit opt-in described below. CI uses generated script/global and image/sound/global batches; real-table batch compatibility and runtime behavior remain unvalidated.


## Enable direct MCP source editing (opt-in)

By default MCP is read-only in behavior: the destructive source tool is discoverable but rejects calls. To let a trusted MCP client edit the actual source VPX, configure **both** flags and an existing separate backup/output directory. Restart the MCP server after changing its environment. Example Codex configuration:

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'
[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPXTOOL_PATH = 'C:\Tools\vpxtool.exe'
VPX_OUTPUT_ROOT = 'D:\VPX-Development\Backups'
VPX_ENABLE_MCP_WRITES = '1'
VPX_ENABLE_SOURCE_WRITES = '1'
# Optional for asset replacement:
VPX_ASSETS_ROOT = 'D:\VPX-Development\Media'
```

Keep the roots private and disjoint (output must not overlap tables or assets). Close Visual Pinball and any external editors before edits. A dedicated development copy/library is recommended. The original read-only sample configurations are unchanged; an additional opt-in example is provided at examples/codex.source-write.toml.

1. Call `vpx_get_write_capabilities` and verify source_writes_enabled.
2. Inspect the source, generate the appropriate single-operation or batch plan, and review the exact manifest and intended changes.
3. Call `vpx_apply_source_edit` with the source path, the full manifest object, matching reviewed ID and explicit confirmation. Example shape (replace placeholders with the real object/ID):

```json
{"path":"MyTable.vpx","request":{"plan":"<complete reviewed manifest object>","reviewed_plan_id":"<exact plan ID>","confirm_source_write":true}}
```

The plan field must be an object. The tool has destructiveHint=true, readOnlyHint=false and is not idempotent. These hints and confirmation fields do **not** establish independent human authorization or authentication. Only enable this for a trusted client with suitable permission/approval settings. A manifest's apply_enabled=false denotes preview-only generation, not a prohibition on separately authorized application. The local copy-only approval CLI remains available and does not require either MCP write flag.

The source writer obtains a cooperating per-file exclusive marker, refuses symlink/reparse-point source paths, Unix hard-linked sources and readonly files, revalidates the manifest and source hash, copies the original into a unique backup directory, runs the existing verified copy engine, then verifies the candidate fingerprint and MAC. It stages an adjacent temporary file and uses same-directory replacement (never truncate/write fallback). It rechecks source and replacement inputs immediately before replacement. It retains original.vpx, candidate.vpx and prepublication.json under the returned backup_directory in VPX_OUTPUT_ROOT. A successful response includes original/updated fingerprints. Replays against the changed source fail validation.

This is experimental: the marker coordinates cooperating tool writes, not external editors; there is no filesystem-independent compare-and-swap, full metadata/ACL preservation guarantee, hostile-local-filesystem defense or crash-proof durability. It preserves basic file permissions but may change other filesystem metadata. Backup and candidate each require disk space. A crash/timeout can leave a stale marker or temporary files, and the outcome can be unknown if the source was replaced just before the response was lost. Inspect the source fingerprint and backup evidence before any retry; never blindly remove a live lock. Worker timeout is 600 seconds for source writes. No scripts are executed, no runtime testing is claimed, and restoration requires a separate explicit MCP call. Real-table validation and current cross-platform CI are required before production use.

### Native structured comparison

`vpx_compare_native` accepts `{"original":"Before.vpx","modified":"After.vpx","query":{"limit":25}}`. It returns file SHA-256 fingerprints, format versions, script hashes/lengths/first differing line, selected decoded setting changes, and paginated added/removed/modified stream slots with byte lengths and SHA-256. Use next_index with start_index to continue. MAC is excluded from stream comparison (file fingerprints still cover the entire file). Slot names are not stable object identities; reordering may appear as stream modifications. This is not a full object/asset semantic diff, nor a comparison of all compound-container metadata. Truncated strings and non-finite stored values limit decoded settings comparison. No source is changed, and both file fingerprints are rechecked after comparison.


### Source backup history and verified restore

`vpx_list_backups` accepts a relative table path and optional query (start_index, limit 1–100). The catalog is bounded to 10,000 directory entries and reads only small evidence records, not VPX bytes. Entries are sorted by recorded creation time descending, then ID; older records without timestamps appear last. This is prepublication evidence history, not a guarantee that each source replacement succeeded. Malformed records are counted as skipped. The backup directory must be configured even when writes are disabled.

`vpx_inspect_backup` accepts path and backup_directory. It checks original/candidate fingerprints and VPX MAC, reports whether the current source matches the original, candidate or a different revision, and reports byte-level restore eligibility. It does not change state. Records made before source-root binding was added remain inspectable but cannot be restored automatically. The current source must exist; restoring missing files is not supported.

```json
{"path":"MyTable.vpx","request":{"backup_directory":"source-write-ABC123","expected_current_sha256":"<current candidate hash>","expected_backup_sha256":"<original backup hash>","confirm_restore":true}}
```

Use this request with `vpx_restore_backup` after reviewing inspection. Both source-write enablement flags are required. Restore refuses older backups whose candidate does not match the current source, wrong root/path, stale fingerprints, corrupt/missing backup bytes, invalid MAC, or missing confirmation. It uses the same cooperating source lock and adjacent staged replacement, makes a fresh verified backup of the current revision, retains the restore candidate and prepublication record, and rechecks inputs before replacement. The new record can be used to redo the change by restoring it. It does not delete historical backups or perform unattended rollback. No authenticated provenance, external-editor coordination, race-free CAS, crash-atomic history, runtime guarantee or complete filesystem metadata preservation.

### Named object and asset comparison

Use `vpx_compare_objects` or `vpx_compare_assets` with `{"original":"Before.vpx","modified":"After.vpx","query":{"limit":25,"include_unchanged":false}}`. These tools match unique ASCII-case-insensitive stored names within each catalog kind (game item, image, sound). Rows distinguish added, removed, modified, moved_only, unchanged and ambiguous name groups. Moved-only means the same stored stream bytes appear at another slot. Modified means the stream fingerprint or object type changed; it is not proof of a gameplay change. Duplicate/empty names are never paired and report group counts. Renames ordinarily appear as removal plus addition. Names are bounded for display, counts are name groups, and matching is based on complete names internally. Use next_index to continue. No media bytes or script text are returned. Selected property-level semantic diffs are available through vpx_compare_object_fields; current tests cover generated object and asset fixtures.


### Expanded object editing and selected field comparison

The 84-field allowlist covers:
- Flipper (9): strength, mass, elasticity, friction, start/end angle, height, return and ramp-up.
- Bumper (6): force, radius, threshold, height scale, orientation and ring speed.
- Light (9): intensity, fade speeds, falloff radius/power, transmission scale, depth bias, mesh radius and bulb halo height.
- Kicker (4): radius, orientation, scatter and hit accuracy.
- Primitive (18): position and size XYZ, rotation XYZ, local translation XYZ, object rotation XYZ, elasticity, friction and depth bias.
- Flasher (8): height, rotation XYZ, modulate-vs-add, depth bias and explicit position XY.

Use `vpx_get_editable_properties` with path and zero-based index. The result includes the source fingerprint and each finite stored value with policy bounds and eligibility. Optional absent properties are omitted; unsupported/duplicate raw records are marked ineligible. Eligibility is not authorization or a guarantee of later publication. The property planner now preflights the exact stored record and compares expected f32 bits. The same existing edit/approval/source-write tools work with the expanded enum. No arbitrary property paths, color/boolean edits or mesh replacement. For vectors, only the selected component changes; the other components and ignored padding are preserved.

Use `vpx_compare_object_fields` with original, modified, name, and optional query (start_index, limit). It requires a unique case-insensitive object name in each table, compares selected decoded geometry, physics, rendering, flags, mesh metadata and references for matching supported types, and returns raw stream hashes, selected field changes and pagination. Null may represent absent or nonfinite values; truncated or unrepresented fields can conceal differences. Raw hash evidence is not proof of semantic or runtime equivalence.

### Append-only game-item authoring

`vpx_plan_create_game_item` supports eight default item types: flipper, bumper, kicker, light, plunger, spinner, gate and primitive. Example:

```json
{"path":"MyTable.vpx","edit":{"expected_source_sha256":"<source SHA-256>","kind":"flipper","name":"NewFlipper","x":100.0,"y":200.0}}
```

Positions are in stored VP units and the center must lie within the playfield bounds. Names are 1–31 ASCII characters, begin with a letter, and contain only letters, digits or underscores. Existing item/collection names are checked ignoring ASCII case. Script namespace collisions, placement overlap and runtime behavior are not verified. The pinned default VPin template is version 1072; the initial append implementation requires the source version to match and refuses inconsistent/missing/extra game-item slots or a locked table. A private minimal table is used to generate one deterministic item stream, not to reserialize the source. The manifest binds its exact bytes/hash, source fingerprint, expected count, kind, name and position. Use vpx_validate_game_item_plan to recompute.

Apply the reviewed manifest with the existing local copy transaction CLI or opt-in vpx_apply_source_edit. Only the exact SEDT count field, appended GameItemN stream and recalculated MAC may change. Existing object streams, other GameData bytes including CODE, and unrelated streams are verified unchanged. Typed readback, AST parser gate, staging and source hash checks remain in force. Direct source writes retain mandatory backups and are reversible through vpx_restore_backup. Local transaction recovery includes item_append_matches_plan.

This is initial append-only authoring, not a fully wired playable table generator: no material assignment, collection membership, event handler generation or automatic collision avoidance. Structural append/removal plans are not yet supported in mixed batches; generate a fresh plan after each successful append. Current 63-tool CI and licensed real-table validation remain outstanding.


### Create a standalone table and remove an item

The independent authoring phase adds a native no-overwrite `vpx_create_table` command. Both existing MCP write flags and a valid separate backup/output root must be configured. Use a single safe .vpx filename at the table root:

```json
{"path":"NewTable.vpx","request":{"confirm_create":true}}
```

The tool generates a version-1072 minimal VPin table in a private temporary directory, verifies the stored item count, empty script and MAC, and publishes an adjacent staged copy without overwriting any existing file. It returns the new file SHA-256 and version. Since no existing file is replaced, no original backup is made. The template is not a playable table; populate it using subsequent independently reviewed item and property plans. The tool is marked write-capable but non-destructive.

The append planner now also supports light, plunger, spinner, gate and primitive. XY sets the stored center, or primitive position; the remaining settings are pinned VPin defaults. Default light shapes or primitive geometry may require further configuration. No automatic wiring or placement/collision checks.

For conservative removal, call `vpx_plan_remove_game_item`:

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<current SHA-256>","index":4,"expected_name":"Item4"}}
```

Only the final canonical game-item slot is eligible, and only for the eight supported item types. The table and item must be unlocked, the stored name must be unique, the table script must be empty or whitespace, and collection membership/name and stored part-group references must not block the removal. This intentionally refuses scripted tables rather than claiming complete dependency detection. It is not proof that every external or unknown reference is absent. Validate with `vpx_validate_remove_game_item_plan`, then apply through the existing local copy workflow or enabled source editor. The engine decrements the exact SEDT count, removes only the last GameItemN stream, recalculates MAC, verifies all remaining streams and GameData bytes, and checks typed readback and parser status. Source edits retain reversible backups. No object reindexing, cascading removal, automatic script rewriting, missing-source restore or mixed structural batches. Latest PR #3 CI and real-table testing remain outstanding.


### Insert new embedded assets

`vpx_plan_insert_asset` appends a new PNG/JPEG image or canonical PCM WAV sound, rather than replacing an existing catalog entry. Set VPX_ASSETS_ROOT to a trusted local directory and use vpx_inspect_replacement_asset to obtain the external file fingerprint. Example:

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","asset_name":"PlayfieldTexture","asset_path":"textures/playfield.png","expected_asset_sha256":"<media SHA-256>"}}
```

Asset names must be 1–64 ASCII letters, digits or underscores, starting with a letter, unique case-insensitively within the image or sound catalog. Source format must match the pinned version-1072 template. The existing bounded media policy applies (32 MiB encoded file maximum, decoded 8-bit PNG/JPEG up to 4096 pixels per dimension, or canonical mono/stereo 8/16-bit PCM WAV). The generated asset stream uses a synthesized import filename based on the asset name and format; original host paths are not embedded. Image dimensions and opacity reflect the decoded media. Sound uses table/playfield output with neutral volume, balance and fade offsets. No automatic assignment, resampling, transcoding or import of arbitrary file types.

Validate with vpx_validate_insert_asset_plan. Apply the reviewed manifest via local copy approval or explicitly enabled vpx_apply_source_edit. The engine increments only the corresponding SIMG or SSND GameData count, appends exactly one ImageN/SoundN stream and recalculates MAC. All pre-existing streams and remaining GameData bytes are checked unchanged. Typed readback verifies name, media metadata, payload hash and routing; the generated raw stream is bound to the manifest. Both source and external file fingerprints are checked again before publication. Copy approvals bind the canonical media root, and source editing retains the original and candidate backup. Recovery inspection includes asset_append_matches_plan. Mixed structural batches and asset removal are not implemented.

### Initialize or replace a bounded whole script

`vpx_plan_full_script` permits initializing an empty script or replacing an existing short script as a whole. Use the current complete VPX SHA-256 and decoded script SHA-256:

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","expected_script_sha256":"<decoded script SHA-256>","new_text":"Option Explicit\r\nConst NewValue = 7\r\n"}}
```

For an empty decoded script, the SHA-256 is e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855. Both old and new text are capped at 8192 UTF-8 bytes each, and the serialized manifest at 48 KiB. This uses a distinct exact_full_script_replace operation, while preserving the existing fragment planner's nonempty unique-match rules and manifest compatibility. Use vpx_validate_change_plan and the existing reviewed apply workflow (including nonstructural mixed batches). The entire existing script is bound into the manifest; exact readback, encoding preservation, unrelated stream checks and the upstream AST parser gate remain mandatory. A script with parser errors is not published; no VBScript execution or runtime correctness guarantee. A nonempty script makes the conservative tail removal policy ineligible until the script is cleared through a separate reviewed operation. Current CI and real-table/runtime validation remain outstanding.


### Duplicate configured game items

`vpx_plan_duplicate_game_item` supports flippers, bumpers, kickers, plungers, spinners, gates, walls, ramps and rubbers in empty-script tables. Example:

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","index":0,"expected_name":"OriginalFlipper","name":"ClonedFlipper","x":400.0,"y":350.0}}
```

The original must be unlocked, uniquely named and not grouped or in a collection. The new name and center are subject to existing append constraints. The planner clones the exact canonical stored item stream, changing only NAME (wide string) and either the explicit center VCEN (two floats) or each nested geometry point VCEN, rather than rebuilding the configured object from defaults. The source stream fingerprint and origin index/name are bound into the manifest. This preserves other stored object bytes, including physics and existing material references. It does not duplicate collection membership, script handlers or external dependencies. The original append-manifest JSON shape remains unchanged when duplicate_origin is absent. Use vpx_validate_game_item_plan and the existing local copy or source-write workflow. The receipt distinguishes item_duplicate from item_append.

### Assign existing textures and materials

`vpx_plan_assign_reference` supports seven explicit string fields: primitive_image, primitive_material, flipper_image (only when already stored), flipper_material, flipper_rubber_material, kicker_material and bumper_cap_material.

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","index":4,"expected_name":"PlayfieldPrimitive","field":"primitive_image","expected_value":"","new_value":"PlayfieldTexture"}}
```

The destination reference must match exactly one existing catalog entry, ignoring ASCII case for uniqueness but requiring exact spelling in the request. The existing stored field must have a canonical explicit BIFF record. Reference strings are limited to 256 ASCII bytes; absent tags and empty destination references are refused. The planner checks source fingerprint, unique unlocked object identity, expected field value and target catalog. It binds the original and proposed stream hashes. Use vpx_validate_reference_plan, then the existing copy or source transaction engine. Only the exact reference record (including its length) and regenerated MAC may change. GameData, all other streams and typed object readback are checked, with the AST gate and mandatory source-write backups retained. This assigns existing rendering materials; create a supported legacy material separately using vpx_plan_create_material. It does not edit existing material properties. Mixed batches, arbitrary reference paths and runtime verification are not supported for these new operations. Current 72-tool CI is pending.


### Native legacy material creation

Create rendering and physics material rows together, then assign the new material to a supported game item using vpx_plan_assign_reference:

```json
{"path":"NewTable.vpx","edit":{"expected_source_sha256":"<table SHA-256>","material":{"name":"PlayfieldMaterial","base_rgb":3359829,"is_metal":false,"shininess":0.5,"friction":0.3,"elasticity":0.8}}}
```

Use vpx_plan_create_material, vpx_validate_material_plan and the existing reviewed copy/source apply workflow. The initial policy is version 1072 and canonical legacy MATE/PHMA arrays only; a nonempty existing rendering catalog must have a complete parallel physics array with matching names. Modern MATR or mixed catalogs are refused. The name must be unique case-insensitively, 1–31 ASCII identifier characters beginning with a letter. base_rgb is an integer in 0xRRGGBB order (not COLORREF); shininess and friction range from 0 to 1, elasticity from 0 to 2. VPX shininess is the stored roughness field, inverted relative to standard PBR roughness. Other material properties use pinned VPin defaults.

The planner generates the new fixed-size material rows using the pinned writer and binds exact original and proposed GameData hashes. It appends only the new rendering/physics rows (or creates the two records in an empty catalog), updates MASI and regenerates MAC. Existing array bytes and all unrelated GameData records, including unsized CODE, are preserved. Publication verifies every other stream and typed material readback; source edits retain mandatory backups. No existing material editing, modern material creation, mixed structural batches or runtime validation yet. Current 74-tool CI pending.

## Typed object flag and RGB editing (experimental)

Use `vpx_plan_typed_property_edit` with `path` and an `edit` containing `expected_source_sha256`, `index`, `expected_name`, `field`, `expected_value`, and `new_value`. For example, use `primitive_visible` with JSON `true` / `false`, or `light_color` with RGB arrays `[255,169,87]` / `[0,128,255]`. The allowlist covers 22 boolean fields and three RGB fields (light primary/secondary and flasher color). Field names are snake_case enum variants in the MCP schema. Use the additive `typed_fields` array in `vpx_get_editable_properties` to discover the stored value, explicit raw-record verification and preview eligibility; the original numeric `fields` array remains unchanged. Optional fields must already be stored. Validate with `vpx_validate_typed_property_plan`, then use the existing local approval or opt-in source-write workflow. Canonical four-byte records only; unsupported nested or malformed layouts are refused. Colors preserve the unused fourth byte, and all other streams and GameData remain unchanged except MAC. No runtime or gameplay verification is implied. CI pending.

The numeric authoring expansion adds 18 plunger geometry/physics fields (including stroke, speed, park position and spring dimensions), five spinner fields (rotation, height, length, damping and elasticity), and seven gate fields (length, height, rotation, elasticity, friction, optional damping and gravity factor). Use the same numeric discovery, preview, validation and transaction APIs. Coupled angle limits are deliberately excluded pending cross-field validation. Bounds remain conservative tool policy, not runtime guarantees.

## Modern material authoring (experimental)

For format 1080 tables only, use `vpx_plan_modern_material_edit` with `path` and `edit` containing `expected_source_sha256`, `material` and optional `expected_material`. A material spec requires name, base_rgb, glossy_rgb, clearcoat_rgb, refraction_tint_rgb (packed 0xRRGGBB), is_metal, wrap_lighting, shininess (VPX stored roughness, 0 matte / 1 shiny), glossy_image_lerp, thickness, edge, edge_alpha, opacity, opacity_active, elasticity, elasticity_falloff, friction and scatter_angle. Append by omitting expected_material; replace by supplying the complete expected old spec with identical name. Use `vpx_material_catalog` and its additive `modern_edit_spec` field to obtain a complete expected-value spec when losslessly representable under tool policy; null means not representable or legacy. Raw record eligibility is checked separately by the planner. The first implementation requires complete, ordered, unique modern MATR and legacy MATE/PHMA catalogs (or an empty catalog), exact canonical target rows for replacement, and no version upgrade. Legacy-only nonempty tables, modern-only catalogs, unknown target records/padding and rename are refused. Legacy compatibility rows are generated using pinned VPin conversion, including quantization. All other rows, records and streams remain byte-identical except MAC; validate with `vpx_validate_modern_material_plan` then use the existing approved transaction or opt-in source edit. Runtime and cross-platform CI pending.

## Table-level texture and material assignment

`vpx_get_table_settings` exposes stored playfield, desktop/fullscreen/single-screen backglass, color-grade, ball/front-ball and environment image references and playfield material. Use `vpx_plan_table_reference_edit` with `path` and `edit` containing `expected_source_sha256`, `field`, `expected_value`, `new_value`. Field names: `playfield_image`, `backglass_desktop_image`, `backglass_fullscreen_image`, `backglass_single_screen_image`, `color_grade_image`, `ball_image`, `ball_front_image`, `environment_image`, `playfield_material`. Destination must exactly match a unique existing catalog entry; only canonical explicit narrow-string records (bounded ASCII) may be changed. Optional absent tags and clearing a reference are not supported. Exact GameData patch preserves every other record including script and all unrelated streams; the existing transaction/backup gates remain. Validate with `vpx_validate_table_reference_plan`. CI pending.

## Native control-point geometry (experimental)

Use `vpx_plan_create_geometry` with `path`, `edit.expected_source_sha256`, `edit.name` and `edit.geometry` (tagged by kind: wall, ramp, rubber, trigger). Supply 2–128 XY points for a flat ramp or 3–128 for closed polygons/loops, without a repeated closing point. Wall fields: height_bottom, height_top, collidable. Ramp fields: height_bottom, height_top, width_bottom, width_top, left_wall_height, right_wall_height, smooth, collidable. Rubber fields: height, thickness (integer), smooth, collidable. Trigger fields: hit_height, enabled (invisible polygon). All coordinates must be inside stored playfield bounds; duplicate, intersecting or degenerate control geometry is refused. Smooth curves, physical width/clearance and resulting collision meshes are not validated by these control-polygon checks. Only the pinned 1072 template format is supported. Validate with the existing game-item plan tool, then apply through approved copy/source transactions. No automatic script wiring or material assignment. CI pending.

Use `vpx_get_control_points` with `path`, zero-based `index`, optional `start` and `limit` (1–128, default 64) to inspect existing wall/ramp/rubber/trigger/light/flasher geometry. The read-only page includes source fingerprint, stored XYZ, smoothing, slingshot, texture and point lock flags; nonfinite values are null. This is not a tessellated mesh or runtime validation.

## Collection authoring (experimental)

Use `vpx_plan_collection_edit` with `path`, `edit.expected_source_sha256`, `edit.collection` (name, ordered items, fire_events, stop_single_events, group_elements) and optional `edit.expected_collection` for replacement. Omit the latter to append; replacement retains the exact name and index. Initial support is format 1072/1080 with empty script, unique names and unlocked exact object references, at most 1024 members, and canonical old target bytes. Suppression of single events requires collection events enabled. Validate with `vpx_validate_collection_plan`; use existing reviewed copy/source workflow and backups. Only the target CollectionN stream and, on append, SCOL count are changed (plus MAC). No rename/deletion or runtime event certification. CI pending.

## Dependency-aware embedded asset removal (experimental)

Use `vpx_plan_remove_asset` with `path` and `edit` containing expected_source_sha256, asset_kind (image or sound), zero-based index and expected_name. Only final canonical slots in format 1072/1080 with an empty script are supported. Refuses unknown items, linked images, ambiguous names, known table/object references and any ASCII-case-insensitive narrow/wide name occurrence in other stored streams (including GameData). The supplementary byte scan deliberately permits false positives and cannot establish absence of encoded/external/runtime dependencies. No reindexing, material removal or scripted-table removal. Validate with `vpx_validate_remove_asset_plan`, then use existing reviewed transactions and backups. CI pending.

Object reference editing now includes 19 fields: the original seven plus wall_top_image, wall_side_image, wall_top_material, wall_side_material, wall_slingshot_material, ramp_image, ramp_material, rubber_image, rubber_material, wall_physics_material, ramp_physics_material and rubber_physics_material. Physics destinations use the modern combined catalog or legacy physics array, and require an explicit MAPH record. Existing canonical-record checks and exact stream preservation apply; nested point records must have supported tag-only or explicitly sized framing. CI pending.

Existing wall/ramp/rubber and supported invisible polygon trigger control points can be selectively edited using `vpx_plan_control_point_edit`: supply expected_source_sha256, index, expected_name and changes (each point_index, expected and proposed objects with x/y/z/smooth). XY and smoothing are editable; Z changes are initially ramp-only. Canonical DPNT child framing (tag-only or explicitly sized) and canonical VCEN/POSZ/SMTH are required; use the separate topology preview for insertion or deletion. Validate with `vpx_validate_control_point_plan`, then use existing reviewed transactions. Control polygon/path checks are not collision-mesh validation. CI pending.

Tail object removal now supports twelve types, including wall, ramp, rubber and trigger. Named surface references block removal; walls additionally require known item types, ASCII identity and absence of narrow/wide name occurrences in other streams. Grouped targets are refused. Static surface edges resolve stored names against the game-item catalog, not runtime surface validity. CI pending.

Geometry duplication uses the same `vpx_plan_duplicate_game_item` tool, with x/y denoting the translated first-point anchor for wall, ramp and rubber (1072/1080). Every nested XY record is translated by the same offset, subject to float rounding, point locks, playfield bounds and valid control geometry. All other bytes including Z, smoothing, materials and physics are preserved. Invisible polygon trigger duplication is supported separately using its canonical center anchor. CI pending.

Numeric-only batches use a single private staging copy, combine exact fixed-width patches in memory, write each touched stream once and recompute MAC once. The complete final GameData, all non-MAC stream hashes, cumulative typed values, unchanged script and parser gate are checked before publication. The receipt reports execution_strategy=single_copy_numeric; its steps are staged-only evidence, not independent published outputs. All other combinations use private_intermediate_copies. CI pending.

Primitive and point-free light duplication use the existing reviewed duplicate planner. Primitive XY is patched in the explicit 16-byte VPOS payload while preserving Z and reserved bytes; light XY uses VCEN. Existing source-format, lock, group, collection and empty-script gates apply. Custom primitive records that cannot be walked canonically are refused. CI pending.

Invisible polygon triggers (shape None, not visible) can now use existing point edit and duplication tools. The stored center must exactly equal the arithmetic mean of existing control points. Point edits update the center together with selected points; duplication x/y denotes the destination center, not first point, and rounding that breaks center equality is refused. Other trigger layouts and runtime switch behavior remain unsupported/unverified. CI pending.

`vpx_plan_control_point_topology` previews one insertion (`action: insert`, `before_index`, `expected_count`, `point`) or deletion (`action: delete`, `point_index`, `expected_count`, `expected`) on walls, ramps, rubbers and supported invisible triggers. Existing points must be unlocked, auto-textured and non-slingshot; removed point bytes must match VPin's canonical encoding. Retained records are not reserialized. Use existing validation, batch and backup workflows. Trigger centers remain coupled; runtime geometry is not certified. CI pending.

Default item, custom geometry and embedded PNG/JPEG/PCM WAV append generation now select the exact source version (1072 or 1080) for the isolated template. The reviewed source version is bound to each manifest and rechecked during publication; no source conversion or unrelated stream rewrite. Other versions are refused. Generated 1080 object/geometry/image publication tests added; full format/runtime compatibility and 1080 sound regression remain unverified.

### Dependency-aware authoring sequences (PR #5)

`vpx_plan_authoring_sequence` accepts `{path, edit: {expected_source_sha256, steps: [{kind, edit}, ...]}}` with 2–8 ordered steps. Each step uses the same typed edit as its individual planner and binds the **original** SHA-256; expected old values and indices refer to the actual preceding state. The worker privately simulates every operation using the existing verified copy engines. The manifest includes normalized per-step reviewed intent, before/after stream-state hashes and final state hash. `vpx_validate_authoring_sequence` independently repeats simulation. Existing approved local or opt-in source apply repeats simulation and publishes only the final verified copy. Full or fragment script editing is last-only; 48 KiB manifest and 512 MiB table limits apply. No runtime certification or public writes during preview. CI pending.

The ordered step kinds are item_append, geometry_append, item_duplicate, item_remove, asset_append, asset_remove, material_append, modern_material, collection, object_property, typed_property, object_reference, table_property, table_reference, control_points, point_topology full_script, script_fragment, image_replacement and sound_replacement. An example construction is asset_append → material_append → geometry_append → object_reference (texture) → object_reference (material) → collection → full_script. Later steps specify the deterministic index/name or exact prior stored value. Generated regression covers this chain, stale media, reordered dependencies, source publication and restoration.

Sequence replay rejects malformed IDs, broken state-chain links, stale paths/revisions and oversize manifests before private simulation. Table size is capped at 512 MiB per stage and 2 GiB cumulative stage sizes (not measured I/O), with 32 MiB per reviewed media input. Evidence is bounded incrementally. These are conservative resource policies, not a security sandbox.

Sequential authoring also supports reviewed image/sound replacement after earlier imports, and final exact script fragment replacement. All asset input fingerprints are checked before and after replay. Multiple tail removals are supported in descending current-slot order if each dependency gate passes; no arbitrary slot reindexing. CI pending.

For the local approval workflow, sequences use the same persistent approval, single-claim apply, inspection and no-clobber publication mechanism as other plans. Inspection exposes `sequence_matches_plan` as logical stream-state evidence; a receipt/candidate fingerprint is independently checked and no interrupted transaction is automatically resumed.

Independent reviewed batches containing only numeric edits, object/geometry/duplicate appends and media appends now use a single private staging copy (`single_copy_append` when appends are present). Exact generated streams, deterministic catalog offsets and cumulative count records are verified with the full final snapshot, MAC and typed readback. Existing conflict checks and media revalidation remain mandatory. Dependent sequences and other structural operations retain private intermediate copies. CI pending.

Shaped playfield lights now support existing control-point edit, topology and duplicate planners. Their polygon uses markerless DPNT records and an independent light center, not the trigger mean. Point edits retain that center; duplication translates it and all polygon points together. Backglass lights are excluded from duplication/point editing because their coordinates differ. Existing locks, bounds, texture and slingshot topology restrictions remain. CI pending.

`vpx_plan_control_point_topology` also accepts `topology: {action: "batch", expected_count: N, operations: [...]}`. Each operation is `{action: "insert", before_index, point}` or `{action: "delete", point_index, expected}`. All indices bind the original list, multiple insertions at one boundary retain request order, duplicate deletions are rejected, and the final geometry (not transient intermediate shapes) is validated. 2–16 actions, existing 128-point cap, canonical deletion and untouched retained records. CI pending.

### Generated authoring performance measurement

Run `cargo test --release benchmark_independent_append_vs_sequence -- --ignored --nocapture` to compare planning and application for eight equivalent independent operations (three deterministic 1024×1024 image appends and five kicker appends). The test emits JSON elapsed milliseconds, input/output sizes and logical-state equality; it asserts no speed threshold. It measures independent batch versus dependent-sequence overhead, not VPX gameplay or real-table performance. No benchmark measurements have been collected yet.

`vpx_inspect_mesh_asset` accepts a rooted OBJ path under `VPX_ASSETS_ROOT`. Initial mesh policy: UTF-8, 8 MiB, at most 65,535 expanded vertices and 100,000 pre-triangulated faces, positive declared v/vt/vn indices, finite bounded components and unit normals. External materials, negative indices, duplicate/degenerate faces and unsupported directives are refused. Native encoding reflects Z, flips V and reverses winding; summary includes bounds, counts and native vertex/index hashes. Inspection alone does not publish a mesh or certify runtime compatibility.

Reviewed static primitive mesh installation/replacement: inspect the OBJ, then use `vpx_plan_primitive_mesh` with source SHA, target index/name, `expected_use_3d_mesh`, `mesh_path`, and `expected_mesh_sha256`; validate using `vpx_validate_primitive_mesh_plan`. Existing reviewed transactions apply only known mesh records and use-mesh flag, preserving transform/material/physics and unrelated bytes. Sequence step `primitive_mesh` can follow `item_append` of a primitive (21 step kinds). Initial policy excludes animation, playfield primitives, explicit bounding records, incomplete/mixed meshes and unsupported versions. Native zlib and typed readback are checked; gameplay remains unverified.

Example mesh workflow: `vpx_inspect_mesh_asset` → `vpx_plan_primitive_mesh` → `vpx_validate_primitive_mesh_plan` → approved apply. New custom primitives can use an ordered sequence of `item_append` (primitive), `primitive_mesh` and `collection`, with exact original SHA on all steps. Generated Rust and MCP regression covers this flow and restoration; CI pending.

Ordinary playfield flashers now support geometry creation (`kind: flasher`, points, height, alpha, visible, smooth), point and topology edits, first-point anchored duplication and conservative tail removal. Display/DMD/backglass, linked and deprecated stored-center layouts are excluded. Six editable geometry types and thirteen creatable/duplicatable/removable types subject to existing gates. CI pending.

The object reference planner now supports both flasher images and nine named surface fields (bumper, decal, flipper, gate, kicker, light, plunger, spinner, trigger). Surface assignment requires a unique exact unlocked wall with finite top height and stored points; clearing a surface is allowed. This is a stored-name check, not runtime height or containment certification. 30 reference fields, 169 combined editable object fields. CI pending.

`vpx_get_primitive_mesh` inspects a stored primitive by `{path, query:{index,expected_name,expected_source_sha256?,part?,start?,limit?}}`. Omit part for summary, or use `vertices`/`triangles` with 1–256 rows. Supports bounded compressed and uncompressed base meshes, including 32-bit indices, up to 131,072 vertices and 100,000 triangles. Returns exact decoded-buffer hashes, local bounds, unused vertices, degeneracy, duplicate triangles, index boundary/nonmanifold edges and nonunit normal counts. Index topology is not welded across UV seams; animation frames are counted but not decoded. No runtime or collision certification. CI pending.

`vpx_get_primitive_obj_page` returns bounded OBJ text chunks without writing files. Use the exact source SHA-256 from inspection and request all `vertices` pages followed by all `triangles` pages. Concatenate `obj_text` in that order. Positions/normals reflect Z, V is flipped, winding is reversed, and indices are one-based. Base geometry only: no animation/material library/transforms, no claim of byte-identical reimport (unused vertices, ordering, nonunit normals and topology restrictions can differ). CI pending.
