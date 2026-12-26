# Changelog

## 0.2.0-beta.1 — third public beta (published 2026-12-26 as `v0.2.0-beta.1`)

This beta rolls up every change since the published `0.1.0-beta.1`. The `0.1.0-beta.2` version bump merged in PR #72 was never tagged or published and is superseded by this release.

- The MCP server reports its version from `Cargo.toml` (`CARGO_PKG_VERSION`) instead of a second hardcoded string; the release workflow `VERSION`, release checklist, install guide, release notes and this changelog are kept in step by a test.
- 145 MCP tools (135 read-only and ten write-capable tools), reconciled with the live `tools/list` by `scripts/tool_inventory.py`.
- `vpx_read_vpinball_reference`: an embedded Visual Pinball 10.9 reference derived from the upstream `vpinball/vpinball` `docs/` folder at a pinned commit — flavours and file layout, the 10.8 vs 10.9 physics profile and recommended values, nudging/plunger input and latency, lights/HDR/stereo/VR/mobile, scripting and the VPM core scripts, the script API surface (553 properties, 75 method signatures), the VPZ pack format and the 10.9 release digest. Read-only, no table path, no network; the upstream text is not copied because its licence cannot be adopted by this MIT project.
- Player support policy: Visual Pinball 10.9 build 7328 is the minimum supported player build, newer builds are accepted, and `controller.vbs` resolves from the player's scripts folder. A first real player session is recorded as evidence (`examples/runtime/strip-boot-and-input`) with its limits.
- From-scratch engineering roadmap slices, each a tested CLI command: `--vpin-differential` and `--vpw-resources-doctor` (capability baseline and VPW resource inventory), `--runtime-control` and `--runtime-receipt` (candidate/checklist binding, receipt import and the `source: player` guard), `--design-compile` (typed machine design into a fresh 1072/1080 run directory with ownership manifest and no-clobber publication), `--layout-check`, `--repair-plan`, `--controller-adapter` (hardware manifest checks and mock trace), `--vpw-parts` (pinned catalog placement), `--blender-jobs` (deterministic headless Blender plastic, wire and proxy jobs with mesh validation and asset receipts), `--photocraft-recipe` (headless photo editing through PhotoCraft's MCP server) and `--cinemagi-plan` (CinemaGI baked-light bind generation, runtime-limit checks, manual lamp audit and host-script lint).
- Documentation: the Visual Pinball 10.9 reference (`docs/vpinball/`), the CinemaGI baked-light method (`docs/CINEMAGI.md`) and the from-scratch roadmap progress record; a full documentation pass adds the [tutorial](docs/TUTORIAL.md), [What can I do with VPX MCP?](docs/WHAT_CAN_I_DO.md), [Requirements](docs/REQUIREMENTS.md), [Companion MCPs and tools](docs/COMPANION_MCPS.md), the [CLI and environment reference](docs/CLI_REFERENCE.md), [Troubleshooting](docs/TROUBLESHOOTING.md), [FAQ](docs/FAQ.md) and [Glossary](docs/GLOSSARY.md), and refreshes the README, getting-started guide, how-to, capabilities and documentation index.
- Landing page: the README is rewritten as a concise landing page with an SVG banner (`docs/assets/banner.svg`), a workflow overview table and links to the new guides.

Limitations: trusted local inputs only; source writes experimental; no runtime script execution, gameplay certification, arbitrary deletion/reindexing, or cascading rename. Dynamic references may be missed by static audits; exact screenshot pixels do not establish perceptual equivalence. Lightmap renders, materials/POV, permitted mechanical sound assets, texture budgets and independent human playtest sign-off remain open.

## 0.1.0-beta.1 — first public beta (published 2026-12-23 as `v0.1.0-beta.1`)

- Native VPXCompat scans produce effective-script evidence, targeted manual tests and schema-v1 snapshots for 19 version deltas and 22 additional checks. CI rehearses two pinned generated revisions with advisory findings and mandatory coverage checks.
- 137 MCP tools (129 read-only and eight independently gated write-capable tools).
- Project checks reject Git revision drift and unverified script bytes. Deployment evidence tracks the scope of eligible folder overrides. Re-record those deployments after upgrading.
- GT-01–03 add no-clobber project initialization, extraction baselines, verified build receipts and stale/invalid build checks.
- CI-01–04 add exact script inventory, pinned player lookup, override conflict reporting and separate deployment evidence.
- CI-07–08 add explicit player-profile comparison and source-linked affected/unaffected/fix evidence; unlisted targets remain unknown and no detector or player execution is claimed.
- CI-14 adds deterministic JSON/Markdown diffs for caller-supplied compatibility finding snapshots. It requires identical analysis context and reports coverage loss as unassessed; the new producer shares this format.
- GT-15 adds an initial standalone stdin/stdout command for the snapshot diff with stable exit codes; GT-15–19 now also exercise the producer and independent builds.
- GT-05–06 add generated failure and drift regressions and full Python unit-test discovery in CI.
- GT-04 extends the project round-trip report with stored change classification, source loss evidence and optional repeated assembly.
- Native inspection, static dependency/script diagnostics, table consistency audit and semantic comparisons.
- 219 object fields: 149 numeric, 35 boolean/RGB/integer and 35 references; seven global numeric fields.
- Creation of 17 object types, control-point authoring, embedded media, legacy/modern materials and collections.
- Reviewed copy and source writes, retained backups, recovery, independent batches and 23 single-stage dependent sequence operation kinds.
- Versioned table-project workflow, scoped editor-save review, portable change sets and conservative common-base contribution merges.
- Static OBJ and restricted embedded glTF/GLB mesh import, inspection, export and optimization previews.
- Explicit-reference planar group transforms for canonical invisible triggers, supported shaped lights/flashers and transformed center anchors across supported object layouts, per-domain object field change summaries, ranked mesh-preview review candidates and cross-domain resource profiles, static asset observations with bounded PNG/JPEG and plain-PCM structural checks, physics/framework candidates, VPX 10.8 desktop lighting with primitive/flasher rendering inventories and grouped unresolved stored image/material references, timer event candidates and metadata-gated screenshot comparisons.
- Read-only Codex/VS Code setup preview and an in-repository table-project starter; no persistent client settings or table assets are changed.
- Windows x64 release packaging; Linux/macOS CI and packaged smoke remain disabled. VPXTool is embedded in the server executable.
- SHA-256 checksums, license inventory and dependency SBOM included in release packaging.

Limitations: trusted local inputs only; source writes experimental; no runtime script execution, gameplay certification, arbitrary deletion/reindexing, or cascading rename. Dynamic references may be missed by static audits; exact screenshot pixels do not establish perceptual equivalence. Generated fixtures validate supported layouts, not arbitrary real-world tables. See docs/CAPABILITIES.md and SECURITY.md.
