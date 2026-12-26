# Tutorial: your first hour with VPX MCP

A guided, hands-on tour: connect the server to your AI client, inspect a
disposable copy of a table, let the assistant check it, make one small reviewed
change to a separate output file, and verify the result. Every step tells you
what to say, what happens and where the limits are.

You need: a working connection ([Getting started](GETTING_STARTED.md)), a
trusted Visual Pinball 10.9 table **copy** named `Development.vpx` under your
tables root, and no write flags set until step 5. If you have not built or
installed the server yet, follow [Requirements](REQUIREMENTS.md) first.

The JSON blocks are **tool arguments**, not shell commands: ask your assistant
to call the named tool with those arguments. Replace placeholder hashes, indices
and names with the values your own inspection returns — the numbers in this
tutorial come from a fictional table.

## 1. Check the connection (2 minutes)

Ask the assistant to call, in order:

| Tool | Arguments | You should see |
| --- | --- | --- |
| `vpx_version` | `{}` | The embedded VPXTool version report |
| `vpx_list_tables` | `{"limit":20}` | Relative paths and sizes under `VPX_TABLES_ROOT` |
| `vpx_get_write_capabilities` | `{}` | `source_writes_enabled: false` — writes are off by default |
| `vpx_table_summary` | `{"path":"Development.vpx"}` | Format version, stored counts, metadata |
| `vpx_get_table_fingerprint` | `{"path":"Development.vpx"}` | Exact file SHA-256 and size — keep it |

In a terminal you can also run the read-only diagnostic with the same
environment your client uses:

```powershell
$env:VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
.\target\release\vpx-mcp.exe --doctor
```

`ready_for_server: true` in the report means the server can start; the report
never lists tables or paths.

If a tool is missing, your client launched another executable or a tool profile
hides it ([Troubleshooting](TROUBLESHOOTING.md)).

## 2. Explore the table (10 minutes)

Start broad, then narrow down. Ask for a tour:

> Use the VPX MCP tools to summarize Development.vpx, list its game items with
> their types, list the images and materials, and describe the table settings.
> Do not modify anything.

Useful follow-ups, with the tool arguments behind them:

```json
{"path":"Development.vpx","query":{"item_type":"Flipper","limit":10}}
```

```json
{"path":"Development.vpx","index":12}
```

That second call (`vpx_get_object_properties`) returns the stored fields of one
item; `vpx_get_editable_properties` on the same index returns the fields you may
change, with exact bounds and eligibility. `vpx_get_table_settings` reports the
global table settings (gravity, friction, slope limits, day/night, bloom…).

Things to notice:

- indices are **file-order positions in this revision**, not permanent IDs;
- a count in the summary is a stored catalog count, not a verified render;
- optional or unsupported properties may be absent or null.

## 3. Let the assistant audit it (10 minutes)

Ask:

> Audit Development.vpx without editing it. Run the integrity check, the
> structured audit, the missing-reference search and the script searches, then
> summarise the findings with item names, indices or script lines and say which
> are stored-reference evidence and which are lexical candidates. Do not run
> Visual Pinball.

The tools behind that prompt:

| Purpose | Tool | Example arguments |
| --- | --- | --- |
| integrity (MAC) | `vpx_verify_table` | `{"path":"Development.vpx"}` |
| upstream consistency + AST | `vpx_audit_structured` | `{"path":"Development.vpx"}` |
| unmatched stored references | `vpx_find_missing_references` | `{"path":"Development.vpx"}` |
| lexical event handlers | `vpx_analyze_event_handlers` | `{"path":"Development.vpx"}` |
| script search | `vpx_search_script` | `{"path":"Development.vpx","query":"PlaySound"}` |
| exact script lines | `vpx_read_script_page` | `{"path":"Development.vpx","start_line":1,"limit":50}` |
| static compatibility scan | `vpx_analyze_compatibility` | see the [how-to scan](HOW_TO.md#scan-compatibility-offline) |

A missing reference, an unmatched handler or an unused-asset candidate is
evidence to investigate, not permission to delete or rename anything. A clean
MAC is integrity evidence, not gameplay certification.

## 4. Ask the reference instead of guessing (5 minutes)

When you wonder how Visual Pinball itself behaves — the 10.8 vs 10.9 physics
profile, gate defaults, light radius, HDR, the script API, the VPZ format — ask
the assistant to call `vpx_read_vpinball_reference`:

```json
{"query":"gate height 56"}
```

```json
{"chapter":"physics","start_line":1,"limit":80}
```

Hits carry the chapter, line and nearest heading; the response lists all
chapters. The text is vpx-mcp's own summary of the upstream Visual Pinball
documentation at a pinned commit (see [the reference folder](vpinball/README.md)),
not the upstream documents, and it is static reference only.

## 5. Make one small reviewed change (15 minutes)

The rule for every edit: **inspect → fingerprint → plan → review → validate →
publish → verify**. A plan is never permission to write, and this step publishes
a **separate copy** first; the original stays untouched.

1. Ask the assistant to inspect a flipper and propose a change, for example:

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

   That is a `vpx_plan_property_edit` request. Use the index, name, value and
   SHA-256 that `vpx_get_editable_properties` and `vpx_get_table_fingerprint`
   actually returned; do not copy the numbers above.

2. Review the returned plan: source fingerprint, target item, old and new
   value, and the `plan_id`. Then validate it with `vpx_validate_property_plan`
   and the exact plan as `{path, plan}`. A validation error stops here.

3. Save the **exact JSON the planner returned** (not a summary) as
   `reviewed-plan.json` in the repository folder.

4. Publish a copy with the local operator CLI (Windows PowerShell shown; see
   [Reviewed writes and recovery](WRITES_AND_RECOVERY.md#a-publish-a-separate-edited-vpx-copy-recommended-first)
   for the shell version):

   ```powershell
   $env:VPX_TABLES_ROOT  = 'D:\VPX-Development\Tables'
   $env:VPX_OUTPUT_ROOT  = 'D:\VPX-Development\EditedTables'
   $env:VPX_ENABLE_WRITES = '1'

   $plan = Get-Content .\reviewed-plan.json -Raw | ConvertFrom-Json
   $approval = .\target\release\vpx-mcp.exe --approve-reviewed-plan .\reviewed-plan.json Development-edited.vpx $plan.plan_id 600 | ConvertFrom-Json
   if ($LASTEXITCODE -ne 0 -or -not $approval.transaction_id) { throw 'Approval failed' }
   .\target\release\vpx-mcp.exe --apply-transaction $approval.transaction_id
   Remove-Item Env:VPX_ENABLE_WRITES
   ```

   `VPX_OUTPUT_ROOT` must exist and be disjoint from the tables root. The
   approval expires after the TTL (1–3600 seconds). `--approve-reviewed-plan`
   accepts every planner manifest — property, typed property, table property,
   script, asset, item append/remove, geometry and mesh edits, materials,
   collections, references, renames, catalog/asset removal, batches and
   dependent sequences — so the same flow works for every single-operation and
   multi-operation plan. Change sets and merged contributions are applied with
   `vpx_changeset_apply` / `vpx_merge_apply` instead.

5. Copy `Development-edited.vpx` into your tables root under a new name (for
   example `Development-check.vpx`) and verify the change with the read-only
   tools:

   ```json
   {"original":"Development.vpx","modified":"Development-check.vpx","name":"LeftFlipper","query":{"limit":25}}
   ```

   (`vpx_compare_object_fields`), plus `vpx_compare_native` and
   `vpx_compare_objects` for the wider picture. Reinspect the property with
   `vpx_get_object_properties`.

That is the whole loop. To edit the source table in place instead, opt in to
the two MCP write flags and use `vpx_apply_source_edit`, which keeps a retained
backup under `VPX_OUTPUT_ROOT` — see
[Reviewed writes and recovery §B](WRITES_AND_RECOVERY.md#b-enable-mcp-source-editing-optional).
Treat MCP hints and confirmations as workflow gates, not as authenticated human
approval.

## 6. Optional: try the command-line builders (15 minutes)

The same checkout carries tested, table-free command-line tools for building new
content. All of them print one JSON report and use exit codes `0` success,
`2` invalid input, `3` blocked/not settled, `4` execution or output error.

```powershell
# A new 1080 blank table from the example design, in a fresh run directory
.\target\release\vpx-mcp.exe --design-compile --design examples\design\machine.json --run-root "$env:TEMP\vpx-tutorial\design-1"

# Static layout and clearance check of the same design (optional SVG overlay)
.\target\release\vpx-mcp.exe --layout-check --design examples\design\machine.json
# The example design reports "needs_evidence" with exit code 3: a normal blocked
# outcome for a minimal design, not a crash.

# Generate the GcBindAll block of a baked-light table and lint its host script
.\target\release\vpx-mcp.exe --cinemagi-plan --request examples\cinemagi\strip-lighting.json --host-script examples\cinemagi\host-hooks.vbs --out "$env:TEMP\vpx-tutorial\strip-bind-all.vbs"
```

With Blender installed you can also run the asset jobs (a fresh output folder
is created; pass `--blender`, or set `VPX_BLENDER_EXE` / `BLENDER_EXECUTABLE`):

```powershell
.\target\release\vpx-mcp.exe --blender-jobs --request examples\blender\plastic-extrusion.json --out-root "$env:TEMP\vpx-tutorial\plastic-1"
```

A batch of `--repair-plan` on a design with layout findings, `--controller-adapter`
on a hardware manifest, or `--photocraft-recipe` with PhotoCraft installed round
out the set; [CLI reference](CLI_REFERENCE.md) lists every command and
[Companion MCPs and tools](COMPANION_MCPS.md) explains the external programs.

## 7. Where to go next

- [What can I do with VPX MCP?](WHAT_CAN_I_DO.md) — tasks, prompts and limits.
- [How-to guide](HOW_TO.md) — exact arguments for every tool family.
- [Capabilities](CAPABILITIES.md) — supported fields, formats and limits.
- [Companion MCPs and tools](COMPANION_MCPS.md) — PhotoCraft, Blender and
  other servers beside VPX MCP.
- [Troubleshooting](TROUBLESHOOTING.md) and [FAQ](FAQ.md) — when something
  refuses to work.
- [Visual Pinball 10.9 reference](vpinball/README.md) — how the engine itself
  works.
