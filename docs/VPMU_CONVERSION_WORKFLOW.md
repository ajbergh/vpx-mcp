# VPX MCP changes for emulator-system conversion workflows


**Status:** implemented — see [§12 Implementation status](#12-implementation-status).
The proposal was written from the 2026-12-26 session that
converted *AC/DC LUCI Premium (Stern 2013) v1.3* (Stern SAM via VPinMAME,
ROM `acd_170h`) to run VPMU's Spike 3 emulation (ROM `acdr_087h`, AC/DC
Remastered 0.87.0 device numbering). This document lists what VPX MCP must fix
and add so that the whole conversion — extract, understand, renumber, write
back, check, run, observe — can be done through VPX MCP instead of a private
tool chain beside it.

Scope: only changes in the `vpx-mcp` repository. The emulator side (VPMU, Kiki
profile generator, ROM sets) is referenced only as a data source and named
where a contract is needed.

Vocabulary used below: a **system** is the emulated pinball platform whose
numbering the table script talks to (SAM/VPinMAME, Spike 2, Spike 3/VPMU, …);
a **device** is one numbered switch, driver, lamp, GI or sound output in that
system; a **device map** joins system devices to VPX table objects.

## 0. Summary

| Priority | Item | Kind | Where |
| --- | --- | --- | --- |
| P0 | D1 tolerant `GameData`/`CODE` reader (one real VPMU table crashes `verify`, `extractvbs`, `romname` and every MCP tool that opens it) | defect | vpin ≥ 0.42.0 `vpx/biff.rs`, vpxtool, all of vpx-mcp |
| P0 | D2 `romname` returns nothing for VPMU tables (`requires_pinmame` gate) | defect | `vendor/vpxtool/src/indexer.rs`, `vpx_get_rom_name` |
| P0 | D3 `verify` gives no result line for a good file | defect | embedded vpxtool `verify` |
| P0 | D4 `extract` blocks on a stdin overwrite prompt in scripts | defect | embedded vpxtool `extract` |
| P0 | D5 lock-contention error is misleading ("file not found") | defect | vpxtool open path |
| P0 | D6 two versions in `--version`/`--help`; passthrough surface undocumented | defect | `src/main.rs` |
| P1 | C1 controller binding description (controller, ROM, system) | new | `vpx_describe_controller`, `--describe-controller` |
| P1 | C2 script device-symbol table | new | `vpx_extract_script_symbols`, `--script-symbols` |
| P1 | C3 one-call object index with coordinates | new | `vpx_export_object_index`, `--object-index` |
| P1 | C4 device inventory contract + device-map plan/audit | new | `vpx_plan_device_map`, `vpx_validate_device_map`, `--device-map` |
| P1 | C5 image payload export by name | new | `vpx_export_image`, `--export-image` |
| P1 | C6 whole-script replacement without the 8 KB cap + structure diff | new | `vpx_plan_script_replace`, `vpx_diff_script_structure` |
| P1 | C7 conversion audit rules in the compatibility catalog | new | `src/compatibility/script.rs` |
| P1 | C8 `vpx-mcp capabilities` task→surface map for agents | new | `--capabilities` |
| P1 | C9 labelled backup of a table before conversion | new | `vpx_create_backup`, `--backup-create` |
| P1 | C10 doctor: player, scripts, ROM, device-test layout | extend | `--doctor` |
| P2 | R1 opt-in player session worker (launch, keys, burst capture, receipt) | new | `--player-session` (CLI only) |
| P2 | R2 player log reader with filters and key-line extraction | new | `--player-log` (CLI only) |
| P2 | R3 window-scoped capture (playfield / ScoreView-LCD / desktop) | extend | `capture` / `--player-session --capture` |
| P2 | R4 receipt hand-off to existing `--runtime-receipt` | extend | `src/runtime_receipt.rs` |

---

## 1. The workflow

### 1.1 What the conversion did

1. **Extract** the SAM table's embedded script (218,225 bytes) and read a
   second SAM table (46,403 bytes) plus a VPMU table (Pokemon LE, 121,150
   bytes) as references.
2. **Inventory the table**: 1,156 game items with name, type, x/y.
3. **Inventory the target game**: 85 switch candidates, 27 drivers, 184 base
   machine lamp records (the master table has 101 switches, 960 lamp records)
   with manual references such as `8-SW-17`, `8-DR-5`, `1-LP-9` and kinds such
   as `MACHINE_LAMP_RGB_R`; the Spike 3 device-test layout supplies
   normalized screen positions for many of them.
4. **Join the two** by position (affine fit on flipper/bumper/saucer
   correspondences, then nearest neighbour) to decide which table object is
   which Spike 3 switch, driver and lamp.
5. **Rewrite the script**: new header (`VPMU.Controller`, `cGameName =
   "acdr_087h"`), new init, new key mapping, new coil and switch numbering, a
   lamp translation layer (`Lampz` array sizes and index mapping). The new
   file has 37 `Controller.Switch(` sites, 16 `PulseSw` sites, 11
   `SolCallback(` sites and 94 `Lampz.MassAssign` sites (the original had 47,
   18, 16 and 94).
6. **Write it back** into the .vpx and prove the bytes in the container match
   the built file (SHA-256 after re-extract; table 84,910,080 → 84,918,272
   bytes).
7. **Static check** the script compiles (cscript) and the table verifies.
8. **Run** the table in Visual Pinball 10.9, inject coin/start/flipper keys,
   capture the ScoreView window over time and read `vpinball.log` for the
   emulator's Spike 3 node frames, NVRAM restore/commit and late-flip
   messages.

### 1.2 The three surfaces of `vpx-mcp.exe`

`src/main.rs` routes the executable to one of three surfaces:

| Invocation | Surface | Visible to an agent? |
| --- | --- | --- |
| no arguments | stdio MCP server (`VpxServer`, 145 `vpx_*` handlers in `src/server.rs` at the time of writing) | only through an MCP client |
| `--flag …` | vpx-mcp's own CLI (`--doctor`, `--runtime-control`, `--design-compile`, …) | listed in [CLI_REFERENCE.md](CLI_REFERENCE.md); **not** in `--help` / `help` / `-h`, which are routed to VPXTool |
| `<vpxtool subcommand> …` | embedded upstream VPXTool CLI (`extractvbs`, `importvbs`, `ls`, `extract`, `romname`, `verify`, …; whitelist in `is_vpxtool_invocation`) | **yes** — these are what `--help` lists |

The session used the embedded VPXTool surface for everything it did with
vpx-mcp, because that is what `--help` shows. Several operations done that way
already have richer MCP equivalents (`vpx_get_script`, `vpx_search_script`,
`vpx_list_game_items`, `vpx_get_object_properties`, `vpx_verify_table`,
`vpx_audit_structured`, `vpx_plan_script_edit`, `vpx_apply_source_edit` …)
that an agent without an MCP client cannot discover (see C8).

### 1.3 What vpx-mcp did, and what it could not do

| Step | Command actually used | Result | Gap exposed |
| --- | --- | --- | --- |
| ROM name, SAM table | `vpx-mcp romname luci.vpx` | `acd_170h` | — |
| ROM name, VPMU table | `vpx-mcp romname pk.vpx` | prints nothing, exit 0 | **D2** |
| Read SAM scripts | `vpx-mcp extractvbs luci.vpx`, `… remastered.vpx` | `luci.vbs` (218,225 B), `remastered.vbs` (46,403 B) | fine |
| Read a VPMU script | `vpx-mcp extractvbs pk.vpx` | `Error extracting vbs: \GameStg\GameData: Empty tag (tag "CODE" at offset 160991 of 161004 bytes)`; `verify pk.vpx` → `[crash] …` | **D1** |
| List the container | `vpx-mcp ls luci.vpx` | image names, gamedata.json, gameitems | fine |
| Playfield image + table rectangle | `vpx-mcp extract luci.vpx -o luci_x --only images/ACDC-PF.webp --only gamedata.json` | image, `952.9 × 2117.6` bounds | no image payload in the MCP surface → **C5** |
| Item inventory | `vpx-mcp gameitems list luci.vpx`, then a private BIFF parser for positions | names/types only from vpx-mcp | **C3** |
| Script device numbers | private regex over the script | 47/18/16/94 sites with lines | **C2** |
| Device ↔ object mapping | private Python + Kiki inventory | ad-hoc JSON | **C4** |
| Write the script | `vpx-mcp importvbs <copy>`, then `importvbs <table>`; `extractvbs` + SHA-256 | byte-exact round trip | no backup, no dry run, no structured result → **C6**, **C9** |
| Structure check | `vpx-mcp verify <table>` | only `[launch] <path>` | **D3** |
| VBScript syntax | `cscript` on a copy | compiles; stops at the first runtime reference like the original | at the time no script compile check in vpx-mcp; current vpx-mcp has bounded static compile/syntax preflight (does not execute or invoke `cscript`) |
| Run and observe | `VPinballX_BGFX64.exe -Play`, `keybd_event`, screen capture, `vpinball.log` | LCD frames, Spike 3 node frames | **R1–R4** |
| Back up before writing | `Copy-Item` to `Tables-Backup\… (SAM acd_170h).vpx` | manual | **C9** |

---

## 2. Defects to fix (P0)

### D1. `GameData` reader fails on a table whose `CODE` string length is off by one byte

**Observed.** `vpx-mcp extractvbs pk.vpx` →
`Error extracting vbs: \GameStg\GameData: Empty tag (tag "CODE" at offset 160991 of 161004 bytes)`.
`vpx-mcp verify pk.vpx` → `[crash] pk.vpx GameStg/GameData: Empty tag (tag "CODE" at offset 160991 of 161004 bytes)`.
Every MCP tool that opens the table fails the same way (`vpx_get_script`,
`vpx_get_rom_name`, `vpx_verify_table`, `vpx_list_game_items`,
`vpx_audit_table`, compatibility scan, …), because they all read through the
same `vpin` `GameData` reader.

**Root cause (verified by byte dump; see Appendix A).** The `GameData` stream
is a BIFF record list: `[u32 size][4-byte tag][data]`, where a string record
such as `CODE` has `size = 4` (tag only) followed by `[u32 strlen][bytes]`.
In the canonical file (`luci.vpx`, 280,240-byte stream) the string is followed
directly by the next record header (`TLCK` at 280,220, `ENDB` at 280,232). In
`pk.vpx` (161,004-byte stream) the `CODE` record declares `strlen = 121150` at
offset 39,829 and the text occupies 39,833…160,983, but there is one extra
byte `0x0A` at 160,983 before `TLCK` at 160,984. The stored script really ends
`\r\n` (bytes `…0D 0A`), so the length field is one short and the stray byte
is the last character of the script.

`vpin::vpx::gamedata::read` (`"CODE" => { len = get_u32…;
get_str_with_encoding…(len) }`) then calls `BiffReader::next()` at 160,983,
reads `size = 0x0000080A` and tag bytes `00 54 4C 43`; `decode_cstr` returns
an empty tag and `vpin-0.42.0/src/vpx/biff.rs:344` returns `Err("Empty tag")`.
Visual Pinball itself opens and runs this table, so the reader is stricter
than the producer.

**Fix.** Two layers, both wanted:

1. Upstream `vpin` (0.42.0 and 0.43.1 both have the strict walker): after
   reading a length-prefixed string record, skip up to 3 residual bytes when
   the next 8 bytes do not form a plausible record header (`size >= 4`,
   printable ASCII tag), and report a `GameDataCodeLengthResidual(n)` warning.
   Never silently drop script bytes: the script handed to callers must be
   `text[..len + residual]`.
2. In vpx-mcp, until upstream is released: a tolerant `GameData` read path
   (`src/native.rs`, or a small `src/gamedata_resilience.rs` used by the
   script/rom/inventory operations) that records the anomaly in the report
   instead of failing: `warnings: [{code: "gamedata.code-length-residual",
   offset: 160983, residual: 1}]`. `verify` must exit 0 with that warning, not
   `[crash]`.

**Acceptance.** `extractvbs pk.vpx` writes 121,151 bytes (text + the stray
`0x0A`); `vpx-mcp --verify-table pk.vpx` reports a valid structure and MAC (with bounded script-lint and geometry-preflight summaries)
with one warning; `vpx_get_script` returns the script with the warning;
extracting the same table after a canonical re-import produces no warning.

**Tests.** Generated fixture: take a generated fixture table, write `CODE`
with `strlen - 1` and the last byte after the string; assert
script/`verify`/`romname` succeed with the warning, and that a truncated
string still fails.

Affected code: `vendor/vpxtool/src/cli.rs` (`extractvbs`, `verify`,
`romname`), `src/backend.rs` (`Operation::*`), `src/server.rs` (`inspect`),
`src/native.rs`, any code calling `vpx::open(...)` / `read_gamedata()`.

### D2. `romname` is silent for VPMU tables

**Observed.** Original table → `acd_170h`. Converted table (`VPMU.Controller`,
`Const cGameName = "acdr_087h"`) → no output, exit 0. `vpx_get_rom_name` (MCP)
has the same behaviour because it calls the same command.

**Root cause.** `vpx-mcp romname` reaches
`vpxtool::indexer::get_romname_from_vpx` (`vendor/vpxtool/src/indexer.rs:782`),
which returns the extracted `cGameName` **only if `requires_pinmame(&code)`**
is true. `requires_pinmame` is “any non-comment line that contains the text
`loadvpm` and is not a `Sub LoadVPM(` definition”. The original LUCI script
matches it through `LoadVPM "03060000", "Sam.VBS", 3.54` (line 204); the
converted script has no `LoadVPM` line at all — it creates the controller
directly: `Set Controller = CreateObject("VPMU.Controller") :
Controller.GameName = cGameName` (line 207) — so the heuristic is false and
the name is discarded. (`extract_game_name` itself finds `acdr_087h` in
`Const cGameName = "acdr_087h"`, line 191.) `get_gamename_from_vpx`
(indexer.rs:794) already exists and reads `cGameName` regardless of
controller, but the command does not use it.

**Fix.** `romname` prints the name found by `get_gamename_from_vpx` and, in
`--json`, reports how it was found: `{rom: "acdr_087h", source: "cGameName",
controller: "vpmu", pinmame: false}`. A table with no ROM constant prints
nothing and exits 0 as today; a table with `cGameName` but no PinMAME usage
now prints the name. `vpx_get_rom_name` returns the structured result.
`controller` comes from C1.

**Tests.** Fixtures: VPinMAME script → `{rom: "t1_170h", controller: "pinmame",
pinmame: true}`; VPMU script → `{rom: "acdr_087h", controller: "vpmu",
pinmame: false}`; no-ROM script → empty.

### D3. `verify` prints no verdict on success

**Observed.** `vpx-mcp verify <85 MB table>` printed `[launch] <path>` and
exited 0 — no result line, no MAC statement. (The `[crash]` path did print a
message for `pk.vpx`, see D1.)

**Fix.** Print one summary line when the file is structurally valid and the
MAC/signature check ran: `[verify] <path> ok mac=<valid|absent|invalid>`, or
the JSON the MCP `Operation::Verify` already requests with `--json`
(`stored`/`computed` MAC). Exit codes: 0 valid, 3 findings, 4 unreadable.
Document what "valid" covers (structure + MAC, not runtime compatibility) in
[CLI_REFERENCE.md](CLI_REFERENCE.md).

### D4. `extract` prompts on stdin when the output folder exists

**Observed.** Re-extracting into an existing output directory without `-f`
hung for more than 300 s at 0 % CPU, waiting for an overwrite confirmation.
In an automated session this is a hang, not an error.

**Fix.** Without `-f`, exit 2 with
`output directory exists; pass --force to overwrite` (no prompt). With `-f`,
do not ask. Same rule for every embedded command that can prompt (`extract`,
`script edit`, `assemble`, …): when stdin is not a terminal, every prompt
becomes an error with the required flag in the message.

### D5. Misleading error when the .vpx is locked by another process

**Observed.** `romname` failed with `Failed to read metadata … The system
cannot find the file specified` while a previous `extractvbs` had the .vpx
open (sharing violation), and once while Visual Pinball had the table open.

**Fix.** Map sharing-violation / access-denied on open to
`cannot open <path>: file is in use by another process (Visual Pinball or
another VPXTool command running?)` with exit code 2, after a short retry
(3 × 200 ms). Mention the lock hazard in the `extractvbs` / `importvbs` help
and in [TROUBLESHOOTING.md](TROUBLESHOOTING.md).

### D6. Version banner and help do not describe this executable

**Observed.** `vpx-mcp --version` → `vpx-mcp 0.2.0-beta.1`; `vpx-mcp --help`
prints the upstream `Vpxtool` help only — no mention of vpx-mcp, the `--flag`
commands, the MCP server or the write gates. An agent reading `--help` sees
only the embedded VPXTool commands.

**Fix.** Print a short vpx-mcp header before the VPXTool command list (for
`--help`, `-h` and `help`): version of vpx-mcp and of the embedded VPXTool,
the three surfaces, where the full list is (`--capabilities`,
[CLI_REFERENCE.md](CLI_REFERENCE.md)), and the write-gate variables.
`help <vpxtool command>` stays as upstream.

---

## 3. Capabilities to add (P1)

Each item lists: why (from the session), the surface (MCP tool and/or
`--flag` CLI, following the conventions in [CLI_REFERENCE.md](CLI_REFERENCE.md):
one JSON document on stdout, diagnostics on stderr with a `VPX_…:` prefix,
exit 0/2/3/4, no-clobber output paths), and acceptance.

### C1. Describe the controller binding

**Why.** Before anything else the tool must say what kind of table it is
looking at: which controller object the script creates, whether VPinMAME
helpers are used, which ROM constant exists, which conversion markers are
present. Today this is scattered across `vpx_analyze_script_dependencies`
(COM activation hints), `vpx_get_rom_name` (D2), and the compatibility
scanner's conversion markers (`src/compatibility/script.rs`). The session
grepped for `CreateObject`, `LoadVPM`, `cGameName` by hand.

**Surface.** `vpx_describe_controller { path }` and
`vpx-mcp --describe-controller <table> [--json <file>]`.

**Result (sketch).**

```json
{
  "controller": "pinmame" | "vpmu" | "unspike" | "spike2vpx" | "padspike2" | "spike2" | "none" | "unknown",
  "evidence": [ { "line": 112, "text": "Set Controller = CreateObject(\"VPMU.Controller\")", "kind": "controller-create" } ],
  "rom": { "name": "acdr_087h", "source": "cGameName", "line": 41 },
  "pinmame_helpers": { "load_vpm": false, "vpm_init": true, "lines": [ ] },
  "conversion_markers": [ { "marker": "conversion-vpmu", "line": 9 } ],
  "script_includes": [ "core.vbs", "VPMKeys.vbs", "spike2.vbs" ],
  "system_hint": "spike3" | "sam" | "unknown",
  "system_hint_basis": "profile" | "rom-prefix" | "unknown"
}
```

* Controller detection reuses the marker table already in
  `src/compatibility/script.rs` (`unspike.controller`, `spike2vpx.controller`,
  `padspike2.vbs`, `vpmu.controller`, `spike2.vbs`) and the COM-activation
  scanner in `src/script_analysis.rs`. Many SAM scripts never name their
  controller object (the `LoadVPM` helper creates it in `core.vbs`): treat a
  non-comment `LoadVPM` call as PinMAME evidence with kind `loadvpm-call`,
  and `CreateObject("VPMU.Controller")` as VPMU evidence with kind
  `controller-create` (Appendix B).
* `rom` comes from the `cGameName` constant (same extraction as
  `get_gamename_from_vpx`) or, failing that, the `LoadVPM` ROM arguments.
* `system_hint` only from a controller profile (C4 / §6.3), a ROM-set
  directory, or a documented prefix rule; never guessed. Report
  `system_hint_basis` so the caller can see how weak the basis is.
* Read-only, lexical, no script execution; limits as in
  `vpx_analyze_script_dependencies`.

**Acceptance.** The four session scripts classify as: LUCI original →
`pinmame`, `acd_170h`, `load_vpm: true`; LUCI converted → `vpmu`,
`acdr_087h`, markers `[conversion-vpmu]`; AC/DC Remastered (fAthAwg) →
`pinmame`; Pokemon LE VPMU → `vpmu`.

### C2. Extract the script's device-symbol table

**Why.** The conversion is, mechanically, a renumbering: every numeric
argument of `Controller.Switch(n)`, `PulseSw n`, `SolCallback(n)`,
`Controller.Lamp(n)`, `Lampz.MassAssign(n)`, `Lampz.OnLamp(n)`, `SetLamp n`
had to be found, listed with its line and enclosing `Sub`, and rewritten.
The session ran regexes over 218 KB of script four times, by hand, with no
way to be sure nothing was missed. No existing tool returns arguments:
`vpx_search_script` is literal text search, `vpx_list_script_functions` lists
`Sub`/`Function` names only, `vpx_analyze_event_handlers` correlates handler
names, `vpx_analyze_script_dependencies` lists COM/sound/DOF/LoadVPM hints.

**Surface.** `vpx_extract_script_symbols { path, profile?, query?, offset?, limit? }`
and `vpx-mcp --script-symbols <table> [--profile <id>] [--json <file>]`.

**Result (sketch).**

```json
{
  "profile": "vpm-compatible",
  "counts": { "switch": 47, "pulse": 18, "driver": 16, "lamp": 94, "setlamp": 1, "gi": 0, "unresolved": 0 },
  "sites": [
    { "kind": "switch", "argument": 21, "access": "write", "line": 1934,
      "sub": "SolLFlipper", "pattern": "Controller.Switch(#) = True", "handler": null },
    { "kind": "driver", "argument": 19, "access": "register", "line": 812,
      "sub": "ACDC_Init", "pattern": "SolCallback(#) = string", "handler": "SolLFlipper" },
    { "kind": "lamp", "argument": 41, "access": "write", "line": 2401,
      "sub": "ACDC_Init", "pattern": "Lampz.MassAssign(#) = string", "handler": "l41" },
    { "kind": "switch", "argument": null, "expression": "sw", "line": 5001,
      "sub": "HitSomething", "pattern": "Controller.Switch(…) = True", "unresolved": true }
  ],
  "by_argument": { "switch": { "21": [ 1934, 2901 ] } }
}
```

* `profile` selects the API vocabulary. Ship at least `vpm-compatible`
  (`Controller.Switch`, `PulseSw`, `SolCallback`, `SolMask`, `Controller.Lamp`,
  `Lampz.MassAssign`, `Lampz.OnLamp`, `SetLamp`, `Controller.ChangedLamps`,
  `Controller.ChangedSolenoids`, `Controller.GI`) and a `plain-light` set
  (`light n.State`); the vocabulary must be a data table in the source, not
  matches scattered through the parser.
* `argument` is an integer literal only. Expressions, variables and
  arithmetic (`Controller.Switch(sw)`, `n + 1`) become `unresolved: true`
  with the expression text; never evaluated or guessed.
* `handler` is the literal right-hand side for registration forms
  (`SolCallback(n) = "Sub"`, `Lampz.MassAssign(n) = "lamp"`); whether the name
  exists is a C7 rule.
* Implementation: reuse the line/token scanner `scan_statements` / `Token`
  from `src/compatibility/script.rs` and the declaration table behind
  `vpx_list_script_functions`, or the `script-audit` AST of `vpin`. New module
  `src/script_symbols.rs`. Bounded: 8 MB script, default page 200 sites,
  `by_argument` limited to 5,000 keys. Read-only, lexical.
* `--script-symbols` also feeds C4 (`--device-map audit`) and the C7 rules,
  so the parser lives in one place.

**Acceptance.** LUCI original: 47 `switch`, 18 `pulse`, 16 `driver`, 94
`lamp`; every site has a line and an enclosing `sub`; `by_argument.driver`
holds the numbers registered by `SolCallback`. Converted file: 37 / 16 / 11 /
94. A fixture with `Controller.Switch(sw)` reports one unresolved site.

### C3. One-call object index with coordinates

**Why.** The mapping needs `(name, type, x, y)` for every item (1,156 in
LUCI). Today `vpx_list_game_items` returns names, types and references but
no positions, and `vpx_get_object_properties` / `vpx_get_game_item` are
per-index calls that explicitly never return full point arrays
([TOOL_REFERENCE.md](TOOL_REFERENCE.md)). The session wrote its own BIFF
parser over `GameStg/GameItem*` to get the positions. (`extract --only
'gameitems/<name>.json'` also returns geometry — one file per item — but
that is 1,156 extracts and is not an index.)

**Surface.** `vpx_export_object_index { path, types?, include_points?,
offset?, limit? }` and `vpx-mcp --object-index <table> [--types a,b,…] [--out <fresh.json>]`.

**Result (sketch).**

```json
{
  "table": { "path": "…", "sha256": "…", "width": 952.9, "height": 2117.6 },
  "counts": { "total": 1156, "returned": 1156, "by_type": { "Trigger": 60, "Light": 310, "Flipper": 2, "Primitive": 180 } },
  "items": [
    { "index": 13, "name": "Sw13", "type": "Trigger", "x": 55.10002, "y": 205.17308,
      "radius": 30.0, "rotation": 0.0, "layer": "0", "part_group": "Switches",
      "surface": "h130", "collections": [ "LampSw" ], "visible": false },
    { "index": 220, "name": "l41", "type": "Light", "x": 512.0, "y": 1040.5,
      "layer": "Lights", "part_group": "InsertLamps", "collections": [ "InsertLights" ], "visible": true }
  ]
}
```

* One row per game item with a uniform position definition per type: the
  object's pivot (`x, y`), plus type-specific size shorthand (`radius` for
  triggers, `width`/`height`/`angle` for lights/plungers/kickers, bounding
  box for primitives/ramps/walls). `include_points` adds the bounded point
  arrays of the supported types; if the point budget is exceeded the tool
  reports the omission instead of truncating silently.
* Collection membership comes from the existing collection catalogue so a
  caller can filter lamps vs switches by collection/part group.
* Bounded: default page 2,000 rows, maximum 20,000; 8 MB JSON ceiling;
  sorted by index. No image bytes, no meshes.
* Implementation: new `src/object_index.rs` reading through `vpin`'s
  expanded game items (the data `vpx_get_game_item` already uses); the
  position mapping per type is a single `match` on the `GameItem` enum so
  tests can cover every variant.
* The CLI writes the file to a fresh path (no-clobber) and prints the summary.

**Acceptance.** On LUCI: 1,156 rows; `Sw13` matches the
`gameitems/Trigger.Sw13.json` that `vpx-mcp extract --only` writes (centre
55.10002 / 205.17308); a `Light` row places `x,y` at the light centre;
`--types Trigger,Flipper` returns only those.

### C4. Device inventory contract and device map (plan / audit)

**Why.** The heart of the conversion is the join “Spike 3 device `N` ↔ table
object `Sw13`”. The session built that join with an ad-hoc Python script and
kept the result in notes no tool can check later. Nothing in vpx-mcp can
express, compute, store or validate such a mapping — and without it neither
the script before nor after can be checked (“does the script use the numbers
the map assigns?”, “is every mapped object still in the table?”).

**C4.1 Input: device inventory (`vpx-device-inventory-v1`).** Produced by
the emulator side (schema in §6.1). A JSON file: system id, ROM, and lists of
`switches`, `drivers`, `lamps`, optionally `gi` and `sounds`, each with a
device number, a manual reference (`8-SW-17`, `8-DR-5`, `1-LP-9`), a name, a
kind (`MACHINE_LAMP_RGB_R`, …), an optional role (`FLIPPER_LOWER_LEFT`,
`COIL`, `MOTOR`), and optional device-test coordinates on a named screen.
vpx-mcp treats it as opaque input: rooted path, SHA-256 recorded, never
edited by vpx-mcp.

**C4.2 Artifact: device map (`vpx-device-map-v1`).** See §6.2. Binds a table
(sha256), a script (sha256), an inventory (sha256) and a controller
description (C1) to a list of `device → object` rows with a `match` basis
(`explicit`, `position`, `manual`) and a confidence. Stored beside the table
or in `VPX_OUTPUT_ROOT`; vpx-mcp never writes it implicitly.

**C4.3 Tools.**

| Surface | Purpose |
| --- | --- |
| `vpx_plan_device_map { path, inventory, transform?, hints?, thresholds? }` / `vpx-mcp --device-map plan …` | Compute candidate rows: per kind, take inventory coordinates (when present), apply the affine screen ↔ table-units transform, propose the nearest object of an acceptable type (switch → trigger / hit target, driver → flipper / kicker / slingshot primitive, lamp → light / its collection). `hints` (`{ "switch.9": "LeftFlipper" }`) and explicit rows override. Output is a plan: candidates with distance, alternatives, `unresolved`, `ambiguous`. Never writes a map. |
| `vpx_validate_device_map { path, map }` / `vpx-mcp --device-map audit …` | Check a map against the table, the script symbols (C2) and optionally the inventory: mapped object missing; two devices on one object; object type mismatch; numbers used by the script but absent from the map; mapped numbers never used; devices without a row; stale table/script/inventory SHA-256; duplicate manual references. Findings carry stable codes; exit 3 when any exist. |

Plan result (sketch):

```json
{
  "system": "spike3", "rom": "acdr_087h", "inventory_sha256": "…",
  "transform": { "screen": "device-test", "a": 1.31, "b": 0.0, "tx": 12.5, "ty": -3.0, "rms_units": 14.2, "samples": 9 },
  "rows": [
    { "kind": "switch", "number": 9, "manual": "8-SW-25", "name": "Left Flipper Button",
      "object": "Sw9", "object_type": "Trigger", "distance_units": 6.4,
      "alternatives": [ { "object": "Sw109", "distance_units": 41.0 } ],
      "match": "position", "confidence": "high" }
  ],
  "unresolved": [ { "kind": "lamp", "number": 403, "reason": "no-coordinates" } ],
  "ambiguous": [ { "kind": "switch", "number": 22, "candidates": [ "Sw22", "Sw222" ] } ]
}
```

Rules: no silent guesses — unresolved and ambiguous rows stay in the plan
with a reason; thresholds are arguments with documented defaults; distance in
table units plus the alternative list make a weak match visible; the
inventory's screen name and coordinate convention are read from the inventory,
not assumed.

**Why in VPX MCP.** The artifact lives next to the table and references
table hashes; only tools that read the table (objects, script, symbols) can
keep it honest. The map turns “switch 21 is `Sw13`” into a reviewable fact
instead of a private note, and gives the rewritten script a second,
independent check (C7).

### C5. Image payload export by name

**Why.** The session needed the playfield texture (`images/ACDC-PF.webp`) to
check the object mapping visually. `vpx_list_images` and `vpx_image_catalog`
return metadata and explicitly no bytes; the embedded `images` command only
lists. The only way was the top-level `extract --only images/…` into a
directory (which also needed `-f`, see D4).

**Surface.** `vpx_export_image { path, name, out }` and
`vpx-mcp --export-image <table> --name ACDC-PF --out <fresh file>`.

* Writes exactly one image payload (decoded-to-stored bytes, not
  re-encoded) to a fresh path inside `VPX_OUTPUT_ROOT`; returns the file
  SHA-256, stored size and the catalog record (dimensions, import extension,
  linked state).
* Name match is ASCII case-insensitive, exact; ambiguous duplicates are
  refused (same rule as `vpx_compare_assets`).
* If the image has an external/linked state message, say so instead of writing
  a placeholder.
* Optional `vpx_export_images { path, query?, out_dir? }` for a named set;
  bounded count and total bytes.
* Tests: fixture table with a generated PNG image → round-trip file hash
  equals `vpx_image_catalog` payload hash.

### C6. Whole-script replacement without the 8 KB cap, and a structure diff

**Why.** The converted script is 225,275 bytes. The reviewed write path
`vpx_plan_full_script` is limited to 8,192 UTF-8 bytes for old and new script
each ([TOOL_REFERENCE.md](TOOL_REFERENCE.md)), so a conversion cannot use it;
`vpx_plan_script_edit` handles one exact fragment per plan; the session fell
back to `importvbs`, which writes without backup, plan or result document.
Review of a 225 KB rewrite also needs more than “first differing line”
(`vpx_compare_native`): it needs per-`Sub` change classes.

**Surface.**

* `vpx_plan_script_replace { path, script_file, expected_script_sha256?,
  expected_new_sha256?, simplify_whitespace? = false }` — a plan whose input
  is a rooted file (not an inline string), so size is bounded by the script
  limit (8 MB) rather than 8 KB; records both SHA-256 values, line counts,
  `Option Explicit` presence, and a summary of the lexical parse (declared
  subs/functions before/after). It plugs into the existing
  validate/approve/`vpx_apply_source_edit` transaction with backup.
  `vpx_plan_full_script` keeps its small-payload behaviour for tiny scripts.
  Also accept an optional `before` script file so the plan states
  “SHA-256 of the script being replaced” without needing the caller to have
  extracted it.
* CLI equivalents: `vpx-mcp --script-replace plan|apply --table <vpx> --vbs
  <file> …` (apply requires the same gates and backup as
  `vpx_apply_source_edit`; the plan prints the manifest, `--apply <id>`
  consumes it).
* `vpx_diff_script_structure { original_path, modified_path }` (and
  `vpx-mcp --script-structure-diff <a> <b>`): per `Sub`/`Function`/global
  block — `added`, `removed`, `changed`, `unchanged`, with changed line
  counts and the first differing line per block; plus the C2 symbol-table
  delta (`switch 21: 1934 → 1937`, arguments added/removed per kind). Bounded
  unified diff option (`--unified N`, max 500 KB) for the text.
* The embedded `importvbs` keeps working but gains `--dry-run` and a warning
  that it writes without backup; close the table first (D5).

**Acceptance.** Plan + apply of the 225 KB `vpmu.vbs` against a copy of LUCI
succeeds through the reviewed path and the re-extracted script hash equals
`sha256(vpmu.vbs)`; structure diff reports the 12 unchanged subs and the
changed `ACDC_Init`; a plan whose `expected_script_sha256` does not match the
table is refused with exit 3.

### C7. Conversion audit rules in the compatibility catalog

**Why.** A converted script fails in ways that are purely static: a
`SolCallback` naming a `Sub` that no longer exists, a `Controller.Switch(n)`
left on a system-invalid number, a `Lampz.MassAssign(n)` that points at a
table object that does not exist, VPinMAME helper calls left beside a
`VPMU.Controller`, a ROM constant that matches no installed ROM. The session
could only check these by running the table and reading the log.

**Where.** The compatibility catalog (`src/compatibility/catalog.rs`,
`src/compatibility/script.rs`, rule ids in `docs/COMPATIBILITY.md` and
[TOOL_REFERENCE.md](TOOL_REFERENCE.md) `vpx_list_compatibility_rules`
“all 41 IDs”). New rules follow the existing shape: id, domain, severity,
manual action text, evidence lines. They are lexical and static; severity
`warning`/`info` unless a rule is unambiguous.

| Rule id | Finds |
| --- | --- |
| `conversion-controller-mix` | `VPMU.Controller` / `Spike2VPX.Controller` / `UnSpike.Controller` present together with VPinMAME-only calls (`LoadVPM`, `vpmTimer`, `vpmSystemInit`, `VPinMAME` activation) that the new controller does not define |
| `handler-target-missing` | literal handler names in `SolCallback(n) = "…"`, `Lampz.MassAssign(n) = "…"`, `…_Hit` wiring that are not declared `Sub`/`Function` in the script or its includes |
| `device-range` | `Controller.Switch(n)`, `PulseSw n`, `SolCallback(n)`, `Controller.Lamp(n)` outside the range of the attached controller profile (§6.3) |
| `device-unmapped` | (only when a device map is supplied) device numbers used by the script that have no row in the map, or map rows never used |
| `lamp-target-missing` | a `Lampz.MassAssign`/`Lampz.OnLamp` name or a `SetLamp` target that is not a table light/collection name |
| `rom-constant-unresolved` | `cGameName` constant empty or still the source system's ROM while the controller is the conversion target (needs a controller profile or an expected-ROM hint) |
| `option-explicit-violation` (audit, not catalog) | run `vpx_audit_structured` / `vpx_audit_table` after the import and surface vpin's AST diagnostics in the conversion report; the session used a `cscript` compile attempt because vpx-mcp offered no such check |

Also extend `vpx_analyze_compatibility` output: a conversion table already
gets `conversion_markers`; add `conversion_summary` (controller before/after
when a `previous` script is supplied) so a conversion scan reads as such.

**Acceptance.** On the converted LUCI script: `conversion-controller-mix`
absent, `handler-target-missing` absent, `device-range` findings equal to the
numbers the profile does not define (none for a valid conversion). On
generated fixtures each rule fires exactly once with the expected line.

### Static VPMU/Spike convention audit rules (`--vpmu-audit`)

`vpx-mcp --vpmu-audit <table.vpx>` is a read-only, static lexical/profile
audit of the embedded script (never executed) with optional
`--profile <id|profile.json>`, `--exclude <rule>` (repeatable or
comma-separated), `--severity <rule>=warning|info|off`, `--json`, and
`--vpmu-audit --rules` (JSON rule table: id, default severity, title, why, fix
and cited source). A supplied profile overrides ROM matching; otherwise a
bundled/configured profile matching the script ROM is used. Every finding
carries a structured `rule`, `severity`, optional `line`, `message`, `title`,
`fix` and `source`; the additive report `summary` counts
`warning`/`info`/`other`/`total`/`excluded` while existing report fields stay
compatible. Rules that cannot run are listed in `rules_not_run` with a concrete
reason. Only warnings fail the command (exit `3`); clean or info-only is `0`,
invalid input `2`, execution/output error `4`.

| Rule id | Severity | Conservative evidence and behavior |
| --- | --- | --- |
| `missing-tilt-handler`, `missing-slam-handler` | warning | VPMU/Spike context only; lexical tilt/slam word check |
| `trough-recovery-absent` | warning | profile documents trough `rest_switches`/`switch_matrix` roles and the script references none and shows no lexical trough/ball-search recovery |
| `frametimer-per-frame` | info | existing `FrameTimer.Interval = -1` per-frame polling hint (kept) |
| `frametimer-polling-convention` | warning | `FrameTimer.Interval = -1` in a VPMU/Spike context when a matched profile or other script timer evidence (`PinAMETimer`, `vpmTimer`, `*_Timer`) establishes the timer convention; suggests PinAMETimer/event-driven timing |
| `display-mode-legacy-hidden`, `display-sidecar-missing`, `sidecar-script-present` | warning | existing display sidecar/hidden hints and `<table>.vbs` sidecar override warning |
| `rest-switch-polarity-hint` | info | existing literal assignment hint for profile rest-state switches |
| `rest-switch-polarity-inconsistent` | warning | existing both-True-and-False literal assignment check |
| `rest-switch-polarity-contradiction` | warning | when a profile `rest_switches`/`switch_matrix` entry documents an unambiguous expected state (`true`/`false`, `1`/`0`, `active-high`/`active-low`, `high`/`low`), literal assignments that all contradict it; electrical open/closed words are not guessed |
| `device-range` | warning | literal switch/pulse/coil/lamp number outside the matched profile's `ranges` (`switch`/`driver`/`lamp`); documented rest-state switches exempt |
| `profile-device-unused` | warning | profile-mapped switch number (`switch_matrix`/`rest_switches`) never referenced by the script; suppressed when the script has unresolved switch expressions |
| `switch-matrix-role-conflict` | warning | profile `switch_matrix` and `rest_switches` give different non-empty roles for one switch |
| `switch-matrix-alias-conflict` | warning | literal numeric `Const` switch aliases map one alias to multiple numbers or give one documented switch several aliases (switch-like alias names only) |
| `switch-matrix-handler-conflict` | warning | two distinct procedure blocks assign literal True/False to one profile-mapped switch |
| `shooter-lane-switch-range` | warning | shooter/plunger/lane table Trigger or `*_Hit`/`*_UnHit` handler references a literal switch outside the profile switch range (rest-state exempt) |
| `shooter-lane-switch-coil-lamp` | info | shooter-lane handler switch number also appears as a coil/driver or lamp and nowhere else as a switch; message cites the coil/lamp line |
| `missing-handler` | warning | literal `SolCallback`/`SolMask`, `Lampz.OnLamp` or event registration names a procedure not declared in the script |
| `missing-switch-assignment` | info | literal switch in the profile switch range referenced without any literal `Controller.Switch(n) = True/False` assignment |
| `missing-coil-handler` | info | coil in the profile driver range registered with only empty literal `SolCallback` handlers |
| `signature-note` | info | profile `signature_notes` name matches a declared procedure or registered callback |

Profile `rest_switches` also accept an optional cited `polarity` string
(backward compatible; empty means unknown), consumed by
`rest-switch-polarity-contradiction` and the hint messages. Alias, polarity
and matrix checks use only literal profile data and literal VBScript
declarations; unresolved expressions are never evaluated.

### C8. `--capabilities`: a task → surface map for agents

**Why.** An agent that cannot list MCP tools sees `extractvbs`, `ls`,
`romname` … and concludes that is vpx-mcp. The session did exactly that and
missed `vpx_get_script`, `vpx_search_script`, `vpx_get_object_properties`,
`vpx_audit_structured`, the whole planning/apply machinery.

**Surface.** `vpx-mcp --capabilities [--json]` prints one screen: the
surfaces (MCP server, `--flag` CLI, embedded VPXTool passthrough), the write
gates, and a task table such as:

| Task | MCP tool | CLI | Embedded VTXTool |
| --- | --- | --- | --- |
| read the embedded script | `vpx_get_script` | — | `extractvbs` / `script show` |
| read an image payload | `vpx_export_image` | `--export-image` | `extract --only images/…` |
| object positions | `vpx_export_object_index` | `--object-index` | `extract --only gameitems/…json` |
| controller and ROM | `vpx_describe_controller` | `--describe-controller` | `romname` |
| script device numbers | `vpx_extract_script_symbols` | `--script-symbols` | — |
| replace the whole script | `vpx_plan_script_replace` → `vpx_apply_source_edit` | `--script-replace` | `importvbs` (no backup) |
| verify structure | `vpx_verify_table` | `--verify-table` | `verify` |

Generate the table from the tool registry where possible (tool name,
description, profile) so it cannot drift; keep the CLI column as static text.
Also add it to [CLI_REFERENCE.md](CLI_REFERENCE.md) and [WHAT_CAN_I_DO.md](WHAT_CAN_I_DO.md).

### C9. Labelled backup before a conversion

**Why.** Before touching the table the session copied it by hand
(`Tables-Backup\… (SAM acd_170h).vpx`). vpx-mcp has backups
(`vpx_list_backups`, `vpx_inspect_backup`, `vpx_restore_backup`,
`VPX_OUTPUT_ROOT`), but no command to take one on demand with a label, and
the embedded `importvbs` takes none at all.

**Surface.** `vpx_create_backup { path, label }` and
`vpx-mcp --backup-create <table> --label "pre-conversion (SAM acd_170h)"`.

* Copies the table into `VPX_OUTPUT_ROOT` under a name derived from the label
  and the source SHA-256; refuses to clobber; prints the backup path, source
  and backup SHA-256, and the full backup record (`vpx_inspect_backup`
  shape) so a later `vpx_restore_backup` can consume it.
* Read-only with respect to the tables root; no write gate needed beyond
  `VPX_OUTPUT_ROOT` being set (same as other output-writing commands).
* Round-trip test: create backup → copy is byte-identical → list shows it.

### C10. Extend `--doctor` for the conversion environment

**Why.** Half the session's setup friction was environment discovery: player
executable, `%APPDATA%\VPinballX\10.9\vpinball.log`, `scripts\core.vbs` and
`VPMKeys.vbs`, the ROM set (`roms\…`), the table's `.ini`/`.nix` layout for
the ScoreView, the `ctrl://VPMU/display?id=0` source. `--doctor` already
reports readiness, tool profile and embedded VPXTool version; the session
found the rest by trial.

**Surface.** extend `vpx-mcp --doctor [--json]` output with a
`conversion_environment` object:

```json
{
  "player": { "found": true, "path": "…\\VPinballX_BGFX64.exe", "version": "10.9.0 …", "source": "VPX_PLAYER_EXE | VPinballX.ini | cabinet probe" },
  "log": { "path": "…\\VPinballX\\10.9\\vpinball.log", "exists": true, "mtime": "…" },
  "script_roots": [ { "alias": "app", "path": "…\\scripts", "core_vbs": true, "vpmkeys_vbs": true } ],
  "roms": { "root": "…\\roms", "entries": 412, "vpmu_roms": 3 },
  "plugins": { "vpinmame": true, "vpmu": true },
  "nvram": { "root": "…\\PinMAME\\nvram", "source": "player_pinmame" },
  "table_layouts": [ { "table": "…", "ini": "…", "scoreview_rect": [2260, 0, 3440, 760], "sidecar_script": { "file": "Table.vbs", "bytes": 1234, "sha256": "…" } } ],
  "notes": [ "no VPX_SCRIPT_ROOTS set; effective-script resolution will use embedded text only" ]
}
```

Scanning the tables folder for `.ini`/`.nix` sidecars is bounded (first table
or all with `--deep`). A sidecar `<table>.vbs` is reported as `sidecar_script`
on the table layout and in `notes`, because Visual Pinball loads it instead of
the embedded script. No writes.

### C11. Script renumbering plan from a device map

**Why.** The conversion's core rewrite was a private anchor-checked text
transform over the embedded script. With the C2 symbol table and the C4 device
map available, the mechanical part — rewriting device numbers — can be planned
and reviewed without hand regexes.

**Surface.** `vpx_plan_script_renumber { path, map, script_file }` and
`vpx-mcp --script-renumber plan <vpx>|--table <vpx> --map <file> --out <fresh
script> [--json <fresh report>]`. `script_file`/`--out` is a fresh output script
path (relative to `VPX_OUTPUT_ROOT` for MCP, explicit for CLI) that must not
exist; the table is only read.

**Old→new contract (fails closed).**

* The map's `table.sha256` must equal the table file's SHA-256; its optional
  `script_sha256` must equal the current decoded script SHA-256 (`null` skips
  the check and is noted). Duplicate `(kind, number)` rows are refused.
* The current script is scanned with the `vpm-compatible` vocabulary. Any
  unresolved expression argument in a renumbered kind (`controller.Switch`,
  `PulseSw`, `SolCallback`, `SolMask`, `Controller.Lamp`, `Lampz.MassAssign`,
  `Lampz.OnLamp`, `SetLamp`) is refused; nothing is evaluated or guessed.
* Device-map kinds map to script kinds: `switch` ← `switch`/`pulse`, `driver` ←
  `driver`, `lamp` ← `lamp`/`setlamp`. GI and event registrations are outside
  the map and stay untouched.
* For each map row `{kind, number: new, object}`, the old number is anchored by:
  (1) the row's optional `old_number` field; otherwise (2) every compatible
  site whose literal registered `handler` equals `object` (ASCII
  case-insensitive); and (3) the trailing decimal digits of `object` when a
  compatible site uses that number. If the anchors yield more than one old
  number the row is ambiguous and refused; rows with no anchor in the current
  script are unused and noted.
* Every mapped-kind site's old number must have exactly one row; a missing row
  is an unmapped-site refusal. Two rows may not target the same old number or
  the same new number (non-unique targets are refused).
* At least one site must actually change number (zero changes is refused).
* Only the integer literal tokens at the matched sites are rewritten; all other
  decoded text and line endings are preserved, and the fresh file is written as
  UTF-8 (a Latin-1 table script is decoded and re-encoded as UTF-8). The output
  path may not be the table's own `<table>.vbs` sidecar, which Visual Pinball
  would load instead of the embedded script. `PulseSw 22 + 1` and other
  expressions are refused as unresolved rather than rewritten in part, and
  every API site in a compound statement is checked. The rewritten script is
  re-scanned to verify every mapped-kind argument, then written to the fresh
  file. The report contains `mappings`, `changes`, the C6 `structure` diff (with
  `symbols`) and the mirrored `symbol_delta` (computed from the full site list,
  not a page); `applied` and `runtime_tested` are always false.
* CLI exit codes: `0` plan written, `3` refused mapping (nothing written), `2`
  invalid input, `4` execution/output error (including an existing output).

**Fragment CLI parity.** `--script-edit plan --table <vpx> --old-text <text>
--new-text <text> [--expected-source-sha256 H] [--json <fresh plan>]` and
`--script-edit apply --table <vpx> --plan <plan.json> --approve` mirror
`vpx_plan_script_edit` and the reviewed source-write apply path (backup,
digest re-verification, write gates), complementing `--script-replace`.

---

## 4. Runtime session worker and log access (P2, CLI only, opt-in)

**Policy first.** The MCP server never launches Visual Pinball, PinMAME or a
table script ([docs/README.md](README.md), [RUNTIME_VALIDATION.md](https://github.com/ajbergh/vpx-mcp/blob/main/internal/RUNTIME_VALIDATION.md)).
The embedded upstream `capture` and `frontend` commands already “involve a
player; outside the MCP server's guarantee” ([CLI_REFERENCE.md](CLI_REFERENCE.md)).
The following stays in that class: **CLI-only, never an MCP tool**, opt-in via
`VPX_ENABLE_PLAYER_SESSION=1`, and its output is a receipt (data), not a
certification. It exists because observing a conversion (does the emulator
start, does the LCD change, do switch frames reach the game?) is part of the
workflow and was the most manual part of the session.

### R1. `vpx-mcp --player-session`

**Surface.** `--player-session --request <session.json> [--json <fresh receipt>]`,
request schema:

```json
{
  "schema_version": 1,
  "table": "tables/AC-DC LUCI … v1.3.vpx",
  "candidate_sha256": "…",
  "effective_script_sha256": "…",
  "player": { "exe": "D:/VPinballX-10.9.0/VPinballX_BGFX64.exe", "build": 7328 },
  "keys": {
    "insert_coin": 6,
    "start": 2,
    "flipper_left": 42,
    "flipper_right": 54,
    "plunger": 57
  },
  "key_delivery": "postmessage",
  "rom": "acdr_087h",
  "steps": [
    { "id": "boot", "kind": "wait_log", "pattern": "acdr_087h", "timeout_ms": 30000 },
    { "id": "attract", "kind": "wait", "ms": 5000 },
    { "id": "coin1", "kind": "key", "name": "insert_coin", "hold_ms": 80 },
    { "id": "coin2", "kind": "key", "name": "insert_coin", "hold_ms": 80 },
    { "id": "start", "kind": "key", "name": "start", "hold_ms": 80, "delivery": "sendinput" },
    { "id": "flip_l", "kind": "key", "name": "flipper_left", "hold_ms": 400 },
    { "id": "lcd1", "kind": "capture", "window": "scoreview", "frames": 10, "every_ms": 1000, "out": "lcd", "format": "jpeg", "max_width": 800 }
  ],
  "stop": { "max_seconds": 120, "mode": "close", "close_wait_ms": 5000 }
}
```

`player.build` is the numeric 10.9 player build (minimum 7328; newer builds
are accepted). The `keys` map is required for key steps: names are the
request's own actions and values are PC set-1 scancodes read from the player's
key configuration. A copy-ready default map (coin = key 5 scancode 6, start =
key 1 scancode 2, flippers = Left/Right Shift scancodes 42/54, plunger = Space
57) is printed by `vpx-mcp --player-session --keymap-example`; replace values
when the player uses custom bindings. Table paths follow the shared rule:
absolute paths are used as given, relative paths resolve against
`VPX_TABLES_ROOT` when set (otherwise the current directory), and a missing or
non-`.vpx` table fails validation before the player launches.

Behaviour:

* Launch `<player> -Play <table>` (exact argument form verified by the
  session), record pid and start time, never guess the window: resolve the
  player window by pid.
* `key` steps use the table's key codes; the session's codes (coin 5, start 1,
  left flipper 37, right flipper 39) come from a named key map in the request,
  not from VPX MCP defaults. Delivery defaults to `sendinput` (`SendInput`
  scancodes after focusing the player window) and can be set per step with
  `delivery` or for the whole request with `key_delivery`; `postmessage` posts
  `WM_KEYDOWN`/`WM_KEYUP` to the resolved player window without activating it.
  **Neither delivery mode guarantees the player is the foreground window**; a
  fallback such as an in-script key driver may still be needed in a locked or
  remote session.
* `wait_log` and `wait_window` steps poll the log file (R2) and the process.
  Script/runtime errors from the log become `steps[].failed` with the text.
  Each `wait_log` match consumes the matched line and advances a persistent
  per-session byte cursor; repeating the same pattern waits for successive
  occurrences instead of matching the same line again. Step results report
  `log_offset`, `log_line` and `log_consumed`.
* `wait` steps (`{ "kind": "wait", "ms": 30000 }`) delay without captures,
  fake key presses or PNG volume; they count as planned observations.
* `capture` steps save PNG or JPEG files (optional `format` and `max_width`)
  into a fresh output folder. Sidecar/window rectangles are resolved through
  the resolved table path; every capture reports `basis` (`sidecar`, `window`,
  `desktop`, `desktop-fallback` or `explicit`), `rect`, actual `width` and
  `height`, `bytes`, `format` and `sha256`, and a desktop fallback is explicit
  in both the capture and the notes. Comparison metadata is carried separately
  for `vpx_compare_screenshots` as before.
* Key step results report the action name, actual scancode and delivery mode.
* Early player exits include the resolved table path, actual command line,
  working directory, exit code and bounded stdout/stderr tails in the report,
  notes and the failing step detail.
* Table-side script file I/O failures in the session log window are parsed
  into `script_file_io_failures` (`offset`, attempted `path`, `error`, `text`)
  and summarized in `notes`; `--player-log` also marks `file-io-error` key
  lines with the attempted path.
* A missing/relative table is validated before launch; invalid relative paths
  fail with exit `2` naming the resolved path and the shared path rule.
* Optional `self_driver` (inline VBScript ≤64 KiB) or `self_driver_file`
  (relative to the session output root) runs a fresh working table copy under
  `<out-root>/self-driver/` with a `<copy>.vbs` sidecar containing the effective
  base script (existing sidecar if present, else embedded) plus the snippet;
  table-local `.ini`/`.nix`/`.directb2s` siblings are copied and the source
  table is never written. Report/receipt `self_driver` records paths, bytes and
  digests, and self-driver/switch sessions are `diagnostic_replay` rather than
  `replay_verified`. A `switch` step (`number` 0–1023, `state` bool) records a
  planned input event (`switch.<n>`, `planned: true`); actual
  `Controller.Switch` injection must be implemented by the attached driver
  snippet.
* Bounded `runtime_errors` summarize script/runtime/timer/object failures from
  the session log window, and `state_observations` come only from explicit
  self-driver markers `VPX_MCP_STATE {"ball":"in_play","trough":3}` or
  `VPX_MCP_STATE ball=in_play trough=3`. `--player-log` also reports
  `runtime-error` and `file-io-error` key lines (with attempted path for file
  I/O failures).
* Stop: `stop.mode` selects `kill` (default, legacy `kill_on_exit: true`),
  `close` or `leave` (`kill_on_exit: false` stays `leave`). `close` posts
  `WM_CLOSE` to the resolved player window and waits `close_wait_ms` (default
  5000, max 60000) so the player can commit NVRAM (`Spike 3: nvram: power
  down`); if the player does not exit or no window is resolved, the session
  falls back to kill. The report and receipt record `stop` (`requested`,
  `path`, `close_sent`, `killed`, `exited_by_itself`, `close_wait_ms`).
* NVRAM evidence: with an explicit `nvram` file path or a `rom` (otherwise
  resolved from the table script), the session records the file's path,
  resolution source and size/SHA-256 before and after the run, plus `changed`
  and `state`. The path is resolved like `--doctor` (`VPX_NVRAM_DIR`, the
  player's PinMAME `nvram` folder, `PinMAMEPath` in `VPinballX.ini`,
  `%APPDATA%\VPinballX`). The digest reads raw bytes only — never written,
  parsed or claimed as a format — so PinMAME NVRAM files and VPMU `.nv` files
  are covered without using the PinMAME-only embedded `nvram` command.
* After `max_seconds`, request end or process exit, report the exit code, stop
  path, NVRAM evidence and the log tail.
* Emit a receipt in the shape `--runtime-receipt` already validates (R4).

**Not included:** navigating menus, editing, any automation of table logic.
No MCP tool exposes this command.

### R2. `vpx-mcp --player-log`

`--player-log [--follow] [--settle-ms N] [--filter <regex>] [--from <offset>] [--since-last <text>] [--json]`.

* Defaults to `%APPDATA%\VPinballX\<build>\vpinball.log` (value from C10),
  overridable with `--file`.
* Returns new lines since offset with byte offset bookkeeping (the session
  did `FileStream`/offset reads by hand), plus extracted key lines:
  script/runtime errors with line numbers and columns (`line_number`, `column`;
  including `Runtime error on line N, col C:` / `Compile error on line …`),
  controller start / ROM name, NVRAM restore/commit (including `Spike 3: nvram:`
  lines), emulator frame traffic (`0x40`/`0x41` node frames and `Spike 3: node:`
  lines from VPMU, “Late flip”). Key-line patterns are a data table; unknown
  lines pass through when selected by `--filter`.
* `--since-last <text>` (alias `--session <text>`) windows an accumulating log
  across sessions: the window starts after the last complete line containing
  the marker (the marker line itself is excluded). The marker is a literal
  ASCII case-insensitive substring of 1–256 characters with no line breaks,
  searched in the last 8 MiB extended back to the previous line boundary so a
  marker line crossing it is found, and a marker on the final unterminated
  line starts the window at the end of the file. It cannot be combined with `--from`
  (invalid input, exit 2). A missing marker reports `marker_found: false` and
  falls back to offset 0. The marker is resolved once at call start and
  `--follow` continues from that effective start (a later rotation still
  restarts from 0). The report names the requested `from_offset`, effective
  `window_start`, `since_last` and `marker_found`.
* `--follow` exits on timeout or when the player process exits.

### R3. Window-scoped capture

Extend `capture` (and R1 `capture` steps) with `--window playfield|scoreview|lcd|dmd|desktop`:

* `playfield` stays the current behaviour.
* `scoreview`/`lcd` capture the separate window described by the table's
  `.ini`/`.nix` sidecar (C10 knows the rectangle; the session used
  2260,0–3440,760 on a 3840-wide desktop); fall back to the desktop region
  when window capture is not available for the renderer.
* `desktop` is the whole primary screen, as the session did with
  `CopyFromScreen`.
* Always record the capture metadata the `vpx_compare_screenshots` path
  expects (camera, render settings, lighting state) or explicitly `null`.

### R4. Receipt hand-off

`--runtime-receipt` (`src/runtime_receipt.rs`) already validates
`{scenario, receipt}` with steps, deadlines and observations. Align R1's
receipt with that schema (source `player`, candidate and script SHA-256,
player build, platform, per-step results with timestamps, plus the optional
`stop` path record and `nvram` before/after size and SHA-256 evidence) so the
existing `--evidence-check` and receipt validation work unchanged. The
importer validates and reports `stop` and `nvram` as data; a mock or
self-reported receipt stays rejected as evidence exactly as today.

---

## 5. The conversion session with these changes

Assumes `VPX_TABLES_ROOT`, `VPX_OUTPUT_ROOT`, `VPX_SCRIPT_ROOTS` set, writes
gated. `T` is the table's rooted path.

```powershell
# 0. environment and table identity
vpx-mcp --capabilities
vpx-mcp --doctor --json > doctor.json

# 1. what is this table, what will it become
vpx-mcp --describe-controller $T --json controller.json
#   { controller: "pinmame", rom: acd_170h, pinmame_helpers.load_vpm: true, system_hint: "sam" }
vpx-mcp --backup-create $T --label "pre-conversion (SAM acd_170h)" --json backup.json

# 2. read side: text, symbols, geometry, media
vpx-mcp script show $T > luci.vbs                       # or vpx_get_script
vpx-mcp --script-symbols $T --profile vpm-compatible --json before.symbols.json
vpx-mcp --object-index $T --out objects.json
vpx-mcp --export-image $T --name ACDC-PF --out pf.webp
vpx-mcp --script-symbols $T --json remastered.symbols.json   # on the target reference table

# 3. game side: inventory exported by the emulator project (Kiki/profilegen → §6.1)
#    acdr_087h.inventory.json : 85 switches, 27 drivers, 184+ lamps, device-test coordinates

# 4. join table objects and game devices
vpx-mcp --device-map plan $T --inventory acdr_087h.inventory.json \
        --sample switch.9=Sw9 --sample switch.22=Sw22 --json map.plan.json
#    review rows/unresolved/ambiguous; add --hint kind.number=Object for rows a
#    human decides; a human accepts the rows they trust by writing map.json
vpx-mcp --device-map audit $T --map map.json            # after writing the accepted map

# 5. author the new script outside vpx-mcp (the LLM/Python work is unchanged)
#    → vpmu.vbs (225,275 bytes)

# 6. reviewed replace + structure review + audits
vpx-mcp --script-replace plan --table $T --vbs vpmu.vbs --json replace.plan.json
$env:VPX_ENABLE_MCP_WRITES = "1"
$env:VPX_ENABLE_SOURCE_WRITES = "1"
vpx-mcp --script-replace apply --table $T --plan replace.plan.json --approve
vpx-mcp --script-structure-diff luci.vbs vpmu.vbs --json diff.json
vpx-mcp --script-symbols $T --json after.symbols.json
#    the script digest now differs from the map's on purpose: say so
vpx-mcp --device-map audit $T --map map.json --expect-converted
vpx-mcp --verify-table $T --json > verify.json
#    the C7 rules live in the conversion audit, not in the compatibility catalog
vpx-mcp --conversion-audit $T --json conversion-audit.json
# compatibility scan (stdin request, HOW_TO.md “Scan compatibility offline”)
$scan = @{schema_version=1; path='AC-DC LUCI … v1.3.vpx'; profiles=@(@{id='desktop'; player_build=7328; platform='windows'; application_root='app'; preferences_root='prefs'}); limit=40} | ConvertTo-Json -Depth 6
$scan | vpx-mcp --analyze-compatibility > compat.json

# 7. run (CLI only, opt-in): keys, LCD frames, log key lines, receipt
$env:VPX_ENABLE_PLAYER_SESSION = "1"
vpx-mcp --player-session --request session.json --json run.report.json --runtime-request run.receipt.json
vpx-mcp --player-log --json log.json
vpx-mcp --runtime-receipt < run.receipt.json
```

Notes on the commands above, so the script can be followed literally:

* `--device-map plan|audit` takes the table positionally or as `--table <vpx>`;
  `--expect-converted` turns the `stale-script` finding into a note because the
  script digest difference *is* the conversion, and the symbol cross-check then
  runs against the current script. Without the flag a changed script is still a
  finding.
* `--verify-table … --json` is a flag; redirect its output (`> verify.json`).
  A remaining `<table>.vbs` sidecar is reported as `sidecar_script` in the JSON
  and warned on stderr; the sidecar also overrides the embedded script after
  `importvbs` and `--script-replace apply`, which warn with
  `VPX_SIDECAR_SCRIPT_WARNING`.
* `--player-session --json` writes the session report (step results, timestamps,
  log tail, receipt); `--runtime-request` writes the `{schema_version, scenario,
  receipt}` document `--runtime-receipt` reads, so the receipt is handed over
  without rebuilding it. The scenario is built from the *request's* planned
  steps and times, never from what the session observed.
* `--player-log` and `--window-capture` also take `--json <fresh file>`; they
  never overwrite an existing path.
* `extractvbs` refuses a non-interactive default sidecar write unless `-o/--output-dir`, an explicit `.vbs` target or `--allow-sidecar` is given, and warns with `VPX_EXTRACTVBS_SIDECAR_WARNING` when writing `<table>.vbs` beside the table.
* Script lint can gate on new findings with `--script-lint <table> --baseline lint.baseline.json`; use `--script-lint --json lint.baseline.json` once to create the baseline. Local controller profiles and inventories can be supplied with `VPX_CONTROLLER_PROFILES`, `--profile-file`, `--inventory` and `--device-map`.

MCP-tool equivalents for the same steps use `vpx_describe_controller`,
`vpx_extract_script_symbols`, `vpx_export_object_index`, `vpx_export_image`,
`vpx_plan_device_map`, `vpx_validate_device_map`, `vpx_plan_script_replace`,
`vpx_diff_script_structure`, `vpx_verify_table`, `vpx_analyze_compatibility`
and the existing transaction tools. Step 7 stays CLI-only.

What is still done by the caller (not in scope for vpx-mcp): deciding the
mapping in ambiguous cases, writing the new script, judging whether the
observed LCD frames mean the game actually runs.

---

## 6. Data contracts

All three schemas live in `schemas/` beside the existing schema files and
follow the same conventions (`schema_version` integer, `deny_unknown_fields`
in Rust, rooted relative paths where a path is accepted).

### 6.1 `schemas/device-inventory-v1.schema.json` (input, produced outside)

```json
{
  "schema_version": 1,
  "system": "spike3",
  "rom": "acdr_087h",
  "source": { "project": "kiki", "generator": "tools/profilegen/build_inventory.py",
              "profile": "AC_DC_REMASTERED/0.87.0", "generated": "2026-12-20T00:00:00Z" },
  "screens": [
    { "id": "device-test", "width": 1024, "height": 1024,
      "note": "normalised 0..1, origin top-left; from ui_profile_firmware.json" }
  ],
  "switches": [
    { "number": 9, "manual": "8-SW-25", "name": "Left Flipper Button",
      "node": 8, "index": 23, "role": "flipper_lower_left", "wired": true,
      "position": { "screen": "device-test", "x": 0.271, "y": 0.665 } }
  ],
  "drivers": [
    { "number": 3, "manual": "8-DR-5", "name": "Left Flipper", "node": 8, "index": 5,
      "role": "coil", "position": { "screen": "device-test", "x": 0.30, "y": 0.74 } }
  ],
  "lamps": [
    { "number": 1, "manual": "1-LP-0", "name": "Coin Enable", "node": 1, "index": 0,
      "kind": "digital", "position": null }
  ],
  "gi": [],
  "sounds": []
}
```

* One entry per device record; `number` is the number the script's controller
  API takes (the index the emulator accepts), `manual` the manual reference,
  `kind`/`role` free-form lower-case strings.
* `position` is optional per device; when absent the device is `unresolved` for
  position matching and needs a hint.
* Coverage note from the source of this data (AC/DC Remastered 0.87.0): the
  master table has 101 switches, 27 drivers and 960 lamp records, the initial
  inventory exposes 85 wired switch candidates, 27 drivers and 184 base
  machine lamps. The schema has no field for "device exists in the emulator
  but is not in this inventory": `complete: false` plus a `notes` string is
  enough for vpx-mcp to report the gap rather than assume coverage.
* vpx-mcp never produces this file; the exporter is the emulator project's job
  (Kiki's `build_inventory.py` already emits the switch/driver/lamp data and
  `extract_device_layout.py` the device-test positions; adding `--json`
  following this schema is a small change there).

### 6.2 `schemas/device-map-v1.schema.json` (artifact)

```json
{
  "schema_version": 1,
  "table": { "path": "tables/AC-DC LUCI … v1.3.vpx", "sha256": "…" },
  "script_sha256": "…",
  "controller": "pinmame",
  "inventory_sha256": "…",
  "system": "spike3", "rom": "acdr_087h",
  "transform": { "screen": "device-test", "a": 1.31, "b": 0.0, "tx": 12.5, "ty": -3.0,
                 "samples": 9, "rms_units": 14.2 },
  "rows": [
    { "kind": "switch", "number": 9, "manual": "8-SW-25", "name": "Left Flipper Button",
      "object": "Sw9", "object_type": "Trigger", "position": [ 55.1, 205.17 ],
      "match": "position", "confidence": "high", "distance_units": 6.4,
      "note": "" }
  ],
  "accepted_by": "human: reviewer note or empty",
  "generated_by": "vpx-mcp --device-map plan (0.2.0-beta.1)"
}
```

* `rows` is the authority; `unresolved`/`ambiguous` lists from a plan are not
  carried into the map — an incomplete map is simply a map with fewer rows
  (the audit reports missing devices).
* A row may carry the optional `old_number` (C11): the source-system device
  number the current script uses for that object, for renumbering when the
  script symbol table has no handler or numeric object-name anchor.
* `script_sha256` may be `null` for a not-yet-converted table; the audit then
  skips the "script uses numbers" cross-check and says so.
* `transform` makes the position basis reproducible; `match` tells a reviewer
  whether a human decided the row (`explicit`), it came from coordinates
  (`position`) or from a manual note (`manual`).

### 6.3 `schemas/controller-profile-v1.schema.json` (static knowledge, shipped in `data/`)

The numbering knowledge belongs in a profile file, not in code: which
controller object the system uses, what its switch/driver/lamp ranges are, and
which script API vocabulary it accepts. A profile is small and reviewable:

```json
{
  "schema_version": 1,
  "id": "spike3-acdc-087",
  "system": "spike3",
  "rom_family": [ "acdr_087h" ],
  "controller": "vpmu",
  "api_profile": "vpm-compatible",
  "ranges": { "switch": [ 1, 101 ], "driver": [ 1, 27 ], "lamp": [ 1, 960 ] },
  "manual_prefixes": { "switch": "SW", "driver": "DR", "lamp": "LP" },
  "switch_matrix": {
    "system": "spike3",
    "sources": [ "Transformers LE field report (docs/ROADMAP.md FR-16)" ],
    "notes": "cited per-system switch semantics; unsourced spike2.vbs numbers or core.vbs callbacks are not guessed",
    "entries": [
      { "number": 11, "role": "eos", "polarity": "", "note": "rest-state switch; electrical polarity needs a source", "source": "Transformers LE field report (docs/ROADMAP.md FR-16)" }
    ]
  },
  "rest_switches": [
    { "number": 11, "role": "eos", "source": "Transformers LE field report (docs/ROADMAP.md FR-16)" }
  ],
  "signature_notes": [
    { "name": "SolAutoPlunger", "signature": "(p, e)", "kind": "callback", "source": "docs/ROADMAP.md FR-06" }
  ],
  "sources": [ "Kiki AC_DC_REMASTERED/0.87.0 machine_profile.c", "VPMU src/spike3/README.md" ],
  "notes": "numbers are the controller API indices; manual references are evidence, not the key"
}
```

* Shipped profiles live in `data/controller-profiles/` and are listed by a new
  `vpx-mcp --list-controller-profiles` (or part of `--capabilities`). Only
  profiles with a cited source belong there. `system` ids are free-form but
  documented in the file.
* `--script-symbols --profile`, `--describe-controller`, the C7 `device-range`
  rule and `--device-map` all take a profile id; without one they use what the
  controller description found and say `system_hint_basis: "unknown"`.
* Local controller profiles are loaded without changing the application bundle
  by setting `VPX_CONTROLLER_PROFILE` (one JSON file) or
  `VPX_CONTROLLER_PROFILES` (platform path list of files or directories of
  `*.json`), or by passing `--profile-file`/`profile_file` (relative to
  `VPX_ASSETS_ROOT` for MCP). They use the same cited-source contract; duplicate
  ids are refused. A starter file is
  [`examples/controller-profiles/custom-profile.example.json`](../examples/controller-profiles/custom-profile.example.json).
  Device inventories keep the normalized `vpx-device-inventory-v1` shape from
  §6.1 (`schemas/device-inventory-v1.schema.json`) and are consumed by
  `vpx_plan_device_map`, `vpx_validate_device_map` and `--conversion-audit`
  (`--inventory`, with `--device-map` for `device-unmapped`). `rules_not_run`
  names the concrete profile/inventory/map input to provide.
* The profile is **not** a device inventory: ranges and vocabulary only, no
  per-device names or numbers. Per-device data comes only from the inventory
  (§6.1).
* Optional emulator facts are backward compatible (profiles that omit them stay
  valid): `switch_matrix` (`system`, `sources`, `notes`, `entries` with
  `number`/`role`/`polarity`/`note`/`source`) carries cited per-system switch
  semantics such as `spike2.vbs` switch numbers or `core.vbs` callbacks;
  `rest_switches` lists switches that rest in a known state (`number`, `role`,
  optional `note`/`source`, e.g. Spike 3 trough 15–20, EOS 11/12, 24, 1024);
  `signature_notes` lists callback/helper signatures (`name`, `signature`,
  optional `kind`/`note`/`source`). Every entry carries or inherits a citation
  from `sources`; where a fact is uncertain, leave it out or mark in the note
  that it needs a source. Duplicate matrix numbers, duplicate signature names,
  empty required strings, whitespace-only fields and a `switch_matrix.system`
  that disagrees with `system` are refused by both the parser and
  `schemas/controller-profile-v1.schema.json`. `--conversion-audit` and
  `--device-map audit` resolve a rest-state role from `rest_switches` or a
  rest-role `switch_matrix` entry (`eos`, `trough`, or a role starting with
  `rest`), include documented `polarity` when present, report a used rest-state
  switch as a `rest-switch` info finding (per script site in the conversion
  audit, once per switch in the device-map audit), exempt documented rest-state
  switches from `device-range`, and surface `signature_notes` only for exact
  declared procedure or callback-handler names. Info findings do not change the
  audit exit status or clean/findings status.
* SAM/VPinMAME needs no profile to be *described* (controller detection is
  lexical), but a SAM range profile may be added the same way if a reliable
  source exists. Don't invent ranges: a missing range means the `device-range`
  rule does not run and says so.

### 6.4 Receipts

R1's receipt uses the existing runtime receipt schema (`--runtime-receipt`,
`src/runtime_receipt.rs`); this document adds no new receipt format. The only
extension is the optional `captures` list (file, window, step id, SHA-256,
metadata) which `--evidence-check` may reference.

---

## 7. Implementation map

Files in this repository that a change touches, by item. Existing modules are
named to show where the new code sits, not to prescribe internal structure.

| Item | Files |
| --- | --- |
| D1 GameData leniency | `vpin` upstream `src/vpx/biff.rs`, `src/vpx/gamedata.rs`; local fallback in `src/native.rs` (+ new `src/gamedata_resilience.rs`), `vendor/vpxtool/src/cli.rs` (`extractvbs`, `verify`, `romname`), `src/backend.rs` |
| D2 `romname` | `vendor/vpxtool/src/indexer.rs` (`get_romname_from_vpx` / `get_gamename_from_vpx`), `vendor/vpxtool/src/cli.rs` (`CMD_ROMNAME` arm), `src/backend.rs` `Operation::RomName`, `src/server.rs` `vpx_get_rom_name` |
| D3 `verify` output | `vendor/vpxtool/src/cli.rs` (verify arm), `src/backend.rs` `Operation::Verify` |
| D4 non-interactive commands | `vendor/vpxtool/src/cli.rs` (`extract`, `script edit`, `assemble` prompt sites) — a shared `confirm_or_fail` helper |
| D5 lock error | vpxtool file-open / `path_exists` helper (`vendor/vpxtool/src/cli.rs`) |
| D6 help/version header | `src/main.rs` (`async_main` argument routing, `is_vpxtool_invocation`) |
| C1 controller description | new `src/controller_description.rs`; reuses `src/script_analysis.rs` and the marker table in `src/compatibility/script.rs`; `src/server.rs`, `src/main.rs` |
| C2 script symbols | new `src/script_symbols.rs` (+ `data/script-api-profiles.json`); exposes through `src/server.rs`, `src/main.rs`; consumed by C4/C7 |
| C3 object index | new `src/object_index.rs`; index read through the same path as `vpx_get_game_item`; `src/server.rs`, `src/main.rs` |
| C4 device map | new `src/device_map.rs` (plan + validate, affine fit, nearest neighbour), `schemas/device-inventory-v1.schema.json`, `schemas/device-map-v1.schema.json`; `src/server.rs`, `src/main.rs` |
| C5 image export | extend the media tools in `src/assets.rs` / `src/native.rs`, `src/main.rs` |
| C6 script replace / structure diff | `src/change_plan.rs` (`MAX_FULL = 8192` at line 217 gates `exact_full_script_replace`), `src/changeset.rs` (line 233: inverse changeset also limited to 8192), new `src/script_structure_diff.rs`, `src/server.rs`, `src/main.rs` |
| C7 catalog rules | `src/compatibility/script.rs` (markers + `scan_statements`), `src/compatibility/catalog.rs` (rule metadata), `docs/COMPATIBILITY.md`, rule schema files under `schemas/` |
| C8 capabilities | `src/tool_profiles.rs` (tool list per profile — already central), `src/main.rs`, `src/server.rs` descriptions |
| C9 backup create | `src/backup.rs`, `src/server.rs`, `src/main.rs` |
| C10 doctor | `src/doctor.rs`, `src/cabinet.rs` (player exe names), `src/vpw_resources.rs` (`VPX_PLAYER_EXE`) |
| R1/R2/R3 player session | new `src/player_session.rs`, `src/player_log.rs`; `src/main.rs` only (never registered in `src/server.rs`); key/capture code isolated from the server build path |
| R4 receipts | `src/runtime_receipt.rs` (optional `captures`) |
| Docs | this file, [CLI_REFERENCE.md](CLI_REFERENCE.md), [TOOL_REFERENCE.md](TOOL_REFERENCE.md), [CAPABILITIES.md](CAPABILITIES.md), [README.md](README.md) (tool counts), [WHAT_CAN_I_DO.md](WHAT_CAN_I_DO.md), [HOW_TO.md](HOW_TO.md) (conversion how-to), [COMPATIBILITY.md](COMPATIBILITY.md) (new rule ids), [ROADMAP.md](https://github.com/ajbergh/vpx-mcp/blob/main/internal/ROADMAP.md), [docs/README.md](README.md) (index entry for this file) |

Per [CONTRIBUTING.md](../CONTRIBUTING.md): new tools need typed requests,
bounded results, rooted paths and tests; update the tool counts in README,
CAPABILITIES and TOOL_REFERENCE together and run `python scripts/tool_inventory.py`.

---

## 8. Tests and fixtures

Per [CONTRIBUTING.md](../CONTRIBUTING.md) and
[RUNTIME_VALIDATION.md](https://github.com/ajbergh/vpx-mcp/blob/main/internal/RUNTIME_VALIDATION.md): **no proprietary tables, ROMs
or extracted assets in the repository**. Every fixture below is generated by
test code (small `.vpx` written by the existing test support in `vpin` /
`tests/`), and every script is a short synthetic VBScript.

| Fixture | Content | Used by |
| --- | --- | --- |
| `generated/vpmu-table` | VBScript with `Set Controller = CreateObject("VPMU.Controller")`, `Const cGameName = "acdr_087h"`, `LoadVPM`-free, `ChangedLamps` sub, a handful of `Controller.Switch(n)` / `SolCallback(n)` / `Lampz.MassAssign(n)` sites, `Option Explicit` | D2, C1, C2, C7 |
| `generated/sam-table` | VPinMAME script: `CreateObject("VPinMAME.Controller")`, `LoadVPM "01560000", "SAMDMD.VBS", "33.13"`, `Const cGameName = "t1_170h"`, 47-style site mix on a smaller scale | D2, C1, C2, C7, C4 |
| `generated/bad-code-length` | a generated table rewritten so the `CODE` string `strlen` is 1 short and the last byte follows the string (the D1 anomaly), MAC recomputed or absent as the fixture allows | D1 |
| `generated/conversion-pair` | `sam-table` as base, `vpmu-table` as “converted”, with a small device inventory (3 switches, 2 drivers, 3 lamps) and a device map | C4, C6, C3 |
| `generated/media-table` | one small PNG image and one WAV | C5 |
| `generated/inventory-*.json` | hand-written inventories following §6.1: complete, partial (no coordinates), malformed | C4 |
| `generated/controller-profiles/*.json` | one valid, one with a missing range, one referencing a missing source | C1, C7, §6.3 |

Test expectations are the numeric counts given in C1/C2/C3/C7 (they come from
the session's four scripts and are the only place real-world numbers are
quoted). UI-free: no test launches Visual Pinball; R1–R3 are CLI-level tests
with a stub player executable (a generated fixture process) that writes a log
line and accepts window focus — never a real VPX run in CI.

## 9. Policy and security notes

* **Server stays static.** C1–C8 and C10 are pure reads or pure planning.
  No new MCP tool launches a process other than the existing backend
  (`--internal-vpxtool`) and the existing external tools (Blender, PhotoCraft)
  where already allowed. R1–R3 never appear in the MCP tool list.
* **Reviewed writes only.** C6's apply and any restore go through the existing
  plan → approve → backup → replace → fingerprint mechanism and the
  `VPX_ENABLE_MCP_WRITES` + `VPX_ENABLE_SOURCE_WRITES` gates. The embedded
  `importvbs` stays an unguarded upstream command — documented as such, with
  a warning printed.
* **Bounded everything.** Pages on every list (object index, symbol sites,
  map rows), byte limits on files (inventory and map: 4 MB; scripts: 8 MB as
  `MAX_SCRIPT` already), regex length limits in `--player-log --filter`.
* **Rooted paths.** Inventory, map, script file and output paths follow the
  existing roots (`VPX_TABLES_ROOT`, `VPX_ASSETS_ROOT`, `VPX_OUTPUT_ROOT`).
  The inventory is an external input — treat it as untrusted text: no path
  resolution from inside it, no execution.
* **No ROM content.** Inventories and maps carry device numbers, names and
  positions only. ROM zip contents are never copied or hashed into reports.
* **Honesty of results.** Like the rest of the repo: a plan, a map or a
  receipt proves only what it observed; none of these tools establishes
  gameplay correctness; `verify` means structure/MAC plus bounded static script-lint and geometry preflight, not runtime compatibility.

---

## 10. Open questions

1. **Who produces the device inventory?** Proposal: the emulator project
   exports `device-inventory-v1` JSON (Kiki's `build_inventory.py` +
   `extract_device_layout.py` already have the data); vpx-mcp never derives
   device names or numbers from a ROM. Alternative: ship inventories per game
   in `data/` — rejected for now (licensing, staleness). Decide before C4.
2. **What does “position” mean for matching?** Table units (inches-like VPX
   units, 952.9 wide playfield) vs normalized 0..1 device-test coordinates.
   The proposal keeps the conversion in the plan output (`transform`) and
   requires the inventory to name the screen. Should the transform be an
   input (`--transform a,b,tx,ty`) for reproducibility from an earlier
   session? Yes, as an override.
3. **Does `system_hint` need a ROM-family rule table?** (`acd_*` SAM vs
   `acdr_*` Spike 3 …) The session knew the mapping; it is not derivable.
   Keep prefix rules in the controller profile (§6.3) with a source, or leave
   `system_hint` (C1) `unknown` unless a profile is supplied.
4. **Should the embedded `importvbs` be disabled or left as an escape hatch?**
   Proposal: leave, warn, print “no backup; prefer `--script-replace`”.
5. **VBScript compile check.** `vpx_audit_structured` runs vpin's AST
   diagnostics; the session used `cscript` (which compiles fully before
   running anything… then hits the first runtime reference). Do we want a
   `--script-check` that runs the VBScript engine's compile-only path
   (Windows-only, launches the script host)? That crosses the “never executes
   script” line in spirit; proposal: do not add it, document
   `vpx_audit_structured` as the static check and say clearly that it is not a
   compiler.
6. **R1 scope creep.** Should `--player-session` accept arbitrary key
   sequences? Proposal: only named actions from a request-level key map, no
   free-form scancodes, so a session file cannot become a remote-control
   script.

## 11. Suggested order of work

| Phase | Content | Done when |
| --- | --- | --- |
| 0 | D1–D6 defects (+ tests, fixtures) | a VPMU table with the D1 anomaly opens in every tool; `romname`/`verify`/`extract` behave as specified; `--help` header exists |
| 1 | C1, C2, C8 (+ C5) | `--describe-controller` and `--script-symbols` reproduce the session counts; `--capabilities` lists the surfaces |
| 2 | C3, C4 (+ schemas, §6.3) | plan/audit run against the generated conversion pair; device map round-trip |
| 3 | C6, C9, C7 | whole-script replace goes through the reviewed plan with backup; structure diff; conversion rules fire on fixtures |
| 4 | C10, R1–R4 | doctor reports the conversion environment; player session produces a receipt accepted by `--runtime-receipt` (stub-player test in CI) |
| 5 | Docs, index entry, tool counts (`scripts/tool_inventory.py`), `ROADMAP.md` | CI green; this file linked from [docs/README.md](README.md) |

---

## Appendix A — `GameData` byte evidence for D1

Both files read with a plain OLE stream reader (`GameStg/GameData`); records
parsed as `[u32 size][tag 4][data]`, string records (`CODE`) as
`[u32 size = 4][“CODE”][u32 strlen][bytes]`.

| File | stream | `CODE` hdr | `strlen` | text | after text | tail |
| --- | --- | --- | --- | --- | --- | --- |
| canonical (`luci.vpx`) | 280,240 | 61,983 (`04 00 00 00 "CODE"`) | 218,225 at 61,991 | 61,995 … 280,220 | `TLCK` at 280,220 (`08 00 00 00 "TLCK" 01 00 00 00`) | `ENDB` at 280,232 (`04 00 00 00 "ENDB"`) |
| anomaly (`pk.vpx`) | 161,004 | 39,821 (`04 00 00 00 "CODE"`) | 121,150 at 39,829 | 39,833 … 160,983 (last bytes `… 0D 0A 0D`, ends mid-`\r\n`) | `0A` at 160,983, then `TLCK` at 160,984 (`08 00 00 00 "TLCK" 00 00 00 00`) | `ENDB` at 160,996 (`04 00 00 00 "ENDB"`), stream ends 161,004 |

The strict walker after `CODE` reads at 160,983: `size = 0x0000080A`,
tag bytes `00 54 4C 43` → `decode_cstr` → empty → error position 160,991.

Re-produce (Python, `olefile`; also useful to generate the D1 test fixture):

```python
import olefile
d = olefile.OleFileIO(path).openstream('GameStg/GameData').read()
off = 0
while off + 8 <= len(d):
    size = int.from_bytes(d[off:off + 4], 'little')
    tag = d[off + 4:off + 8]
    if tag == b'CODE':
        n = int.from_bytes(d[off + 8:off + 12], 'little')
        end = off + 12 + n
        print('CODE', off, 'strlen', n, 'text', off + 12, '..', end,
              'next bytes', d[end:end + 12].hex(' '))
        break
    if tag == b'ENDB':
        break
    off += 4 + size
```

The byte after the text in the canonical file starts the next record header
(`08 00 00 00 54 4c 43 4b`); in the anomaly it is a single `0A`.

## Appendix B — script API vocabulary seen in the four session scripts

Counts from a literal grep; they are the baseline for the C2 acceptance and
for the `vpm-compatible` profile in `data/script-api-profiles.json`.

| Call | LUCI original (SAM) | LUCI converted (VPMU) | AC/DC Remastered 0.87 (fAthAwg) | Deadpool (SAM) |
| --- | --- | --- | --- | --- |
| `Controller.Switch(` | 47 | 37 | 40 | 51 |
| `PulseSw` | 18 | 16 | 20 | 8 |
| `SolCallback(` | 16 | 11 | 16 | 11 |
| `SolMask` | 0 | 0 | 2 | 1 |
| `Lampz.MassAssign` | 94 | 94 | 0 | 0 |
| `SetLamp` | 1 | 1 | 0 | 0 |
| `ChangedLamps` | 1 | 1 | 1 | 1 |
| `LoadVPM` (any occurrence) | 1 (`"03060000", "Sam.VBS", 3.54`) | 0 | 1 | 1 |
| `CreateObject("…Controller")` | 0 (created inside core.vbs `LoadVPM`) | 1 (`VPMU.Controller`) | 0 | 0 |
| `vpmInit` | 1 | 1 | 1 | 1 |
| `cGameName` | 6 | 4 | 8 | 4 |

Notes for the implementer:

* The converted script is still written in the VPinMAME-compatible dialect
  (`Controller.Switch`, `PulseSw`, `SolCallback`, `Lampz.*`), only the
  controller object and the numbering changed — `vpm-compatible` is the right
  default profile, and controller detection (C1) must not infer “PinMAME” from
  the API names alone.
* In these SAM tables the controller object is not visible in the table
  script at all: the script calls `LoadVPM`, which creates it in `core.vbs`.
  So “controller created” is not a reliable detector for either side; C1 has
  to treat `LoadVPM` as PinMAME evidence (as `requires_pinmame` does) and
  `CreateObject("VPMU.Controller")` — with `.GameName = cGameName` — as VPMU
  evidence.
* The converted script contains no `LoadVPM` and no VPinMAME activation, which
  is exactly why `romname` went silent (D2). Fix D2 by using `cGameName`, not
  by adding more patterns.
* `ChangedLamps` appears once in every script: the lamp-update entry point the
  conversion had to translate (`Lampz` array sizes and the index map).

## Appendix C — existing tools to point at

For implementers, the closest existing pieces: `src/compatibility/script.rs`
(`scan_statements`, `Token`, conversion markers, `inspect` at line 307),
`src/script_analysis.rs` (COM activation, `pinmame` hint at lines 414–430),
`src/structured_audit.rs` (vpin AST diagnostics), `src/change_plan.rs`
(`MAX_SCRIPT`, `MAX_FULL`, `exact_full_script_replace`), `src/changeset.rs`
(inverse changeset 8,192-byte limit), `src/visual_compare.rs` (screenshot
pixel metrics), `src/runtime_receipt.rs` / `src/runtime_control.rs` (receipt
and scenario contract), `src/tool_profiles.rs` (per-profile tool lists),
`src/doctor.rs`, `src/backend.rs` (`Operation` enum and `--internal-vpxtool`
invocation), `vendor/vpxtool/src/indexer.rs` (`get_romname_from_vpx`,
`get_gamename_from_vpx`), `vendor/vpxtool/src/cli.rs` (command arms),
`docs/vpinball/formats.md` (VPX stream formats available to
`vpx_read_vpinball_reference`).

---

## 12. Implementation status

Every item below is squash-merged to `main`; each row names the files, tools and tests it lives in.

| Item | Status | Where it lives |
| --- | --- | --- |
| D1 `GameData` length residual | **implemented** | `vendor/vpxtool/src/gamedata_resilience.rs` (shared reader), tolerant read paths in the embedded VPXTool CLI, worker shim for read-only MCP operations, `warnings` on `vpx_table_summary` / `vpx_read_script_page` and `verify --json`. Repair never drops script bytes; the MAC is compared with the residual counted and with it removed (`mac_basis`). Tests: `src/gamedata_resilience.rs`, `tests/vpmu_conversion_p0.rs`. |
| D2 `romname` | **implemented** | `indexer::rom_info_from_vpx`, `vendor/vpxtool/src/controller.rs`, `romname [--json]`, `vpx_get_rom_name` returns `{rom, source, controller, pinmame}`. |
| D3 `verify` output | **implemented** | `[verify] <path> ok mac=valid\|absent\|invalid` (+ `basis=`), `--json` gains `mac_basis`, `warnings`, `sidecar_script`, `script_lint` and `geometry_preflight`, exit `0/3/4` (root `verify`/`--verify-table` also exit `2` on usage errors); new `--verify-table` on vpx-mcp's own CLI; `vpx_verify_table` treats exit `3` as a review output. Text output warns with `VPX_SIDECAR_SCRIPT_WARNING` when a `<table>.vbs` sidecar overrides the embedded script, plus `VPX_SCRIPT_LINT_WARNING`/`VPX_GEOMETRY_PREFLIGHT_WARNING` when findings exist. |
| D4 non-interactive prompts | **implemented** | `confirm_or_fail` in `vendor/vpxtool/src/cli.rs`; `extract` exits `2` with `output directory exists; pass --force to overwrite`; `assemble`, `convert`, `export vpxz`, `info extract` (new `--force`) fail with the flag named. |
| D5 lock error | **implemented** | `open_with_retry` in `vendor/vpxtool/src/lib.rs` (3 × 200 ms), `io::ErrorKind::WouldBlock` mapped to exit `2` in `fixprint::safe_main`, lock hazard named in `extractvbs`/`importvbs` help and in [TROUBLESHOOTING.md](TROUBLESHOOTING.md). |
| D6 help/version header | **implemented** | `capabilities::print_help_header` before the VPXTool help for `--help`, `-h`, bare `help`; `help <command>` unchanged. |
| C1 controller description | **implemented** | `src/controller_description.rs`, `vpx_describe_controller`, `--describe-controller`. `system_hint` stays `unknown` without a controller profile. |
| C2 script symbols | **implemented** | `src/script_symbols.rs` with the vocabulary as a data table (`RULES`), profiles `vpm-compatible` and `plain-light`, `vpx_extract_script_symbols`, `--script-symbols`. Every occurrence in a compound statement is counted; expressions are `unresolved`. |
| C3 object index | **implemented** | `src/object_index.rs` with an explicit position rule per `GameItemEnum` variant, `vpx_export_object_index`, `--object-index`. |
| C4 device inventory/map | **implemented** | `src/device_map.rs` (`vpx_plan_device_map`, `vpx_validate_device_map`, `--device-map plan\|audit`), `schemas/device-inventory-v1.schema.json` and `schemas/device-map-v1.schema.json`, `src/controller_profiles.rs` with `data/controller-profiles/spike3-acdc-087.json` (`--list-controller-profiles`). The inventory reader accepts every §6.1 field (`source`, `screens`, per-device `node`/`index`/`wired`, `gi`, `sounds`) and maps switches, drivers and lamps only. The screen-to-table transform is supplied (`--transform`), **fitted** by least squares from correspondence samples (`--sample kind.number=Object`, reporting `basis: "fitted"`, `samples`, `rms_units`) or derived from the table size. `audit` and `--device-map plan` never write a map; the table may be positional or `--table`; `audit` exits `3` on findings, uses the bundled profile matching the map's ROM when `--profile`/`profile` is absent, and `--expect-converted` (MCP `expect_converted`) turns `stale-script` into a note when the script digest difference is the conversion itself. `device-range` also runs inside `vpx_audit_conversion` when a profile matches the script's ROM (see C7). The profile contract (§6.3) also carries optional `switch_matrix`, `rest_switches` and `signature_notes` (schema `schemas/controller-profile-v1.schema.json`): the bundled Spike 3 profile records the field-report EOS 11/12 and rest-switch list (trough 15–20, 24, 1024) with citations, and both audits report a used rest-state switch as a `rest-switch` info finding (per script site in the conversion audit, once per switch in the device-map audit; documented rest-state switches are exempt from `device-range`). Info findings are reported without changing the exit status or clean/findings status; warning findings keep exit `3`. Tests: `src/device_map.rs`, `src/conversion_audit.rs`, `tests/vpmu_conversion_c4.rs`. |
| C5 image export | **implemented** | `src/image_export.rs`, `vpx_export_image`, `--export-image` (stored bytes, no re-encode, ambiguous and linked images refused). |
| C6 whole-script replace + structure diff | **implemented** | `change_plan::plan_script_replace` (operation `exact_full_script_replace_file`, script bound by file below `VPX_ASSETS_ROOT`, applied through `apply_stage`), `src/script_replace.rs` (`--script-replace plan\|apply`, apply behind `VPX_ENABLE_MCP_WRITES=1` + `VPX_ENABLE_SOURCE_WRITES=1` and `--approve`, with backup and re-verified digests), `src/script_structure_diff.rs` (`vpx_diff_script_structure`, `--script-structure-diff`), `importvbs --dry-run`. The embedded `importvbs` keeps working and prints `VPX_IMPORTVBS_WARNING` naming the missing backup and plan. |
| C7 conversion audit rules | **implemented, as a conversion audit** | `src/conversion_audit.rs` (`vpx_audit_conversion`, `--conversion-audit`) reports `conversion-controller-mix`, `handler-target-missing`, `lamp-target-missing`, `rom-constant-unresolved` and says why `device-range`/`device-unmapped` did not run. **Deviation:** the rules are not in the compatibility catalog — that catalog is a pinned, digested data bundle of player-version detectors (`data/compatibility-rules-v2.json`, `compatibility-detectors-v1.json`) and carries neither table objects nor the symbol table; adding rules there would need new detectors in the bundled data. |
| Deeper VPMU/Spike gameplay audit rules | **implemented** | `src/vpmu_audit.rs` (`--vpmu-audit`) adds profile-driven `device-range`, `profile-device-unused`, `switch-matrix-role-conflict`, `switch-matrix-alias-conflict`, `switch-matrix-handler-conflict`, `rest-switch-polarity-contradiction`, `shooter-lane-switch-range`, `shooter-lane-switch-coil-lamp`, `missing-handler`, `missing-switch-assignment`, `missing-coil-handler`, `frametimer-polling-convention` and `signature-note` rules with structured finding metadata, `--rules`, `--exclude`/`--severity` filters and an additive `summary`; `RestSwitch.polarity` is optional in `src/controller_profiles.rs`/`schemas/controller-profile-v1.schema.json`. Tests: `src/vpmu_audit.rs`, `tests/playfield_vpmu_audit.rs`, `src/controller_profiles.rs`. |
| C8 `--capabilities` | **implemented** | `src/capabilities.rs`, task table with the MCP column read from the live tool registry, `--capabilities [--json]`, header before the VPXTool help. |
| C9 labelled backup | **implemented** | `src/labelled_backup.rs`, `vpx_create_backup`, `--backup-create`. Restoring a labelled backup is a verified copy back over the table (the record carries both digests). |
| C10 doctor | **implemented** | `src/conversion_environment.rs` on `--doctor [--deep]`: player, log, script roots, ROM counts, plugins, table sidecars with the ScoreView rectangle and `sidecar_script` when a `<table>.vbs` overrides the embedded script, and notes for what is missing. |
| FR-06 `core.vbs` collisions | **implemented** | `script.core-vbs-collision` in `src/script_dialect.rs` reads `core.vbs`, `spike2.vbs` and `VPMKeys.vbs` from `VPX_SCRIPT_ROOTS` (at most 16 folders, 4 MiB per file, lossy decode for Windows-1252 bytes), compares declaration names and parameter signatures (names ignored for the call shape; count/optional/array compared; an omitted direction defaults to ByRef), reports signature mismatches, direction-only differences and same-signature collisions, and lists the rule in `rules_not_run` (with the reason) when no configured folder has the scripts or a configured file cannot be read. Property Get/Let/Set accessors are compared only with the same accessor kind. Tests: `src/script_dialect.rs`, `tests/script_lint.rs`. |
| FR-07 sidecar-script warning | **implemented** | `vpxtool::script_sidecar` (`vendor/vpxtool/src/script_sidecar.rs`, re-exported by `src/sidecar_script.rs`) detects `<table>.vbs` beside the table, its size and bounded SHA-256. Reported as `sidecar_script` by `verify --json` / `--verify-table`, `vpx_table_summary` and `--doctor` (`conversion_environment.table_layouts[].sidecar_script` plus a note); `importvbs` and `--script-replace apply` emit `VPX_SIDECAR_SCRIPT_WARNING` on stderr and `apply` carries `sidecar_script` in its JSON receipt. Tests: `vendor/vpxtool/src/script_sidecar.rs`, `src/native.rs`, `src/conversion_environment.rs`, `tests/vpmu_conversion_p0.rs`, `tests/vpmu_conversion_p2.rs`. |
| C11 script renumber plan | **implemented** | `src/script_renumber.rs` (`vpx_plan_script_renumber`, `--script-renumber plan`), `script_symbols::locate` byte spans, optional `old_number` in `schemas/device-map-v1.schema.json`; old→new derivation and fail-closed refusals documented in §3 C11. `--script-edit plan\|apply` lives in `src/script_edit.rs`. Tests: `src/script_renumber.rs`, `tests/vpmu_conversion_c11.rs`. |
| R1–R4 player session, log, capture, receipt | **implemented (CLI only, opt-in)** | `src/player_log.rs` (`--player-log`: byte-offset window with `next_offset`/`rotated`, `--since-last`/`--session` marker window reported as `window_start`/`marker_found`, key-line data table `KEY_PATTERNS` with parsed `line_number`/`column` and Spike 3 node/nvram needles, bounded `--filter` regex, `--follow` until `--timeout-ms` or `--pid` exit, `--patterns`), `src/window_capture.rs` (`--window-capture --window playfield\|scoreview\|lcd\|dmd\|desktop`: `basis` `explicit`/`sidecar`/`window`/`desktop`/`desktop-fallback`, ScoreView rectangle from `TableEnvironment::scoreview_rect`, metadata or `null`), `src/player_session.rs` (`--player-session --request …`: `<player> -Play <table>`, window resolved by pid, steps `wait_log`/`wait_window`/`key`/`capture`, named actions from the request's own `keys` map, `stop.max_seconds`/`kill_on_exit`, report with per-step timestamps, log tail and an R4 `receipt`; `--runtime-request <fresh file>` writes the `{schema_version, scenario, receipt}` document `--runtime-receipt` reads, the scenario built from the request's planned steps and cumulative deadlines), `src/win32.rs` (hand-written `SendInput`, `EnumWindows`/`GetWindowRect`, GDI `BitBlt`/`GetDIBits`, `OpenProcess`; `#[cfg(windows)]` with stubs elsewhere), `src/runtime_receipt.rs` (optional `captures`; `synthetic_captures` for a non-`player` source). Opt-in through `VPX_ENABLE_PLAYER_SESSION=1`; none of these is an MCP tool. Tests: `src/player_log.rs`, `src/window_capture.rs`, `tests/runtime_receipt.rs`, `tests/vpmu_conversion_p2.rs` with a generated stub player (no real Visual Pinball run). |

No item of this document is open: every D-, C- and R-item is implemented. The two intentional deviations — the C7 rules live in the conversion audit instead of the compatibility catalog, and `device-range` runs only when a bundled controller profile matches the script's ROM — are stated in their rows.

---
