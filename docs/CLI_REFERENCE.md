# CLI and environment reference

`vpx-mcp` is a stdio MCP server when started without arguments. With an
argument it runs one of the command-line tools below, or one of the embedded
VPXTool commands (`vpx-mcp help` lists them).

Conventions shared by every command:

- **stdout** carries one JSON report (or the text output the command documents);
  **stderr** carries a diagnostic prefixed with a code such as
  `VPX_DESIGN_INVALID_INPUT:`.
- **Exit codes**: `0` success; `2` invalid input (arguments, request JSON,
  missing files, refused options, a file held open by another process); `3`
  blocked or not settled (validation issues, refused repair, audit findings);
  `4` execution or output error. The embedded VPXTool `verify` uses `0` valid,
  `3` findings (MAC absent or mismatch) and `4` unreadable.
- **Table-path rule:** absolute table paths are used as given; a relative table
  path resolves against `VPX_TABLES_ROOT` when that variable is set, otherwise
  against the current working directory. The same rule is enforced by the
  `vpx-mcp` CLI flags and the embedded VPXTool table commands (`verify`,
  `romname`, `extractvbs`, `script show`, ...). MCP requests always use paths
  relative to `VPX_TABLES_ROOT`.
- Optional output paths must not exist yet (no-clobber); run/output folders are
  created where a command documents a "fresh" directory.
- The MCP server never launches Visual Pinball, PinMAME or a table script, and
  nothing uses the network. The `vpx-mcp` commands listed below do not launch
  the player either, with one exception: the **opt-in player commands**
  (`--player-session`, `--player-log`, `--window-capture`) are CLI only, never
  MCP tools, and `--player-session` launches the player only when
  `VPX_ENABLE_PLAYER_SESSION=1` is set. Their output is a receipt (data), not a
  certification. (The embedded upstream VPXTool CLI also offers utility
  commands such as `capture` and `frontend` that involve a player; those are
  upstream behaviour, outside the MCP server's guarantee.)

## Environment variables

| Variable | Read by | Purpose |
| --- | --- | --- |
| `VPX_TABLES_ROOT` | server, CLI | **Required for the MCP server.** Directory with trusted `.vpx` copies; MCP requests are relative to it and relative CLI/embedded table paths resolve against it when set (otherwise the current directory). |
| `VPX_PROJECTS_ROOT` | server | Directory holding versioned project folders (`vpx-project.toml`). |
| `VPX_ASSETS_ROOT` | server, CLI | Existing directory for external media, OBJ/glTF/GLB inputs, device inventories/maps, profiles, baseline reports and large-script replacement inputs. Must be disjoint from `VPX_OUTPUT_ROOT`; `--doctor` and `vpx_get_write_capabilities` report `large_script_replacement.ready` and a remedy when missing. |
| `VPX_CONTROLLER_PROFILE` | server, `--conversion-audit`, `--device-map`, `--list-controller-profiles` | Optional local controller-profile JSON file (not bundled, no ROM contents) used in addition to the bundled profiles. |
| `VPX_CONTROLLER_PROFILES` | server, `--conversion-audit`, `--device-map`, `--list-controller-profiles` | Optional platform path list of controller-profile JSON files or directories of `*.json` profiles (up to 64 files); duplicate profile ids are refused. External profiles use the same cited-source contract as bundled profiles. |
| `VPX_OUTPUT_ROOT` | server, CLI | Directory for copy outputs, backups and transaction records. Must exist and be disjoint from the tables root. |
| `VPX_TOOL_PROFILES` | server | Comma-separated subset of `inspect`, `audit`, `author`, `optimize`, `project`, `cabinet`, or `full`; unset lists every tool. |
| `VPX_SCRIPT_ROOTS` | server, `--table-review`, `--script-lint` | JSON object mapping up to 16 aliases to absolute directories for effective-script resolution and configured-script linting (`globalplugin.vbs`, `core.vbs`, `spike2.vbs`, `VPMKeys.vbs`), e.g. `{"app":"C:/VPX-Development/Player","prefs":"C:/VPX-Development/Prefs/10.9"}`. |
| `VPX_CABINET_INSTALL_A_ROOT`, `VPX_CABINET_INSTALL_B_ROOT` | server | Up to two optional component installation roots compared by `vpx_audit_cabinet_dependencies`. |
| `VPX_COMMUNITY_INDEX`, `VPX_COMMUNITY_SHA256` | server | Optional local compatibility replacement index (path) and its pinned SHA-256 digest. |
| `VPX_ENABLE_MCP_WRITES` + `VPX_ENABLE_SOURCE_WRITES` | MCP server, `--script-replace apply`, `--script-edit apply` | Both must be exactly `1` to enable in-place source replacement, restore or table creation (`vpx_apply_source_edit`, `vpx_restore_backup`, `vpx_create_table`) and the `--script-replace apply` / `--script-edit apply` CLI paths. The pair is required: neither flag alone enables a source write. |
| `VPX_ENABLE_PROJECT_WRITES` | MCP server | Exactly `1` to allow project initialization, extraction, assembly and working-copy creation. Never enables source-table replacement. |
| `VPX_ENABLE_WRITES` | vpx-mcp CLI, MCP copy-apply tools | Exactly `1` for `--approve-reviewed-plan`, `--apply-transaction`, `--discard-transaction`, `--editor-import apply\|discard` and the copy-apply MCP tools (`vpx_changeset_apply`, `vpx_merge_apply`, `vpx_project_apply_import`). Not a substitute for the paired MCP source-write flags. |
| `VPX_ENABLE_PLAYER_SESSION` | `--player-session` | Exactly `1` to let a session launch the player. The only opt-in that starts a process; never read by the MCP server. |
| `VPX_NVRAM_DIR` | `--doctor`, `--player-session` | Optional NVRAM folder override for the read-only before/after NVRAM digest. When unset, the player's PinMAME `nvram` folder, `PinMAMEPath` in `VPinballX.ini` and `%APPDATA%\VPinballX` candidates are tried. |
| `VPX_VPW_RESOURCES_ROOT` | `--vpw-resources-doctor`, `--design-compile` | Unpacked VPW Example & Resource Table package used by `vpw-basic` and `vpw-modules` designs. |
| `VPX_VPW_TABLES_ROOT`, `VPX_PLAYER_EXE` | `--vpw-resources-doctor`, embedded `capture` | Optional tables folder and player executable reported by the resource doctor; embedded `capture` also uses `VPX_PLAYER_EXE` as its non-interactive player override after `--vpinball`. |
| `VPX_BLENDER_EXE`, `BLENDER_EXECUTABLE` | `--blender-jobs` | Blender executable when `--blender` is not passed. |
| `VPX_PHOTOCRAFT_EXE`, `PHOTOCRAFT_CLI` | `--photocraft-recipe` | PhotoCraft CLI executable when `--photocraft` is not passed. |
| `VPX_TABLE_RELEASE_POLICY`, `VPX_TABLE_RELEASE_APPROVAL` | table-release workflow | External release gate for separate table repositories, not this server. |

Leave every write flag unset until you deliberately need it; see
[Reviewed writes and recovery](WRITES_AND_RECOVERY.md). Write gates apply per
surface: `--help` and `vpx-mcp --capabilities` name each variable and the
surface that enforces it. The embedded VPXTool passthrough (`importvbs`,
`extract`, ...) is **ungated**: it reads no `VPX_ENABLE_*` variable, so
`importvbs` writes a table with every write flag unset (and prints
`VPX_IMPORTVBS_WARNING` because it has no backup or reviewed plan).

## Server entry points

| Command | Purpose |
| --- | --- |
| *(no arguments)* | Start the stdio MCP server. |
| `--version` | Print `vpx-mcp <version>` and exit. |
| `--doctor [--deep] [--json]` | Read-only environment diagnostic: readiness, tool profile, embedded VPXTool version, write-backup readiness, `large_script_replacement` (`ready`, configured roots, `issue` and `remedy`; a `large_script_replacement` check names the missing or overlapping `VPX_ASSETS_ROOT`/`VPX_OUTPUT_ROOT`), and a `conversion_environment` block (player executable, log file, script roots with `core.vbs`/`VPMKeys.vbs`, ROM folder, plugins, resolved `nvram` folder and source, per-table `.ini`/`.nix` sidecars with the ScoreView rectangle, and a `sidecar_script` object plus note when a `<table>.vbs` beside the table overrides the embedded script). When `ready_for_server` is false, `first_failing_check` names the blocking check, its code and its remedy, and `plain_shell_hint` notes that the embedded VPXTool commands (for example `extractvbs`, `importvbs`, `verify`, `romname`) work without `VPX_TABLES_ROOT`. Prints JSON even when checks fail; lists no tables. `--deep` scans every table for sidecars instead of the first. |
| `--capabilities [--json]` | The three surfaces of this executable, the write gates by surface (four variables with `variable`, `surface`, `scope` and `pairs_with`; the embedded VPXTool passthrough is ungated) and a task → surface table (MCP tool, vpx-mcp CLI, embedded VPXTool command). The MCP column is read from the live tool registry. |
| `--describe-controller <table.vpx> [--json <fresh file>]` | Controller object, ROM constant, VPinMAME helpers, conversion markers and script includes (`vpx_describe_controller`). |
| `--script-symbols <table.vpx> [--profile vpm-compatible\|plain-light] [--offset N] [--limit N] [--json <fresh file>]` | Device-symbol table: every numbered `Controller.Switch`, `PulseSw`, `SolCallback`, `Lampz.MassAssign`, `SetLamp` … with line, enclosing `Sub` and handler (`vpx_extract_script_symbols`). |
| `--object-index <table.vpx> [--types a,b] [--include-points] [--offset N] [--limit N] [--out <fresh.json>]` | Every game item with `(name, type, x, y)` and size shorthand (`vpx_export_object_index`). |
| `--export-image <table.vpx> --name <image> --out <fresh file>` | Write one stored image payload by name (`vpx_export_image`). |
| `--conversion-audit <table.vpx> [--profile <id\|profile.json>] [--profile-file <file>] [--inventory <file>] [--device-map <map.json>] [--json <fresh file>]` | Static conversion audit: `conversion-controller-mix`, `handler-target-missing`, `lamp-target-missing`, `rom-constant-unresolved`, `device-range` (when a bundled or configured/external controller profile matches the script's `cGameName`; documented rest-state switches are exempt), plus `rest-switch` and `signature-note` info findings from the matching profile's `rest_switches`, `switch_matrix` and `signature_notes`. A supplied profile overrides ROM matching; `--inventory`/`--device-map` (rooted under `VPX_ASSETS_ROOT` when set) run `device-unmapped` findings for unmapped script numbers, unused map rows and inventory devices without a map row. Exit `3` when any warning finding exists; info-only findings are reported without failing (`vpx_audit_conversion`). `rules_not_run` names the rules that could not run and the concrete profile/inventory/map input to provide. |
| `--table-conventions <table.vpx> [--json <fresh file>]` / `--table-conventions --rules` | VPW table-convention audit (`vpx_audit_table_conventions`): timer interval, timer layer and flasher naming rules of [TABLE_CONVENTIONS.md](TABLE_CONVENTIONS.md); exit `0` clean, `3` findings, `2` invalid input, `4` execution or output error. |
| `--script-lint <table.vpx> [--exclude <rule>]... [--severity <rule>=warning\|info\|off]... [--baseline <file>] [--new-only] [--json <fresh file>]` / `--script-lint --rules` | Windows-dialect script lint (`vpx_audit_script_dialect`): the ten rules of [SCRIPT_LINT.md](SCRIPT_LINT.md) with `line`, `fix` and `source` on every finding, `summary` counts by severity, class-scoped member handling (class methods do not collide with globals or `core.vbs`, and lifecycle methods such as `Class_Initialize` are not global collisions), optional `--exclude`/`--severity` overrides, and `--baseline <file>` (a previous lint report or findings array) with `baseline` new/existing/resolved counts. With a baseline, exit `3` only when new findings exist; `--new-only` filters `findings` to new ones. Exit `0` clean/no-new-findings, `3` findings, `2` invalid input, `4` execution or output error. `--rules` prints the rule table with citations. `VPX_SCRIPT_ROOTS` may name at most 16 folders; `script.core-vbs-collision` and `script.globalplugin-collision` read `core.vbs`, `spike2.vbs`, `VPMKeys.vbs` and `globalplugin.vbs` (Windows-1252 bytes are decoded lossily) and report in `rules_not_run` when no folder has them or a configured file cannot be read. |
| `--device-map plan <vpx>\|--table <vpx> --inventory <file> [--hint kind.number=Object]… [--sample kind.number=Object]… [--transform a,b,tx,ty] [--screen <id>] [--max-distance <units>] [--ambiguity-margin <fraction>] [--json <fresh plan>]` | Propose `device → object` rows from a device inventory (`schemas/device-inventory-v1.schema.json`), never writing a map. The table may be positional or `--table`; `--inventory` is relative to `VPX_ASSETS_ROOT` when that is set and otherwise resolved as a path; `--sample` pairs fit the screen-to-table affine transform by least squares (`basis: "fitted"`, `samples`, `rms_units`). |
| `--device-map audit <vpx>\|--table <vpx> --map <device-map.json> [--profile <id\|profile.json>] [--profile-file <file>] [--inventory <file>] [--expect-converted] [--json <fresh report>]` | Check a device map (`schemas/device-map-v1.schema.json`) against the table, the script symbols, an optional inventory and a controller profile (a bundled or configured profile matching the map's `rom` is used when no profile is given; a local profile file is accepted by path). A row's optional `old_number` is accepted as the script-used number alongside `number`, so a pre-renumber map audits against the script it was made for. Used rest-state switches are reported once per switch as `rest-switch` info findings alongside `number-unmapped`; profile `signature_notes` matching a declared or callback-handler name appear in `notes`. `--expect-converted` says the script digest difference to the map's `script_sha256` is the conversion itself: `stale-script` becomes a note and the symbol cross-check runs against the current script (without it a changed script stays a finding). Exit `0` clean (including info-only findings) or `3` when a warning finding exists, `2` invalid input, `4` execution or output error. |
| `--list-controller-profiles` | Every bundled and locally configured controller profile (`data/controller-profiles/` plus `VPX_CONTROLLER_PROFILE`/`VPX_CONTROLLER_PROFILES`): id, system, ROM family, controller, API profile, switch/driver/lamp ranges, optional `switch_matrix`, `rest_switches`, `signature_notes` and cited sources. Profiles omitting optional facts remain valid. |
| `--backup-create <table.vpx> --label <text> [--json <fresh file>]` | Labelled backup into `VPX_OUTPUT_ROOT/labelled-backups` (`vpx_create_backup`). |
| `--script-replace plan --table <vpx> --vbs <file under VPX_ASSETS_ROOT> [--expected-script-sha256 H] [--expected-new-sha256 H] [--simplify-whitespace] [--json <fresh plan>]` | Plan a whole-script replacement without the 8 KiB inline cap (`vpx_plan_script_replace`). Requires `VPX_ASSETS_ROOT` set to an existing directory disjoint from `VPX_OUTPUT_ROOT`; run `--doctor` or read `vpx_get_write_capabilities.large_script_replacement` for the explicit readiness check and remedy, and errors name the missing/overlapping roots. |
| `--script-replace apply --table <vpx> --plan <plan.json> --approve` | Apply a reviewed replacement in place: needs `VPX_ENABLE_MCP_WRITES=1` and `VPX_ENABLE_SOURCE_WRITES=1` (the same paired source-write gate as `vpx_apply_source_edit`), keeps the backup and re-verifies every digest. Reports a remaining `<table>.vbs` sidecar in `sidecar_script` and warns on stderr with `VPX_SIDECAR_SCRIPT_WARNING`. |
| `--script-renumber plan <vpx>\|--table <vpx> --map <file> --out <fresh script> [--json <fresh report>]` | Plan a script device-number renumbering from a device map (`schemas/device-map-v1.schema.json`), writing the fresh script file plus a report with old→new mappings, C6 structure diff and C2 symbol delta (`vpx_plan_script_renumber`). The map is resolved like `--device-map` (relative under `VPX_ASSETS_ROOT` when set, otherwise an explicit path); `--out`/`--script-file` and `--json` never clobber and must name different files. The output cannot be the table's own `<table>.vbs` sidecar. The rewritten script is UTF-8 text. Refusals write nothing and exit `3`; `2` invalid input (including malformed map JSON), `4` execution/output error. Never applies. |
| `--script-edit plan --table <vpx> --old-text <text> --new-text <text> [--expected-source-sha256 H] [--json <fresh plan>]` | Plan one exact unique VBScript fragment replacement (`vpx_plan_script_edit`); `--new-text` may be empty to delete the fragment. |
| `--script-edit apply --table <vpx> --plan <plan.json> --approve` | Apply a reviewed fragment plan in place through the same paired source-write gates, backup and digest re-verification as `--script-replace apply`. |
| `--script-structure-diff <a.vbs> <b.vbs> [--unified N] [--json <fresh file>]` | Per-block structure diff with the device-symbol delta; exit `1` when anything changed (`vpx_diff_script_structure`). |
| `--verify-table <table.vpx> … [--json]` | Structure and MAC check, identical to the embedded `verify`: prints `[verify] <path> ok mac=valid\|absent\|invalid`, warns on stderr with `VPX_SIDECAR_SCRIPT_WARNING` when a `<table>.vbs` sidecar remains beside the table, and reports it as `sidecar_script` in `--json`. Exit codes: `0` valid, `3` findings (MAC absent or mismatch), `4` unreadable. |
| `help`, and the embedded VPXTool subcommands | The vendored VPXTool 0.40.6 CLI (`vpx-mcp help` lists `new`, `info`, `extract`, `diff`, `doctor`, …). `--help`, `-h` and a bare `help` print a short vpx-mcp header (version of both parts, the three surfaces, the per-surface write gates and the ungated embedded passthrough, where the full list is) before the VPXTool commands; the header names `docs/CLI_REFERENCE.md` (packaged under `docs/`), `--capabilities --json` and the project URL. `help <vpxtool command>` stays upstream. |

### Embedded VPXTool command behaviour

| Command | Behaviour |
| --- | --- |
| `verify <table.vpx> … [--json]` | Checks the container and its streams, then compares the stored MAC with the MAC the content signs to. "Valid" covers structure and signature only, never runtime or gameplay compatibility. With `--json` each file reports `path`, `mac`, `computed_mac`, `sha256`, `valid`, `mac_basis`, any `warnings` and `sidecar_script` when a `<table>.vbs` beside the table overrides the embedded script; text output warns on stderr with `VPX_SIDECAR_SCRIPT_WARNING`. |
| `ls --streams <table.vpx>` | Bounded, read-only inventory of the raw CFB streams: aligned `PATH`, `STORED_BYTES` and `SHA-256` columns sorted by path, hashing the stored stream bytes without parsing or repairing the table. Same limits and flags as `vpx_list_streams` (4,096 streams, 512-byte paths, 100,000 inspected streams, 256 MiB hashed, serialized-row budget for the MCP response); truncation or shortened paths are reported on stderr as `VPX_STREAMS_TRUNCATED: …`. Exit `0` success, `2` invalid input (missing or locked table), `4` unreadable or unsupported container. Plain `ls` keeps listing the container layout. |
| `romname <table.vpx> [--json]` | Prints the script's `cGameName` constant for **any** controller (VPinMAME, VPMU, Spike 2, UnSpike), not only for a PinMAME-requiring script. A table without a ROM constant prints nothing and exits 0. `--json` adds `{ "rom": …, "source": "cGameName", "controller": "pinmame"\|"vpmu"\|…, "pinmame": true\|false }`. |
| `extract <table.vpx> [-o <dir>] [--only <glob>]... [--no-media]` | Without `-o/--output-dir` writes a folder named after the table next to it and warns on stderr with the resolved directory and `pass -o/--output-dir`; `-f/--force` overwrites without asking. `--only` globs match paths relative to the output directory (without the table-stem prefix `ls` prints), for example `gamedata.json` or `gameitems/*.json`. Refuses an existing output folder with exit `2` and `output directory exists; pass --force to overwrite` when stdin is not a terminal. |
| `ls <table.vpx>` | Lists the container layout: the entry paths `extract` writes, prefixed with the table file stem and joined with the platform separator (for example `Table\\gamedata.json` and `Table\\gameitems\\<name>.json`). It is a path listing of the layout, not a dump of extracted content or table values, so `ls` output and an `extract` directory dump are not compared one-to-one; `extract --only` expects paths relative to the output directory without the stem prefix. |
| `extractvbs [-o <dir> \| <target.vbs>] [--allow-sidecar] [-f] <table.vpx>` | Defaults to writing `<table>.vbs` beside the table, which Visual Pinball then loads instead of the embedded script. A non-interactive run with no explicit output path fails with exit `2` and `VPX_EXTRACTVBS_SIDECAR_REFUSED`; pass `-o/--output-dir <dir>`, an explicit target `.vbs`, or `--allow-sidecar` (interactive runs prompt). Writing the sidecar prints the prominent `VPX_EXTRACTVBS_SIDECAR_WARNING` on stderr. |
| `importvbs [--dry-run] <table.vpx> [<script.vbs>]` | Writes the sidecar script (or the explicit second script file) into the table and prints `VPX_IMPORTVBS_WARNING` on stderr. After writing it reads the script back from the table and prints `IMPORTED <path> script_bytes=<n> script_sha256=<hex>`, and warns with `VPX_SIDECAR_SCRIPT_WARNING` when the sidecar remains beside the table and will override the embedded script in Visual Pinball. `--dry-run` writes nothing and reports the byte count and SHA-256 of the script that would be imported. `script import` performs the same write and readback. A locked table reports exit `2`. |
| `info extract`, `assemble`, `convert`, `export vpxz` | Same rule: a prompt needs a terminal. Without one the command fails and names the flag that answers it (`--force`). |
| any command that opens a table | A table held open by Visual Pinball or another command is retried briefly and then reported as `cannot open <path>: file is in use by another process (Visual Pinball or another VPXTool command running?)` with exit `2`. |
| any command that reads `GameStg/GameData` | A table whose `CODE` length field is one to three bytes short of the stored script — which Visual Pinball opens and runs — is read with the length extended over the residual bytes. The repair is reported on stderr as `VPX_GAMEDATA_WARNING: gamedata.code-length-residual at offset <n> (1 residual byte)` and the table is never modified. A table with a genuinely truncated string still fails with the strict reader's message. |

## Operator and review commands

| Command | Purpose | Details |
| --- | --- | --- |
| `--approve-reviewed-plan <plan.json> <output-name> <plan-id> <ttl-seconds>` | Approve one reviewed plan manifest for publication as a new file under `VPX_OUTPUT_ROOT`. TTL 1–3600 s; needs `VPX_ENABLE_WRITES=1`. | [Reviewed writes §A](WRITES_AND_RECOVERY.md#a-publish-a-separate-edited-vpx-copy-recommended-first) |
| `--apply-transaction <id>` | Publish an approved transaction once (never auto-retry). | Same section |
| `--transaction-status <id>`, `--inspect-transaction <id>` | Report a transaction's recorded state / recheck source and destination. No write flag needed. | Same section |
| `--discard-transaction <id>` | Consume an unclaimed approval (`VPX_ENABLE_WRITES=1`). | Same section |
| `--table-review build|check --project <dir> --target <vpx> --json <file> --markdown <file>` | Static project build/check with both reports. Optional `--checkout`, `--revision`, `--context`, `--application-root`, `--preferences-root`, `--release-manifest`, `--release-approved`. | [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#headless-project-build-and-table-review) |
| `--table-review compare --base <dir> --candidate <dir> --target <vpx> ...` | Compare two independently built candidates; profile flags `--profile-id`, `--player-build`, `--platform`, optional `--scope`, `--object-name`. | Same section |
| `--editor-import create-working-copy|plan-import|export-changeset|apply|verify|status|discard ...` | Script the editor-save review and import workflow. | [Development § Reviewed editor import](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#reviewed-editor-import-and-p5a-wrapper-contract) |
| `--compare-compatibility-findings` | stdin → stdout snapshot comparison: one versioned JSON report including Markdown. | [README](../README.md), `vpx_compare_compatibility_findings` |
| `--analyze-compatibility`, `--generate-compatibility-snapshot`, `--compare-table-compatibility`, `--list-compatibility-rules` | Compatibility scan, snapshot, two-table comparison and rule inventory. | [Compatibility](COMPATIBILITY.md), [How-to scan](HOW_TO.md#scan-compatibility-offline) |
| `--vpin-differential <table.vpx> [--json <fresh report>]` | Field-by-field comparison of VPin and the embedded VPXTool expansion of one table. | [Development § Capability baseline](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#capability-baseline-and-vpw-resource-inventory) |
| `--vpw-resources-doctor` | Inventory the local VPW resource package (`VPX_VPW_RESOURCES_ROOT`). | Same section |

## From-scratch builders and validation

| Command | Purpose | Example input |
| --- | --- | --- |
| `--design-compile --design <machine.json> --run-root <fresh dir> [--rules <rules.json>] [--json <fresh report>]` | Compile a typed machine design into a new 1072/1080 candidate with an ownership record; optional `--rules` appends the generated rules module after strip conflict auditing. | `examples/design/machine.json` |
| `--layout-check --design <machine.json> [--svg <fresh.svg>]` | Static layout, clearance and shot-graph check. | same |
| `--repair-plan --design <machine.json> --out <fresh.json> [--budget 1..3]` | Propose allowlisted layout repairs; never applies them. | design with findings |
| `--controller-codegen --hardware <hardware.json> --out <fresh .vbs> [--adapter-out <fresh adapter.json>]` | Emit deterministic binding helpers; with `--adapter-out`, also write a derived controller-adapter manifest and validate it with mock replay. Reports `adapter_status`, `adapter_issues`, `adapter_trace` and `adapter_manifest`; exit `0` generated/pass, `2` invalid input, `3` adapter manifest blocked (both outputs written), `4` output error. | [design-hardware-v1.schema.json](../schemas/design-hardware-v1.schema.json) |
| `--controller-adapter --request <hardware.json>` | Validate a controller manifest and replay a mock trace. | [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#controller-adapter-phase-08-static-slice) |
| `--vpw-parts --request <parts.json> [--assets-root <dir>]` | Resolve and place parts from a pinned catalog. | [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#vpw-component-reuse-phase-09-non-blender-slice) |
| `--blender-jobs --request <job.json> --out-root <fresh dir> [--blender <exe>]` | Run a headless Blender asset job and validate its mesh. | `examples/blender/*.json` |
| `--photocraft-recipe --request <recipe.json> --read-root <dir> --out-root <fresh dir> [--photocraft <exe>]` | Run a headless PhotoCraft batch on one master and hash the derived output. | `examples/photocraft/playfield-preview.json` |
| `--cinemagi-plan --request <plan.json> [--host-script <table.vbs>] [--out <fresh.vbs>]` | Generate the `GcBindAll` block for a baked-light table and lint the host script. | `examples/cinemagi/strip-lighting.json` |
| `--runtime-control` | stdin → stdout: read player process and file state while a session you started is running. | [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#runtime-control-record-phase-02) |
| `--runtime-receipt` | stdin → stdout: validate a recorded player session into an evidence receipt (needs Visual Pinball 10.9 build 7328+). | `examples/runtime/strip-boot-and-input/` |
| `--build-receipt --input <receipt.json> --out <fresh.json>` | Validate, normalize and link a sanitized autonomous build receipt (input/design/candidate digests, stages, runtime evidence, remaining unknowns). Exit `0` written, `2` invalid input, `4` output error. | [autonomous-build-receipt-v1.schema.json](../schemas/autonomous-build-receipt-v1.schema.json) |
| `--design-check --design <machine.json> [--dir <design dir>]` | Validate hardware/layout/mechanism/scenario sidecars and their cross-references against the design. | [design-hardware-v1.schema.json](../schemas/design-hardware-v1.schema.json) |
| `--design-plan --input <plan.json> --out-dir <fresh dir>` | Assemble a validated design directory (`machine.json` plus hardware/layout/mechanism/scenario sidecars) from one plan input; `anchors` resolves device x/y from layout landmarks; unresolved facts, conflicts or anchor failures withhold output. | [design-plan-v1.schema.json](../schemas/design-plan-v1.schema.json) · [example](../examples/design/plan.json) |
| `--evidence-check` | stdin → stdout: check an evidence bundle against its requirements. | [Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md#evidence-intake-phase-06) |
| `--rules-compile --rules <rules.json> --out <fresh .vbs>` | Compile the typed rules IR (modes, combos, scoring, timers, multiball counters, locks, skill shot) into deterministic VBScript with one event owner per event. | [design-rules-v1.schema.json](../schemas/design-rules-v1.schema.json) · [example](../examples/design/rules.json) |

## Embedded headless capture

`vpx-mcp capture [OPTIONS] [VPXPATH]` renders a playfield screenshot with
vpinball's `-CaptureAttract <spec.json>` mode and writes it to
`<table dir>/media/table.<ext>` (`--format jpg|png|webp|qoi`, `--max-width`,
`--force`, `--timeout`). It never prompts for a config file: the player is
resolved non-interactively from `--vpinball <path>` (alias `--vpx-executable`),
then `VPX_PLAYER_EXE`, then an existing `vpxtool.cfg`, then auto-discovery of
`VPinballX_BGFX64.exe` / `VPinballX64.exe` / `VPinballX.exe` beside the table,
the current directory or the running executable. `--vpinball-ini <path>`
(alias `--vpx-config`) overrides the ini passed with `-Ini`; when the resolved
ini does not exist the flag is omitted instead of failing. `--tables-folder`
overrides the batch scan folder. The generated spec uses a hidden window and an
explicit temporary playfield output, which is decoded and converted to the
requested format (the table's `Capture/` folder is not used or left behind).
Missing explicit player/ini paths or an unresolvable player return an error
naming the path and the remedy (`--vpinball`, `VPX_PLAYER_EXE`, or
`vpxtool.cfg`).

## Opt-in player commands (CLI only, never MCP tools)

These three commands observe a conversion run. They are not part of the MCP
server and their output is data, not a certification.

| Command | Purpose |
| --- | --- |
| `--player-log [--file <path>] [--from <offset>] [--since-last <text>] [--lines N] [--filter <regex>] [--follow] [--settle-ms N] [--timeout-ms N] [--pid <pid>] [--json <fresh file>] [--patterns]` | Reads the player log (default `%APPDATA%\VPinballX\10.9\vpinball.log`, the path `--doctor` reports) and returns the complete lines added since a byte offset with `next_offset` bookkeeping (`rotated` when the file shrank). `--since-last <text>` (alias `--session <text>`) instead starts the window after the last complete line containing the marker (literal ASCII case-insensitive substring of 1–256 characters with no line breaks, searched in at most the last 8 MiB extended back to the previous line boundary so a marker line crossing it is found; the marker line is excluded, and a marker on the final unterminated line starts the window at the end of the file). It cannot be combined with `--from` (exit `2`); a missing marker reports `marker_found: false` and falls back to offset `0`. The marker is resolved once at call start, `--follow` continues from that effective start, and a rotation still restarts from `0`. The report carries the requested `from_offset`, the effective `window_start`, `since_last` and `marker_found`. Key lines are extracted from the data table in `src/player_log.rs` (`script-error` with parsed `line_number` and `column`, including `Runtime error on line` / `Compile error on line` wording; `controller-start`, `rom`, `nvram` including `Spike 3: nvram:` lines, `node-frame` for `0x40`/`0x41` frames and `Spike 3: node:` lines, `late-flip`); `--filter` selects any line by regular expression (pattern length ≤ 256), `--patterns` prints the table. `--follow` polls until `--timeout-ms` or until the process named by `--pid` exits. |
| `--window-capture --window playfield\|scoreview\|lcd\|dmd\|desktop --out <fresh image> [--table <vpx>] [--pid N] [--rect l,t,r,b] [--format png\|jpeg] [--max-width N] [--camera <text> --render-settings <text> --lighting-state <text>] [--json <fresh report>]` | Copies one screen region into a fresh PNG or JPEG (optional width downscale) and reports its SHA-256, byte count, format, actual width/height, rectangle and the `basis` it was chosen with: `explicit` (`--rect`), `sidecar` (the `scoreview_left/top/right/bottom` rectangle of the table's `.ini`/`.nix` sidecar), `window` (the player window resolved by `--pid`), `desktop`, or `desktop-fallback` with a note when the sidecar or window is missing. The metadata `vpx_compare_screenshots` expects is recorded when all three flags are given and explicitly `null` otherwise. Windows only (GDI `BitBlt`). |
| `--player-session --request <session.json> [--out-root <dir>] [--json <fresh report>] [--runtime-request <fresh file>]` | Launches `<player> -Play <resolved table>` (needs `VPX_ENABLE_PLAYER_SESSION=1`), resolves the relative table by the shared table-path rule and validates it before launch, resolves the player window by pid and runs the request steps: `wait_log` (literal pattern; each match consumes its line and advances a persistent per-session cursor so consecutive steps match successive occurrences; reports `log_offset`, `log_line`, `log_consumed`), `wait_window`, `wait` (`ms`, fixed delay without captures), `key` (a named action from the request's own `keys` map — no free-form scancodes, `hold_ms`, optional `delivery: sendinput\|postmessage`; reports name/scancode/delivery), `capture` (`window`, `frames`, `every_ms`, `out`, optional `format: png\|jpeg`, `max_width`, `metadata`), then stops the player. Request-level `key_delivery` defaults key steps to `sendinput` or `postmessage`; `sendinput` focuses the player window first, `postmessage` posts `WM_KEYDOWN`/`WM_KEYUP` to the resolved window without activating it, and **neither guarantees the player is foreground**. `--keymap-example` (or `--print-default-keymap`) prints a copy-ready default `keys` map without launching anything. `stop.max_seconds` caps the session; `stop.mode` is `kill` (default), `close` or `leave` (`stop.kill_on_exit: true\|false` remains accepted). `close` posts `WM_CLOSE` to the resolved window and waits `stop.close_wait_ms` (default `5000`, max `60000`) so the player can commit NVRAM, then falls back to kill. The report records `resolved_table`, `command_line`, `working_directory`, `stdout_tail`, `stderr_tail`, `stop`, `nvram`, `script_file_io_failures` (attempted path/error parsed from the log window), per-step results and a top-level `captures` list with `basis`, `rect`, `width`, `height`, `bytes`, `format`, `sha256` and comparison metadata; the receipt carries the same capture fields. With `nvram` (explicit file) or `rom` (otherwise the table script's ROM constant), the worker resolves `<rom>.nv` under the `--doctor`-resolved NVRAM folder (or `VPX_NVRAM_DIR`). `--runtime-request` writes the `{schema_version, scenario, receipt}` document `--runtime-receipt` reads (including `wait` steps as planned observations). Exit `0` completed, `3` timeout or crash (including early player exit with command line/cwd/stream diagnostics), `2` invalid input (including missing table/player or missing opt-in), `4` execution or output error. A generated stub player stands in for Visual Pinball in the tests; nothing in CI launches a real player. |
| `--runtime-receipt` (extended) | Accepts optional `captures` (with optional `basis`, `rect`, `width`, `height`, `bytes`, `format`), `stop` and `nvram` blocks on the receipt, validates them and reports them as data. A receipt whose `source` is not `player` stays rejected — with `synthetic_captures` when it names captures. |

## Internal and compatibility adapters

| Command | Notes |
| --- | --- |
| `--native-worker` | Internal JSON stdin/stdout worker the server starts for staging; not an operator interface. |
| `--internal-vpxtool` | Internal adapter over the embedded VPXTool library. |
| `--embedded-vpxtool-provenance` | Prints the embedded VPXTool version and provenance record. |
| `--apply-reviewed-plan` | Retired. Use `--approve-reviewed-plan` followed by `--apply-transaction`. |

## Where the details live

Every command above is introduced and specified in
[Development](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md) (search for the flag) with the corresponding MCP
tool in the [tool reference](TOOL_REFERENCE.md). Release packaging checks that
the packaged executable reports its own version and that the release metadata
agrees on one beta version; see [Releasing](https://github.com/ajbergh/vpx-mcp/blob/main/internal/RELEASING.md).
