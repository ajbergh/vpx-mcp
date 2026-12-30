# VPX-MCP · From a source pack to a playable table

Engineering roadmap • 24 December 2026 • [ajbergh/vpx-mcp at 178b828](https://github.com/ajbergh/vpx-mcp/tree/178b8289d4f707eed09cd3f7be13e5c50a243a14) • Companion to vpx-mcp-research.md

## 1. Decision

For normal builds, begin with a locally supplied VPW Basic starter, nFozzy physics and Fleep mechanical sounds. Reuse compatible components from local VPW tables by the same manufacturer before creating new assets.

Make VPX-MCP the **compiler and verifier** for a pinball machine described in data. Give the user one build request. Let a local coordinator run several inspect → generate → assemble → test → repair cycles behind it. Keep Blender, PhotoCraft, ROM emulation and VPX in separate processes. Use companion MCPs for exploration and review. Make unattended builds reproducible from files and pinned command-line workers even with every interactive MCP disconnected.

The first useful demonstration is a fresh table with a functioning ball path. Build an original whitewood (a mechanically playable table with simple graphics) from a manual-style device list, measured landmarks and test photographs. Use the existing Engineering Lab as a control. Then add one supported controller family and a private, authorized ROM pack. Only then spend time on detailed sculpts, reflections and lightmaps.

**One shot** means one submission of a complete input pack, no hand editing between submission and the verdict, a finite repair budget and evidence attached to the exact output. It cannot guarantee exact geometry hidden under plastics, unseen wiring, coil timing or factory physics from a single overhead image. Distinguish these outcomes.

| Result | Evidence required |
|---|---|
| Needs evidence | Specific missing fact, source crop or conflicting readings, affected mechanism, and one requested measurement. Return a diagnostic preview if useful. |
| Built | Fresh source tree, assembled candidate, successful reopen, integrity, reference, geometry and script reports. |
| Booted | Exact candidate loaded by the target player, initialization completed, no observed script failure, controller ready if required. |
| Playable prototype | Booted plus real input and ball-cycle tests, required shots and hardware responses, no unexplained lost balls. Report visual stand-ins separately. |
| Release candidate | Final uninstrumented build retested, independent human playtest, visual and distribution review, matching hashes and recovery instructions. |

A skipped test stays unverified. A ROM-free demo cannot satisfy a ROM-driven request. A diagnostic build with scripted ball injection cannot certify the shipping binary.

## 2. What the repository already solves

Findings below come from source and documentation review. No game was launched. The [current roadmap](https://github.com/ajbergh/vpx-mcp/blob/178b828/docs/ROADMAP.md) records downstream promotion through PR #41 and the [#42 merge](https://github.com/ajbergh/vpx-mcp/pull/42) updates that record. Preserve the community release work. Add a separate construction track.

| Verified evidence in vpx-mcp | Engineering consequence |
|---|---|
| [Tool reference](https://github.com/ajbergh/vpx-mcp/blob/178b828/docs/TOOL_REFERENCE.md) says 144 tools. README still says 137. [Capabilities](https://github.com/ajbergh/vpx-mcp/blob/178b828/docs/CAPABILITIES.md) limits minimal creation to 1072. | Generate the inventory from tools/list and publish a capability matrix per operation and format. Distinguish table version from runtime build. |
| [Cargo.lock](https://github.com/ajbergh/vpx-mcp/blob/178b828/Cargo.lock) resolves VPin 0.42.0 in [core](https://github.com/ajbergh/vpx-mcp/blob/178b828/Cargo.toml) and 0.43.1 through [vendored VPXTool 0.40.6](https://github.com/ajbergh/vpx-mcp/blob/178b828/vendor/vpxtool/Cargo.toml). | Two interpretations of one file are possible. Compare normalized outputs before updating either. No divergence has been demonstrated. |
| [project.rs](https://github.com/ajbergh/vpx-mcp/blob/178b828/src/project.rs#L57) protects existing output. [sequence_plan.rs](https://github.com/ajbergh/vpx-mcp/blob/178b828/src/sequence_plan.rs#L23) limits plans to 16 steps and 48 KiB. [change_plan.rs](https://github.com/ajbergh/vpx-mcp/blob/178b828/src/change_plan.rs#L217) limits full-script proposals to 8,192 bytes. | Keep bounded patch operations. Compile many items and the complete script into a new versioned project snapshot. Avoid appending hundreds of MCP calls or relaxing overwrite guards. |
| [geometry.rs](https://github.com/ajbergh/vpx-mcp/blob/178b828/src/geometry.rs#L226) creates flat ramps. [mesh_asset.rs](https://github.com/ajbergh/vpx-mcp/blob/178b828/src/mesh_asset.rs#L17) caps imports at 8 MiB, 65,535 vertices and 100,000 faces. | Introduce typed mechanism recipes, export checks and separate visual and collision representations. Validate after UV seams split vertices. |
| [Runtime protocol](https://github.com/ajbergh/vpx-mcp/blob/178b828/docs/RUNTIME_VALIDATION.md) specifies manual isolation. [Windows CI](https://github.com/ajbergh/vpx-mcp/blob/178b828/.github/workflows/ci.yml), [review smoke](https://github.com/ajbergh/vpx-mcp/blob/178b828/tests/table_review_smoke.py) and [editor import smoke](https://github.com/ajbergh/vpx-mcp/blob/178b828/tests/editor_import_smoke.py) exercise static workflows. | Preserve the server's no-execution boundary. Add an external test runner and a receipt importer. Extend existing negative tests for stale builds and shadowing scripts. |

### Use the three existing projects deliberately

- [vpx-mcp](https://github.com/ajbergh/vpx-mcp) owns schemas, validation, deterministic generation, reports, adapters and contract tests. Start with a separate CLI binary in the workspace. Expose high-level planning and readback via MCP.
- [vpx-table-template](https://github.com/ajbergh/vpx-table-template) supplies empty project layout, input checklist, ignore rules, locked tool profile, local command and CI caller. Never embed a donor table or ROM in the blank path.
- [vpx-example-table](https://github.com/ajbergh/vpx-example-table/tree/main/fixtures/engineering-lab) provides the 1072 Lab control and a separate [1080 fixture](https://github.com/ajbergh/vpx-example-table/tree/main/fixtures/generated-1080). The [Lab checklist](https://github.com/ajbergh/vpx-example-table/blob/main/fixtures/engineering-lab/PLAYTEST.md) targets Windows VPX 10.9 build 7328 and still marks gameplay untested. Use that environment first. Add a sibling generated fixture with no Lab table input. Never count reassembling Lab as scratch construction.

## 3. The build contract

### Start with local VPW resources

Default to **VPW Basic** for new tables. The [VPW Example & Resource Table](https://vpuniverse.com/files/file/7787-vpin-workshop-example-resource-table/) includes a [Basic starting point](https://vpuniverse.com/files/file/7787-vpin-workshop-example-resource-table/?changelog=0) with physics and Fleep improvements. Use the full demonstration as a source of selected systems. Its demo layout and rules are unsuitable as a game baseline. Keep the original blank compiler as an explicit option and a regression control.

**Builder setup.** Download the example package locally through VPUniverse and unpack it outside the repository. Add locally supplied, reusable VPW tables from the intended manufacturer. Configure proposed read-only roots `VPX_VPW_RESOURCES_ROOT` and `VPX_VPW_TABLES_ROOT`. Never require live downloads during a build. A local doctor command should report the discovered Basic and reference variants, hashes, versions, format, script sidecars, permissions and unresolved dependencies. Identify variants by contents as well as filename. Never run donor scripts during indexing.

| Requested profile | Behavior |
|---|---|
| `vpw-basic` (default) | Stage a private copy of the pinned Basic variant. Verify its actual physics and sound modules, remove irrelevant demo objects by dependency analysis and rebuild the target layout. If unavailable, report the missing input and setup link. |
| `vpw-modules` | Use a clean layout plus explicitly selected systems from the supplied resource examples. Require equivalent physics and sound coverage. |
| `blank` | No VPW dependency. Preserve deterministic 1072 and 1080 controls and public CI fixtures. Never silently downgrade a requested VPW build to this profile. |

**Select components by compatibility.** Index local tables once per digest. Normalize manufacturer, platform, production year, mechanism, SKU, dimensions, pivot, mounting points, material and script dependencies. Rank supplied VPW tables from the same manufacturer and hardware family first. Within that group prefer exact part numbers, then matching dimensions, era and mechanism. A different title can share a bumper or gate while using incompatible flipper geometry. Reject mismatched parts before ranking. Require explicit selection for cross-manufacturer substitutes.

For each requested assembly, maximize compatible reuse across posts, guides, flipper bats, bumpers, slings, gates, targets, troughs, inserts, fasteners, lamp assemblies, materials, meshes and mechanical effects. Inspect the complete dependency set including textures, timers, collections, callbacks and helper functions. Deduplicate by digest and semantic role. Resolve name conflicts deterministically and stop on unresolved dynamic references. Preserve the target machine's dimensions, hardware map and ROM identity. Exclude unrelated rules, game-specific art, music, branding and ROMs. Prefer the parts catalog or procedural fallback for gaps.

Add proposed operations `vpx_resources_doctor`, `vpx_catalog_index`, `vpx_match_components` and `vpx_plan_component_import`. Return a dry-run selection report with source IDs, alternatives, rejection reasons, dependency changes and credits. Lock source and component hashes, version, transformations, author and allowed uses in design/assets.lock.json. Keep local paths private. Invalidate stale selections on digest change. Never modify originals. Track local-use and redistribution approval separately. Public CI uses fabricated equivalents. Report reused, newly generated, substituted and unresolved assemblies against the total requested.

### Default physics and mechanical sound

- **nFozzy and Rothbauerw physics.** Detect the supplied implementation and its era settings before generating code. Bind left, right and auxiliary flippers to the correct pivots, end angles, correction zones, polarity and velocity curves. Rebuild rubber/post collections, dampening, live catches, sling correction and target response where supported. Recompute geometry-dependent triggers and avoid applying the same correction twice. Validate controlled center and tip shots, return travel, cradle, live catch, rubber rebound and sling exits against recorded tolerances for the chosen era.
- **Fleep mechanical effects.** Reuse the supplied local samples and their event routines. Map flipper up/down, sling, bumper, target, gate, spinner, plunger, kicker, drain and ball impacts. Track rolling and ramp loops separately, including nFozzy ramp routines where present. Check position, gain, impact strength, variants, simultaneous balls and loop cleanup. Keep mechanical effects separate from ROM audio. Test missing samples, duplicate handlers, stuck loops and left/right routing. Use event traces for automation and a listening check on the final player.
- **Acceptance.** Require a single event owner per action, no stale demo references, unchanged donor hashes, deterministic offline rebuild and an unmodified candidate playtest. Record which functions and samples were actually exercised. A synthetic CI success cannot certify a local VPW installation.

### Input pack

| Input | Required handling | When to stop |
|---|---|---|
| Manual, revision, schematics, BOM, test menus | Extract tables with page, bounding box, original label, normalized value, reviewer status and confidence. Compare switch matrix with wiring and diagnostics. | A critical row disagrees with its schematic or ROM revision. |
| Authorized local ROM set, controller family and dependencies | Record set ID, hashes, parent requirements, emulator and script include versions, region, NVRAM policy, balls installed, credits/free-play settings. Use a local alias to resolve private bytes. | Missing dependency, unsupported platform, unexpected boot fault or unknown required switch state. |
| Playfield and dimensions | Prefer a bare overhead photo, lens reference, measured playable bounds, flipper centers, drain and shooter landmarks. Keep extras as independent checks. | Missing scale, poor coverage or uncertainty comparable to usable shot clearance. |
| Side and oblique photos, plastics scans, sculpts, rails | Include ruler in the same plane, ramp start/apex/exit heights, underside views and pivot axes. Separate each elevation. | Hidden critical geometry has no constraint. A cosmetic unknown can use a labeled proxy. |
| Optional video | Local clips of attract mode, diagnostics, launch, orbit, ramp return, drains, ball search and moving toys. Retain original timestamps and camera ID. | Do not infer precise timing from edited footage, slow motion without rate data or missing frames. |
| Output profile | Target player/build, format, display, ROM or standalone mode, required shots, allowed asset sources, performance budget and permitted substitutions. | Never silently switch controller, build, or required mechanism. |

### One source of truth

Keep vpx-project.toml and its VPXTool source layout. Add an optional design directory and a generated-file ownership manifest. A design project compiles into an isolated copy of src/table. Existing hand-authored projects continue to work. A human editor save enters through selective import and a reviewed design change. Conflicting changes stop regeneration.

```text
design/machine.json          profile, unit transforms, bounds, ball inventory, assumptions
design/evidence.json         input digests, pages, crops, frames, uncertainty and rights
design/hardware.json         switches, outputs, polarity, diagnostics, controller mapping
design/layout.json           anchors, surfaces, centerlines, Z, collision and shot graph
design/mechanisms/*.json     device instances, travel, state machines and dependencies
design/assets.lock.json      catalog revisions, part IDs, materials, hashes and credits
design/scenarios/*.json      inputs, observations, deadlines and tolerances
design/toolchain.lock.json   workers, versions, templates, renderer and device profile
private/                     ignored source media, ROMs, NVRAM and private logs
runs/<job>/<attempt>/        isolated project, build receipt, reports and previews
```

Every object has a stable ID independent of display name and stream order. The same ID joins evidence, native objects, visual meshes, script handlers and tests. Permit one device to own several objects. Reject duplicate names case-insensitively, unresolved references, mismatched units, cyclic generation and unsupported fields. For example, this illustrative device has no invented switch number.

```json
{
  "id": "shooter.exit",
  "kind": "one_way_gate",
  "anchor": "landmark.gate_exit",
  "collision": "native_gate",
  "visual": "catalog.gate_or_proxy",
  "sensor": "shooter.lane",
  "evidence": ["photo.top.gate", "manual.launch"],
  "tests": ["launch.clears_lane", "launch.no_return"]
}
```

MCP proposals include `vpx_design_preflight`, `vpx_design_plan`, `vpx_design_compile`, `vpx_layout_overlay`, `vpx_check_clearance`, `vpx_validate_bindings` and `vpx_evidence_import`. Pass root-relative paths, profile IDs and expected hashes. Return small summaries, changed IDs and artifact paths. A separate proposed `vpx-build run` command orchestrates jobs outside MCP. It owns timeouts, cancellation, cached stages and a maximum of three repair attempts after the initial build. Do not allow arbitrary commands from a manifest.

## 4. External tools and integration decisions

Install only what a profile needs. The core build should work with a pinned Rust binary and its embedded VPXTool. A Windows gameplay worker needs the approved VPX installation and dependencies. Add the media, Blender and controller workers independently. Links describe upstream functionality, not tested interoperability with this checkout.

| Tool | Interface and priority | Specific use and boundary |
|---|---|---|
| [jsm174/vpx-editor](https://github.com/jsm174/vpx-editor#ai-assistants-mcp) · [MCP setup](https://github.com/jsm174/vpx-editor/blob/main/docs/mcp/getting-started.md) | Desktop MCP, first integration experiment | Already advertises blank/GLF starters, object and mesh editing, 2D/3D screenshots and VPinballX boot tests. Attach explicitly to a disposable candidate. Test camera repeatability, error reporting and file mutations. Import screenshots and logs. Keep headless CI independent of a desktop session. |
| [Docling MCP](https://github.com/docling-project/docling-mcp) | Local MCP or library, manual profile | Convert PDF pages to structured data. Preserve original diagrams and inspect rotated headers, merged cells, missing rows and symbols visually. Use conventional OCR as a second reading for disputed labels. |
| [FFmpeg and ffprobe](https://ffmpeg.org/documentation.html) plus [video-understanding-mcp](https://github.com/kwacky1/video-understanding-mcp) | CLI for repeatability, optional local MCP for discovery | Probe time base and rotation. Use source-PTS scene and cadence samples for contact sheets. The MCP documents a 24-frame cap per request. Decode dense windows with FFmpeg for fast events. No audio processing required. |
| [OpenCV](https://github.com/opencv/opencv) | Python worker with narrow custom API | Lens correction, landmark fitting, per-plane rectification, masks, tracking, calibrated projections and error metrics. Save transforms and inverse tests independently of the editor. |
| [PhotoCraft](https://github.com/storytold/photocraft/blob/main/docs/mcp.md) | Native stdio MCP and CLI, art profile | Use scoped input/output roots for manual masks, layered touch-ups, glare cleanup, transparent plastics and exports. Pin a tested command set. Keep raw measurement images immutable. |
| [Blender](https://www.blender.org/) plus [MCP for Blender](https://github.com/ahujasid/mcp-for-blender) | Background Blender for builds, optional interactive MCP | Use interactive scene inspection and artist correction. Commit reviewed Python recipes for repeatable placement, UVs, decimation and export. Disable unnecessary online services and telemetry. Safe mode is a precaution. Isolate the session because the bridge can run Python. |
| [pinball-parts](https://github.com/vbousquet/pinball-parts) | Versioned Blender library, no MCP required | Index tags, manufacturer aliases, dimensions, origin, quality and shared dependencies. Reference a pinned local checkout. Export selected parts only. |
| [vpx_lightmapper](https://github.com/vbousquet/vpx_lightmapper) | Optional Blender add-on, late stage | Import a disposable table, set cameras, bake lighting and review proposed changes. The author describes pre-alpha status. Qualify Blender/add-on versions separately from the modeling environment. |
| [COLMAP](https://github.com/colmap/colmap) | Optional CLI | Reconstruct matte, textured sculpts from overlapping views with known scale. Reject weak registration. Model polished wire, translucent ramps and moving pieces parametrically. |
| [PinMAME](https://github.com/vpinball/pinmame) and [VPX](https://github.com/vpinball/vpinball) | Native library probe and actual player, private worker | Exercise controller behavior separately, then verify the real VPX/VPM combination and effective script. Pin dependencies for each platform. No ROMs in public jobs. |

**Blender decision.** Do not refactor a general Blender MCP into the MIT Rust server. The inspected bridge declares GPLv3 and permits broad Python execution by default. Build a small VPX-specific recipe interface such as catalog.lookup, part.place, rail.sweep, plastic.extrude, mesh.validate and view.render. Each request references a job directory and a typed recipe. The worker yields scene, mesh, preview, bounds and dependency receipts. Interactive work becomes reproducible only after it is captured in a recipe or a versioned approved asset. Do not depend on chat history or a running artist's scene.

**PhotoCraft example** using the upstream headless interface with job-local directories and a write root prepared in advance.

```sh
photocraft-cli mcp --headless --automation-read-root ./job/input --automation-write-root ./job/output
```

### Other GitHub work worth reusing

This is a targeted ecosystem survey across authoring, parsers, emulation, testing, plugins and conversion. Forks, private repos and unindexed projects make an exhaustive claim inappropriate. Check licenses, releases and fixture parity before adopting code. A link is a candidate for evaluation, not permission to redistribute.

| Repository | Action |
|---|---|
| [francisdb/vpin](https://github.com/francisdb/vpin), [vpxtool](https://github.com/francisdb/vpxtool), [ajbergh/vpxtool-109](https://github.com/ajbergh/vpxtool-109) | Keep one production serialization path. Compare vendored changes to upstream and the fork. Probe upstream generated item meshes, whole-table glTF export and [preliminary VPZ](https://github.com/vpinball/vpinball/blob/master/docs/VPZ%20File%20Format.md) separately. Use glTF for previews. Keep VPZ behind a conversion experiment until loss tests pass. |
| [francisdb/vpx-format-history](https://github.com/francisdb/vpx-format-history) | Add a parser compatibility matrix using upstream fixtures where permitted. Read support never implies write support. |
| [francisdb/vpinball2d](https://github.com/francisdb/vpinball2d) | High-value early experiment. Its documented offscreen mode, teleport, contacts and JSONL telemetry are a useful model for repeatable shot tests. Compare a simple lane with VPX. Keep it advisory for Z, actual script and controller behavior. |
| [rrzz/vpxcompat](https://github.com/rrzz/vpxcompat) | Reuse existing compatibility knowledge and compare script/catalog diagnostics against current native reports. Track provenance for any authorized ports. |
| [freezy/VisualPinball.Engine](https://github.com/freezy/VisualPinball.Engine), [vpdb/vpx-js](https://github.com/vpdb/vpx-js) | Study device abstraction, transforms and independent file interpretation. Avoid adding Unity or a second runtime to the required build. |
| [dcbenji/vpx-claude-plugin](https://github.com/dcbenji/vpx-claude-plugin), [mpcarr/vpx-glf](https://github.com/mpcarr/vpx-glf), [vpinball/vpx-gmc-plugin](https://github.com/vpinball/vpx-gmc-plugin) | Review authoring conventions and build a separate original-game profile if useful. GLF/MPF or a media controller is optional for originals. Do not layer duplicate scoring rules over a ROM. |
| [jsm174/vpx-sample-plugin](https://github.com/jsm174/vpx-sample-plugin) | Examine plugin lifecycle and script bridge if logs and editor boot probes are insufficient. Verify the target ABI before depending on telemetry hooks. |
| [mkl66/vpx_optimizer](https://github.com/mkl66/vpx_optimizer), [sharkusk/vpx109-migrator](https://github.com/sharkusk/vpx109-migrator) | Reference post-build asset audits and deployment layout. Any re-encoding creates a new candidate and invalidates prior runtime sign-off. |

## 5. How the reconstruction should work

### Measurements, photos and stills

1. Hash originals. Separate bare wood, populated playfield, raised assemblies, underside and gameplay views. For video, store source digest, presentation timestamp and time base, shot ID, crop, blur and glare scores. Select sharp frames with varied occlusion. Use dense frames around contact, coil firing and ball exit. Do not use decoder frame number as elapsed time on variable-rate footage.
2. Correct lens distortion first. Fit each plane with at least four widely separated non-collinear correspondences and reserve additional landmarks for independent validation. Register moving-camera clips per segment. Export raw pixel ↔ rectified pixel ↔ millimeter ↔ VPU ↔ Blender matrices including axis and handedness. Round-trip three asymmetric markers to catch mirrored exports.
3. Correct a scale inconsistency in the supplied research. Under its 50 VPU per 1-1/16 inch ball assumption, the scale is about 47.06 VPU/in. A 20.25 × 42 inch rectangle is approximately **953 × 1,976 VPU**. The quoted 952 × 2,162 implies about 45.94 inches of height. Confirm whether cabinet, apron and playable boundaries differ before fitting. Never stretch the Y axis merely to fill a template.
4. Trace inserts, pivot centers, posts, rubber outlines, walls, ramps and gates. Maintain a raw evidence layer and a separate cleaned texture layer. Produce an SVG with confidence bands, collision footprints, swing arcs, numbered switches and a ball-scale grid. Overlay reopened VPX geometry on held-out photographs so a compiler transform bug is visible.
5. Use signed distances for fixed obstacles and swept volumes for moving devices. Expand obstacles by ball radius plus uncertainty, account for wall thickness and measure actual underside clearance above the running surface. Treat one-way gates, jump paths, kickers and intentional traps separately. Report disconnected shot paths and the narrowest margin with a crop. A nominal 50-unit opening has no tolerance for a 50-unit ball.

### A reusable parts and mechanism library

- Scan pinned Blender assets offline. Resolve shared textures and node groups. Capture canonical SKU, aliases, source path, asset name, dimensions, pivot, local axes, variants, quality tags, author, license and digest. For example, the parts README associates Stern 550-5034-01 and Williams 03-7542-13 with the same post. Test lookup both ways.
- Match BOM and measured footprint first, then rank scan/measurement quality above photo estimates and imprecise models. Reject ambiguous dimensions or pivots. Emit a neutral proxy when an optional visual is missing. Preserve attribution and flag the library's CC BY-SA terms and separate Thin Film Interaction node group exception before publishing.
- Each mechanism recipe emits native collision, sensors, optional render mesh, material, event bindings, held-ball capacity, animation and test vectors. A flipper needs a pivot, rest/end angles, tapered rubber envelope, power and return behavior. A trough needs slots, polarity, eject path and jam handling. A visible mesh must not create a second collider.
- Rail sweeps use measured centerlines, gauge, section, crossbars and supports. Compare the resulting height samples against [VPX ramp evaluation](https://github.com/vpinball/vpinball/blob/master/src/parts/ramp.cpp#L321). Distinguish endpoint interpolation and point Z offsets. Test wire types, transitions and narrow seams in the pinned player. Use segmented proxies where actual banking cannot be represented. Never infer correct physics from the rendered mesh.
- Simplify plastic alpha contours, preserve holes, reject self-intersections and use explicit surfaces or triangulated UV meshes. Keep lamps, flashers, GI and animated pieces separately addressable. For Lightmapper, preserve an unbaked master. Diff all script, object, asset and collision changes from its exported table. Fail on unexplained changes and rerun gameplay on the baked candidate.

### Controller and runtime

Create a machine-family adapter. A conventional WPC machine with a documented trough and few moving toys is a proposed first private target. The actual pilot depends on available authorized evidence. Distinguish manual switch labels, electrical NC/NO state, logical active state, emulator number and VPX event. Model dedicated switches outside the matrix, coin door, interlocks, flipper enable, optos, pulses, GI, display, sound board and startup ball count.

Use the [libPinMAME API](https://github.com/vpinball/pinmame/blob/master/src/libpinmame/libpinmame.h) in a separate probe. Check the installed ABI, run a known set, apply switch states and collect changed solenoids, lamps and GI through one collector. Replay a known initial state and bounded stimuli. Pin clean and initialized NVRAM profiles separately. A quiet lamp by itself is ambiguous. Require known game state, expected transition and timing window before diagnosing polarity. Prefer diagnostic menus and measured traces over speculative ROM analysis.

Generate platform-specific includes, controller initialization, key handlers, trough and saucer handling, switch events, coil callbacks, lamp mapping and shutdown from validated templates. Lint case-insensitive names, undefined variables, duplicate event handlers, missing includes, callback targets and sidecar script precedence. Keep user code in separate modules. Bind the effective script hash, player, emulator, includes, settings and candidate to every runtime report.

## 6. Delivery roadmap

These are proposed PRs, not existing GitHub issue numbers. Open two tracks immediately. One proves the current Lab runtime and the other proves both VPW starter and blank generation. Converge on the same scenarios before adding art.

| PR | Depends on | Scope and exit test |
|---|---|---|
| 01 · Capability baseline | Existing repository | Compare both locked VPin paths on root, Lab and generated 1080. Record item names, counts, dimensions, drag points, asset hashes, materials, collections, effective script and integrity. Reconcile README. Add missing-field and unsupported-version tests. Inventory local VPW resources with a read-only doctor command. Test absent, renamed and incompatible Basic variants using synthetic fixtures. |
| 02 · Known-good runtime control | Existing Lab | Complete deployment-context candidate retrieval and manual checklist under RC-05/06/09/17/19. Try VPX Editor MCP against a copy, capture boot errors on a deliberately failing original fixture and verify no mutation. If Lab fails, preserve the failure as a regression. Capture a separate VPW Basic boot and dependency baseline on an authorized copy. Keep Lab results independent. |
| 03 · VPW starter and blank compiler | 01 | Add schema, manifest ownership and validated empty 1072 bootstrap, then a tested 1080 constructor. Use fresh run directories. Compile, assemble and reopen twice with stable semantic output. No donor file for blank builds. Never overwrite sources. Reject unsupported format combinations. Implement vpw-basic by default, vpw-modules on explicit selection and blank for controls. Apply the no-donor requirement only to blank builds. Verify offline staging, source immutability, changed hashes and missing-resource diagnostics. |
| 04 · Playable strip with nFozzy and Fleep | 03 | Add table bounds, slope, glass, flipper geometry, power, rubber, plunger, gate, trigger, drain, ball release, one scoring target and standalone script. Generate named collections and events. Test 400 items and a 250 KiB synthetic script separately for throughput. Wire the supplied nFozzy physics and Fleep mechanical events into a second VPW build of the strip. Retain a standalone blank control. Reject duplicate handlers and stale demo references. |
| 05 · Runtime receipts | 02, 04 | Convert the Lab checklist into scenario data. Capture logs, timed inputs and screenshots in a disposable Windows worker. Reject stale hashes, crashes and missing observations. Prove a complete game cycle on the newly generated strip. Compare flipper center/tip trajectories, catches and rebounds. Verify positional sound dispatch, simultaneous balls and loop termination on the VPW candidate. |
| 06 · Evidence intake | 01 | Manual OCR and BOM, photo registration, timestamps, confidence overlays and measurement requests. Use a known synthetic board photographed at angles. Detect a swapped landmark, wrong scale and a deliberately ambiguous switch. Index supplied VPW tables by manufacturer, platform, era, BOM aliases and geometry. Produce ranked reusable components with source hashes, permissions and rejected alternatives. |
| 07 · Layout and clearance | 04, 06 | Implement SVG and readback overlays, clearance and shot graph. Add walls, rubber, posts, slings, gates, targets, ramp profiles and wireforms. Catch narrow lanes, impossible underpasses and double collisions. Compare one offscreen 2D trace with VPX. Recompute nFozzy correction zones, rubber collections and sling endpoints after layout changes. Reject incorrect pivots and overlapping colliders. |
| 08 · Controller adapter | 05, 06 | Implement hardware schema, private PinMAME probe, standalone mock and first VPM template. Reproduce credit → start → eject → shooter → scoring switch → drain → next ball. Wrong polarity, missing ROM and disabled coil must produce distinct failures. Merge the target controller bindings with starter events exactly once. Test that donor ROM identity, rules and output callbacks cannot leak into the generated project. |
| 09 · VPW component reuse and Blender | 06, 07 | Build catalog index, aliases, part placement, plastic extrusion, wire sweep and mesh validator. Test a post, flipper, ramp and custom sculpt proxy. Confirm that enabling visuals leaves the collision and hardware manifests unchanged. Prefer matching same-manufacturer VPW parts before Blender generation. Resolve complete dependency sets. Test duplicate names, missing textures, incompatible dimensions, deduplication, credit tracking and original hash preservation. |
| 10 · Automated repair | 05, 07, 08 | Classify failures, edit only relevant typed fields, regenerate downstream stages, rerun affected scenarios and full final suite. Stop on repeated signatures, lack of improvement or budget exhaustion. Never change expected test outcomes to pass. Repair broken bindings locally. Keep locked donors immutable. A changed donor digest requires fresh selection and validation. Never disable physics or sound assertions to achieve a pass. |
| 11 · Art and optimization | 09, 10 | Add PhotoCraft recipes, permitted mechanical sound assets, materials, POV, optional lightmap export, texture budgets and performance measurements. Compare all lamps off/on, single lamp, GI and flasher states. Confirm final uninstrumented behavior again. Verify Fleep coverage and routing with a listening checklist. Report reused versus generated assemblies, attribution and assets excluded from distribution. |
| 12 · Blind pilot and release | 10, 11 | Freeze compiler, adapters and tests. Run a second unseen supported input pack with no manual project edits. Publish sanitized metrics and documented limitations. Keep independent approval and rollback under the existing release process. Run a held-out VPW Basic build offline with pinned same-manufacturer resources and a separate blank control. Report physics, sound, reuse and unresolved evidence independently. |

Prioritize missing fields by the fixture that needs them. After PR 04, add hit properties, target type, kicker height, gate limits, ramp visibility and wire type, trigger shape and scale, timers and materials. Next add moving primitives, lighting states, POV, metadata, grouping and text. Require typed ranges, write/readback tests and player evidence before declaring each field supported.

## 7. Test plan and operational safeguards

### First acceptance suite

| Scenario | Required observations | Diagnostic distinction |
|---|---|---|
| Boot and reset | Expected script digest, initialization marker, legal ball inventory, controller ready where needed | Missing dependency versus script failure versus controller fault |
| Credit and start | Credit or free-play state, game transition, trough eject pulse and shooter occupancy | ROM mapping versus coil callback versus blocked physical path |
| Launch | Plunger travel, exit gate passage, lane sensor clears, first switch hit | Plunger energy versus lane geometry versus inverted switch |
| Both flippers and sling | Rest, actuation, return, actual ball contact and expected sensor activity | Animation-only movement versus live collision |
| Shots and locks | Required ordered sensors, destination and return within specified window | Diverted path, trapped ball or missing trigger |
| Drain and restart | Drain, trough refill, next ball, game over and restart with correct total balls | Duplicate spawn, missing ball, unhandled end-of-game |
| Final copy | Same runtime profile, uninstrumented launch, real inputs and independently observed results | Harness success cannot substitute for final evidence |

Illustrative repair rule: if the ROM emitted an eject pulse but the shooter remained empty, inspect the callback and the ball release path. If the shooter sensor changed but the ball did not move, inspect sensor and mechanical state independently. Do not globally raise coil strength. Store the failing run, patch, before/after trace and reason for acceptance or rollback.

**Proposed pilot gates** to tune against the control. Require no unresolved critical mappings, all required scenarios observed, three successful cold starts and ten complete ball cycles with no unexplained inventory changes. For calibrated planar landmarks start with a 95th percentile error of at most 2 VPU, and require uncertainty below the available clearance margin. Report actual values. For skill shots compare success across a fixed range of launch conditions, not a single lucky hit. Measure frame times and memory on a specified rig before setting a performance threshold.

Track first-attempt pass rate, unattended success after repair, evidence requests, human edits, elapsed time per stage, repeated failures, proxy count and reproducibility. Report numerator and denominator by machine family. A rerun of the same machine measures repeatability. A held-out machine measures generalization.

### CI architecture

- **Public PR** runs schema checks, synthetic extraction, unit tests, compiler round trips, reference and script audits, negative scenarios and sanitized artifact review. Never run arbitrary PR scripts on a trusted cabinet or hand an untrusted fork private assets.
- **Private worker** accepts only an approved job digest from trusted sources. Use a disposable offline Windows VM or dedicated test host with a usable graphics session, no personal mounts, clean NVRAM, limited runtime and process cleanup. Disable physical cabinet outputs. Do not assume a GUI-free VPX mode. Record unavailable telemetry as unknown.
- **Evidence import** checks the exact project, source tree, output, effective script, renderer, dependencies, test suite and result hashes. Bind evidence to the existing review receipt. Preserve deployment, playtest and publication as separate decisions.
- **Release** keeps licensed ROMs, private media, NVRAM and raw logs outside GitHub. Generate a credits and redistribution inventory for every shipped component. Hold any asset with unresolved rights. Any material change after testing requires a fresh verdict.

## 8. What to do first

Start PRs 01 and 02 before writing a Blender bridge. The first demonstration should take a locally pinned VPW Basic starter, an empty output directory, a small measured layout and an original control specification, then produce a playable shooter lane, two flippers, one scoring target, a drain and a second ball. Show the same job failing when the lane is deliberately pinched or the drain handler is removed. Those two negative controls prove the pipeline can detect a broken table.

The biggest unknowns are reliable observability in the chosen player build, authoring parity across the two serializers, and the completeness of the first machine's evidence. Resolve them before investing in photorealistic reconstruction.