# Glossary

Terms used across the VPX MCP documentation. Where a term belongs to Visual
Pinball, the definition describes how these tools use it.

## Files and formats

- **VPX** — Visual Pinball's table file (`.vpx`), a tagged binary file holding
  settings, game items, images, sounds, materials, collections and the script.
- **VPZ** — a zipped table archive format used for mobile/export; `vpx-mcp`
  exposes conversion through the embedded VPXTool CLI.
- **Stored layout / format version** — the numeric layout version recorded in
  the file (for example 1072, 1080, 1081). Authoring here targets 1072 and 1080.
- **VPXTool** — the upstream Rust CLI/library (vendored 0.40.6) whose commands
  are embedded in this executable.
- **VPin** — the upstream Rust parser used for native reads and selective edits.
- **VBS / VBScript** — the scripting language embedded in the table; parsed
  lexically and structurally, never executed.
- **Sidecar script** — a `.vbs` file next to a table that a player may prefer
  over the embedded script; resolved only through configured roots.
- **Effective script** — the script a specific player actually runs, taking
  script overrides into account (`vpx_resolve_active_script`).

## Parts of a table

- **Game item / object** — a placed element (flipper, bumper, wall, ramp, light,
  primitive, timer, …). Its **index** is its zero-based position in the stored
  order of one revision.
- **Control point / drag point** — a vertex of a wall, ramp, rubber, trigger or
  shaped light; carries XYZ, smoothing and auto-texture state.
- **Catalog entry** — an entry in the image, sound or material tables.
- **Physical material** — a named set of physics parameters referenced by
  objects and surfaces.
- **Collection** — a named, ordered list of item names.
- **MAC** — the stored message authentication code a table carries;
  `vpx_verify_table` checks it.
- **Locked / unlocked** — VPX's edit-protection bit; structural edits refuse
  locked tables.
- **Canonical record** — the exact record shape these tools were written for.
  Non-canonical or ambiguous records are refused rather than interpreted.
- **Part group** — VPX 10.8-era grouping record; some rename/remove rules check
  it conservatively.

## Editing workflow

- **Plan** — deterministic preview of operations with a `plan_id`, bound to the
  exact source fingerprint and expected values.
- **Plan ID** — the identifier computed for that preview; approval and apply
  check it.
- **Validator** — the read-only tool that recomputes a plan against the current
  file and blocks publication on any mismatch.
- **Batch** — an independent group of 2–8 operations applied together.
- **Authoring sequence** — a dependency-aware ordered set of operations.
- **Change set** — a portable, versioned package of validated operations with a
  content ID (`vpx_changeset_create` / `vpx_changeset_apply`).
- **Merge** — analysis and combination of two contributions against a common
  base (`vpx_merge_*`).
- **Transaction** — single-use publication record stored under
  `VPX_OUTPUT_ROOT/.vpx-mcp-transactions`; created by approval, consumed by
  apply.
- **Copy publication** — writing a verified result to a new file under
  `VPX_OUTPUT_ROOT`; the source is untouched.
- **Source replacement** — writing to the original path with a retained backup;
  requires both MCP write flags.
- **Backup root** — `VPX_OUTPUT_ROOT`, where backups and transaction records
  live.

## Players, scripts and compatibility

- **PinMAME / VPM** — the ROM emulator and its core scripts used by ROM-driven
  tables.
- **ROM** — the game ROM a table may need at runtime; never required or bundled
  here.
- **Player build** — the numeric Visual Pinball build (for example 7328) used
  as a compatibility profile; runtime receipts need 10.9 build 7328 or newer.
- **Compatibility rule / catalog** — the bundled version-2 rule data (41 rules)
  and its identity; findings reference rule IDs.
- **Profile** — the explicit player/platform/configuration identity a scan or
  comparison runs under.
- **Snapshot / finding set** — a saved compatibility result that can be
  compared later (`--compare-compatibility-findings`).
- **Runtime receipt** — a validated record of a real player session you ran.
- **Evidence bundle** — receipts, playtests and observations checked together.

## Building from scratch (CinemaGI, VPW, Blender, PhotoCraft)

- **Machine design** — the typed JSON input (`--design-compile`) that describes
  a table to build.
- **Design compiler** — compiles a machine design into a new 1072/1080
  candidate with an ownership record.
- **Layout check / shot graph** — static clearance and shot-path analysis of a
  design (`--layout-check`), optionally drawn as SVG.
- **Repair plan** — proposed allowlisted layout fixes (`--repair-plan`); it
  never applies itself.
- **Controller adapter** — validates a controller manifest and replays its mock
  trace (`--controller-adapter`).
- **VPW parts** — parts resolved from a pinned local part catalog
  (`--vpw-parts`). `VPX_VPW_RESOURCES_ROOT` points at the unpacked VPW Example &
  Resource Table package.
- **Blender job** — a typed request for a headless Blender run
  (`plastic_extrusion`, `wire_sweep`, `neutral_proxy`) producing validated mesh
  files and an asset receipt.
- **PhotoCraft recipe** — a typed batch of PhotoCraft commands run against one
  photo master, producing one verified derived image.
- **CinemaGI** — vpx-mcp's baked-light (global-illumination look) method;
  `--cinemagi-plan` generates the `GcBindAll` bind block and audits the host
  script. See [CinemaGI](CINEMAGI.md).
- **VLM** — the third-party Visual Lightmapper (Blender add-on) used for the
  renders in the CinemaGI method.

## Projects and MCP plumbing

- **Project** — a folder with `vpx-project.toml` (schema version 1) declaring
  relative `source` and `build` directories under `VPX_PROJECTS_ROOT`.
- **Working copy** — a disposable table copy made for editor-save review
  (`vpx_project_create_working_copy`).
- **Editor import change set** — the bounded description of in-scope changes
  found between an editor save and the project base.
- **Deployment status** — evidence that a deployed table file still matches the
  verified build.
- **Tool profile** — a named subset of tools selected by `VPX_TOOL_PROFILES`.
- **Doctor** — the read-only `--doctor` environment report.
- **Roots** — `VPX_TABLES_ROOT`, `VPX_PROJECTS_ROOT`, `VPX_ASSETS_ROOT`,
  `VPX_OUTPUT_ROOT`; write workflows require them to be disjoint.
