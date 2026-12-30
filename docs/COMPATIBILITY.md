# VPX compatibility engineering plan

[VPXCompat refactor tracker](https://github.com/ajbergh/vpx-mcp/blob/main/internal/VPXCOMPAT_REFACTOR.md) · [Engineering roadmap](https://github.com/ajbergh/vpx-mcp/blob/main/internal/ROADMAP.md) · [GitHub pipeline](https://github.com/ajbergh/vpx-mcp/blob/main/internal/GITHUB_PIPELINE.md) · [Table engineering](https://github.com/ajbergh/vpx-mcp/blob/main/internal/TABLE_ENGINEERING.md)

**Supported player builds.** Visual Pinball **10.9 build 7328 is the minimum supported build**. Every newer 10.9 build is supported as well, so a runtime scenario names the minimum build it requires, a receipt may report any newer 10.9 build, and the receipt importer records the build that actually ran (`minimum_player_build`, `scenario_player_build`, `receipt_player_build`). A receipt below the scenario's build, or below 7328, is a `player_profile_mismatch`; a scenario that asks for less than 7328 is invalid input. The `VPX_PLAYER_EXE` environment variable names the player executable; the `scripts` folder next to it is where `controller.vbs` lives, so the resource doctor resolves that dependency from the player instead of treating it as missing.

**Decision, 19 December 2026.** Build compatibility analysis into the Rust server and preserve the GT-01–34 delivery sequence and R09–26 safety requirements. CI-01–04 cover script identity and deployment. CI-05–24 track subsequent compatibility work.

## Origin and scope

The project maintainer reports receiving permission from the owner of [rrzz/vpxcompat](https://github.com/rrzz/vpxcompat) to refactor the capabilities needed for this project. Base the first port on [ebb5bde](https://github.com/rrzz/vpxcompat/tree/ebb5bde5a8a026a43ce97461bb618e6190c59c45). Preserve attribution and applicable notices. Record upstream file, revision, adapted behavior, deliberate differences and fixture evidence in each port PR. This records project-specific permission. It does not assign a new upstream license or establish redistribution rights for third-party data, scripts, artwork or tables.

Use Go as an optional development reference on synthetic or authorized inputs. Keep production independent of Go, external scanners, live network access and any specific table generator. Compare structured results after removing paths, ordering and volatile metadata. Explain mismatches against pinned player sources. Do not import a private library index or publish table content as test data.

The current upstream VPXCompat `master` still resolves to reviewed baseline `ebb5bde5a8a026a43ce97461bb618e6190c59c45`. This increment also reviewed Visual Pinball's immutable 10.8.0 build-2051 source (`28dd6c3c73949379bfb6a55cfeb6a6b89bc99523`), 10.9 Beta 2 build-7328 source (`01908a0fbcfed59c40bb37f69bade2c36c857fe0`), and current upstream source (`c36dd0480e4d424788fe2541d277b2290c147404`). Build claims below cite immutable source/issue revisions and are not player execution results.

| Reference at the reviewed revision | Rust responsibility | Deliberate adaptation |
| --- | --- | --- |
| [main.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/main.go) | Discovery, sidecars, scan policy, caching | Keep existing authorized inspection available. Report unsupported coverage explicitly for older/newer layouts and conversion markers. |
| [script.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go) | Script identity, static evidence and reviewed matching | Reuse existing parsers and edit plans. Keep raw bytes distinct from decoded display text. |
| [delta.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go) and [issues.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/issues.go) | Version deltas and upstream issue detectors | Separate detector, evidence, target applicability, severity and suggested manual test. |
| [Catalog design](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/catalog/README.md) | Local revision history, rule links and optional snapshots | Keep local paths private. Export only reviewed, allowlisted fields. |

## Delivery and acceptance

P0 establishes trustworthy deployment and PR evidence. P1 expands analysis and reviewed remediation. P2 is optional library scale work. Each completed row needs a commit, positive and negative tests, coverage limits and a sanitized report or workflow link.

### A. Script identity and version foundations

| ID | Priority | Acceptance test |
| --- | --- | --- |
| CI-01 | P0 | Inventory embedded bytes and eligible external VBS files, including same-stem and folder-name variants. Hash exact bytes. Test empty, mixed-ending, non-UTF-8 and inaccessible inputs. |
| CI-02 | P0 | Resolve against explicit player build, platform and ordered search policy. Return selection trace, scope and unresolved ambiguity. Test each precedence combination and missing environment. |
| CI-03 | P0 | Detect shadowed edits, case collisions, stale overrides and a shared folder script affecting multiple variants. Report identical bytes and different origins separately. |
| CI-04 | P0 | Bind the deployment profile and selected script to GT-02/03 evidence. A sidecar-only edit or removal must invalidate deployment evidence even if table bytes stay identical. |
| CI-05 | P0 | Implemented — strict versioned JSON Schemas and Rust validation for stable IDs, reviewed sources, explicit build ranges, confidence, registered detector IDs, existing-service prerequisites and manual playtests. Duplicate IDs, unknown detectors and invalid ranges are rejected. Two reviewed build rules link to native detectors. |
| CI-06 | P0 | Implemented — [tested coverage matrix](COMPATIBILITY_MATRIX.md) and [sanitized evidence report](COMPATIBILITY_EVIDENCE.json) distinguish explicit player build/platform from saved layout. 1072 and 1080 have generated structural evidence; 1081–1089 and 1090+ remain incomplete/unsupported by this evidence. |

### B. Version-aware analysis

| ID | Priority | Acceptance test |
| --- | --- | --- |
| CI-07 | P0 | Partially implemented — `vpx_compare_player_versions` evaluates 1–8 explicit profiles independently, including historical 2051/7328, later/unknown profiles and disabled rules. No saved format is consulted; detector and player execution are explicitly false. The native pair tool compares two tables under the same profiles. |
| CI-08 | P0 | Partially implemented — v2 rules link explicit affected/unaffected reports and source-reviewed fixes/changes to reviewed immutable source revisions. Unlisted build/platform pairs are `unknown`, not assumed fixed or compatible. Scans attach build assessments to static candidates. Most checks still lack exact build evidence. |
| CI-09 | P1 | Implemented — Literal rapid and repeated calls join unique audio metadata. Dynamic, external, malformed and ambiguous sound inputs retain gaps. No playback. |
| CI-10 | P1 | Partial — Selected-source API, DIP, plugin, storage, input and include checks. Dynamic execution is incomplete. No host plugin verification. |
| CI-11 | P1 | Implemented — Straight visible wall edges, camera and capture candidates. Smooth segments and ambiguous names retain gaps. No rendering claims. |
| CI-12 | P1 | Implemented — Timer, gate, kicker, tuning and VPW observations, modern suppression and optional numeric ranges. No simulation or writes. |
| CI-13 | P1 | Partial — Each evidence row carries a deployment-bound manual plan. Operators must recheck the digest. No automatic invalidation of exported plans. |
| CI-14 | P0 | Partially implemented — `vpx_compare_compatibility_findings` produces deterministic JSON and Markdown for caller-supplied snapshots. The local headless two-root review also assembles and verifies each project, analyzes both tables under the same explicit profile, and diffs their snapshots in-process. Matching profile, engine/catalog/configuration digests and check/version sets are required; incomplete opposite-side coverage yields `unassessed`, never `resolved`. Reports use stable finding IDs and reason codes rather than paths or source text. The generated friction fixture verifies zero new findings independently from native-setting changes. Hosted snapshot generation, independent external trust pins and required-policy integration remain open. |

#### CI-14 snapshot contract

Each schema-v1 snapshot identifies its source by SHA-256 and binds the player
profile, rules catalog, analysis configuration and engine with matching
identities. Its bounded check list records stable check ID/version identifiers, coverage status
and a stable reason code for incomplete, unsupported, skipped or errored checks.
The base and candidate must have the same check IDs and versions. Findings use
a stable lowercase SHA-256 identity derived from check, rule and normalized
subject identity; severity and changing evidence are not part of that identity.
The report contains only these identifiers, severities, hashes and coverage
codes, not paths or source text. New/resolved requires complete coverage on the
side where the finding is absent; otherwise the difference is unassessed.
Skipped and unsupported checks cannot claim findings, while incomplete/error
checks may retain findings already collected. The tool compares supplied
snapshots only and does not attest their provenance or detector correctness.

### C. Local library intelligence

| ID | Priority | Acceptance test |
| --- | --- | --- |
| CI-15 | P1 | Opt-in SQLite index outside projects, schema migrations and bounded reads. Test rebuild after interruption and deletion of local metadata. |
| CI-16 | P1 | Track exact binary, semantic coverage, embedded script, effective script and project revisions separately. Equal scripts must not collapse different tables. |
| CI-17 | P1 | Incremental scans invalidate on script selection, mode, profile, rules or snapshot changes. Verify uncached integrity, editing and release paths. |
| CI-18 | P1 | Match optional local [VPS snapshots](https://virtualpinballspreadsheet.github.io/) by title, maker and year. Record digest, ambiguity and maintainer confirmation. Never infer release identity or rights from a title. |
| CI-19 | P1 | Partial — Pinned local index and verified digest-named replacement matching. Broader library identity and community review remain. |
| CI-20 | P2 | Read-only ZIP member and companion discovery. Limit member count, total expanded bytes, ratios, nesting and time. Reject unsafe paths and ambiguous duplicates. |

### D. Community workflow

| ID | Priority | Acceptance test |
| --- | --- | --- |
| CI-21 | P2 | Export sanitized JSONL with explicit approval. Reject private paths, raw script content, unexpected fields and broken record links on import. |
| CI-22 | P1 | Partial — Strict data, registered prerequisites and fixture coverage. Independent baseline enforcement and exception expiry remain. |
| CI-23 | P1 | Partial — Pinned template and two clean example builds plus synthetic sidecar drift exercise all four outcomes. Real table PR routing and independent trust remain. |
| CI-24 | P1 | Offer evidence-linked remediation through existing typed previews and change sets. Revalidate the base and effective script immediately before publishing a new copy. Verify the result and recovery path. |

## Engineering contracts

### Implemented script resolution

VPX MCP adapts VPXCompat's exact embedded and sidecar identity, bounded reads and distinction between observed overrides and compatibility findings. The reviewed upstream and fetched upstream tip were both `ebb5bde5a8a026a43ce97461bb618e6190c59c45`. This increment uses the concepts from `main.go`, `table.go`, `script.go` and the catalog design. The Rust implementation reuses the existing BIFF parser and follows the pinned players for search order. Converted tables remain eligible for inspection. Unsupported CODE framing and unsupported players have explicit coverage outcomes. Native version-delta checks now feed CI-14. Issue references outside reviewed build evidence remain advisory. [VPXCompat baseline](https://github.com/rrzz/vpxcompat/tree/ebb5bde5a8a026a43ce97461bb618e6190c59c45)

| Player profile | Top-level script lookup |
| --- | --- |
| **10.8.0 build 2051, Windows** | Table basename in the table directory, then the application's `scripts` directory, then embedded CODE. A folder-named sidecar is inventoried as an ineligible observation. |
| **10.9 Beta 2 build 7328, desktop** | Table basename in the table directory, its `user` and `scripts` subdirectories, the application root and its `user`, `scripts`, `tables` subdirectories, then the preference root and its `user` and `scripts` subdirectories. The folder basename in the table's directory is the final external fallback. |

The 7328 locator tests the exact path, then searches components using ASCII case folding when exact lookup misses. The resolver reports collisions and preserves an exact match for a case-sensitive target when it can identify one. Windows modeling uses case-insensitive matching with conservative collision refusal. Host filesystem aliases, Windows Unicode case behavior, mobile targets, unusual case-sensitive mounts and inaccessible candidates can require manual verification. [2051 loader](https://github.com/vpinball/vpinball/blob/v10.8.0-2051-28dd6c3/vpinball.cpp#L1061) · [7328 loader](https://github.com/vpinball/vpinball/blob/v10.9.0-7328-01908a0fb/src/parts/pintable.cpp#L1563) · [7328 file locator](https://github.com/vpinball/vpinball/blob/v10.9.0-7328-01908a0fb/src/core/FileLocator.cpp#L414) · [7328 case matching](https://github.com/vpinball/vpinball/blob/v10.9.0-7328-01908a0fb/src/core/def.cpp#L655)

The report separates exact byte identity, eligible precedence, selected origin, conflicting contents and coverage. Unknown or higher-priority unreadable inputs leave selection unresolved. Lower-priority gaps can coexist with a known choice and still block deployment verification. The shared-folder indicator counts sibling VPX files as potential recipients. When an eligible folder override exists, the inventory digest also covers sorted sibling filenames. Re-record prior folder-override evidence after upgrading. Incomplete sibling enumeration blocks deployment verification. Deployment rechecks the search after validating build inputs. A previous report can identify an embedded edit hidden by the same effective bytes. The source selection models the top-level script only. Included or dynamic code, runtime engine behavior, editor-specific modes and real cabinet configuration remain outside that evidence.

CI-01–04 have generated-fixture coverage in the Rust suite and VPXTool-backed protocol smoke. Static source review establishes the rules above. Actual launches of the pinned players and representative cabinet evidence remain separate acceptance work.

### Resolve before analyzing

Use [the pinned player source](https://github.com/vpinball/vpinball/blob/v10.9.0-7328-01908a0fb/src/parts/pintable.cpp) to model the table-name search, folder-name fallback and embedded default. Check the build's actual locator rules and case behavior. Only inspect configured roots. Missing host search paths, unreadable candidates or unresolved collisions must be visible. Never claim a private cabinet selection from an isolated CI checkout.

Preserve embedded defaults for existing callers. Introduce explicit inventory and resolution requests, then an optional effective selector for read-only analysis. Reuse the same resolution result for ROM, dependency, cabinet, diagnostics and comparison reports. Never redirect existing writes to external files. A shadowed embedded edit requires a warning and separate review.

Keep the build receipt immutable. Link a separate deployment record to its digest and candidate SHA-256. Record schema, profile ID, player build, platform, search policy digest, ordered root aliases, selected origin, exact embedded and effective hashes, candidate inventory digest, coverage and reasons. Record missing inputs distinctly from empty files. Recompute before approval. A changed external script can stale deployment evidence while the source build remains valid. Never include absolute paths in public reports.

### Rule evaluation and PR policy

#### CI-05–08 data and profile-evidence boundary

The versioned [rule catalog](../data/compatibility-rules-v2.json) follows
[compatibility-rules-v2.schema.json](../schemas/compatibility-rules-v2.schema.json)
and is validated by the Rust startup path and unit tests. Rule IDs are
lowercase stable identifiers. Each rule has explicit inclusive player-build
boundaries and platform, confidence, immutable reviewed sources,
prerequisites that name existing MCP read services, and manual playtest
guidance. The compatibility target uses the existing `script_sources::Profile`
fields (`player_build`, `platform`, `id`); saved file format is not an input to
rule applicability. V2 additionally records per-build evidence outcomes and
the exact reviewed source revisions supporting them. The comparison tool
reports `reported_affected`, `reported_unaffected`,
`source_reviewed_fix_present`, `issue_open_change_present`, `unknown` or
`disabled`. Reports include the SHA-256 of the exact bundled catalog. These
labels describe issue reports or source review, never a player run. Builds
absent from a rule's explicit evidence remain unknown.

The v2 build catalog links the wall and WAV checks. The separate [detector metadata](../data/compatibility-detectors-v1.json) and [schema](../schemas/compatibility-detectors-v1.schema.json) cover all 41 observations. The scanner hashes both catalogs in that order. The profile-only service retains its v2 digest. Detector descriptions adapt rrzz/vpxcompat at ebb5bde. They describe reference behavior, not authenticated build outcomes. Only explicit v2 records can change a scan's build status from unknown. The 10.9 WAV rule
records the reported 10.8.1-5436 and 10.9-7267 build points and the fix commit
included in 10.9 Beta 2-7328. The wall rule is limited to the exact 7328
profile whose source contains the reported triangulation change. Neither
source ancestry nor an issue report is player execution. DIP issue #4586
remains outside the catalog because its report does not identify a reproducible
player build and its closure event does not identify a fixing revision.

The coverage matrix distinguishes executed generated structural checks,
source-reviewed behavior, incomplete inputs, unsupported evidence, and
unperformed player/gameplay tests. See [COMPATIBILITY_MATRIX.md](COMPATIBILITY_MATRIX.md)
before making claims about another layout, platform or player.

Start with [DIP state](https://github.com/vpinball/vpinball/issues/4586), [wall geometry](https://github.com/vpinball/vpinball/issues/4634) and [audio overlap](https://github.com/vpinball/vpinball/issues/4687). Check original reports, fixes and actual inclusion in target builds before enabling rules. A closed issue alone cannot establish a fixed build. Manual tests use disposable settings and NVRAM.

1. Pin the same trusted rules, target, scan mode and dependency snapshots for both revisions. Record all digests and schema versions. Run proposed rule changes separately against fixtures.
2. Use stable rule ID, target, domain and unique subject identity for matching. Keep changing line numbers and values in evidence. Treat renames and ambiguous identities as unassessed until reconciled.
3. Distinguish evaluated, unsupported, skipped, incomplete and error per check. A missing pass or a truncated page cannot clear a finding. On partial failure retain usable evidence and signal incomplete coverage.
4. Start advisory. After fixture review block new confirmed policy violations and missing mandatory coverage. Keep historical findings visible. Warnings, optional tuning and manual tests remain separate from hard failures. Any exception needs owner, reason, scope and expiry.
5. Render a concise Markdown summary and versioned JSON with counts, examples, references, coverage, recommended tests and artifact hashes. Optional HTML can render the same sanitized report. Static results never certify gameplay.

### Implementation boundaries

Use typed Rust services behind MCP and the GT-15 headless entry point. Candidate names include vpx_list_script_sources, vpx_resolve_active_script, vpx_analyze_compatibility, vpx_compare_player_versions and vpx_generate_playtest_plan. Extend existing audit and comparison views when practical. Keep tool visibility distinct from write permissions. Do not ship arbitrary rule code.

Use inventory, compatibility, deep, integrity and release modes with bounded concurrency and explicit coverage. Cache is a local convenience. Re-read exact inputs for verification and writes. Prefer copy-only previews for line endings, approved script replacements, lighting and geometry corrections. Never silently tune VPW settings, change player format, rewrite cabinet settings or package restricted material.

## First implementation sequence

1. GT-01–03 and CI-01–04. Initialization, build receipt checks and separate deployment evidence are implemented in MCP. Generated regressions cover sidecar drift.
2. GT-04–07 and CI-05–08. GT-07 and CI-05–06 publish the generated evidence report, strict rule catalog and separated coverage matrix. CI-07 profile evaluation and CI-08 build evidence are partially implemented; static scans now cover all 19 upstream version deltas.
3. GT-15–19 and CI-14. The caller-supplied snapshot diff and initial stdin/stdout command are implemented. Headless rehearsals use independent example builds and a generated 1080 fixture. Require independently trusted engine provenance before enforcing policy.
4. Expand CI-09–13 and CI-22–24 alongside editor import and collaboration. Schedule CI-15–21 independently of required builds. Keep runtime control deferred under R26.
