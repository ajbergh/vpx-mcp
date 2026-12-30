# VPXCompat refactor tracker

**Current milestone.** The [native scanner](../src/compatibility/mod.rs) now connects steps 1–8. Start with [scan evidence](#native-scan-evidence) and the [offline example](../docs/HOW_TO.md#scan-compatibility-offline). Next, strengthen trusted comparison and build evidence before introducing remediation.

[Requirements](../docs/COMPATIBILITY.md) · [Roadmap](ROADMAP.md#compatibility-delivery-track) · [Delivery pipeline](GITHUB_PIPELINE.md#compatibility-integration) · [Architecture](TABLE_ENGINEERING.md#compatibility-architecture) · [Tested coverage](../docs/COMPATIBILITY_MATRIX.md)

[Ledger](#requirement-ledger) · [Source map](#go-to-rust-map) · [Version changes](#version-delta-checklist) · [Other findings](#other-finding-checklist) · [Interfaces](#proposed-rust-interfaces) · [PR sequence](#pull-request-sequence) · [Validation](#validation-and-completion)

## Dashboard

This file tracks implementation status, dependencies, fixtures and remaining work. CI numbers refer to the acceptance requirements in [COMPATIBILITY.md](../docs/COMPATIBILITY.md#delivery-and-acceptance). GT numbers refer to [GITHUB_PIPELINE.md](GITHUB_PIPELINE.md). Those plans define acceptance and release policy.

| Measure | Reviewed state | Evidence |
| --- | --- | --- |
| Requirements | 9 implemented, 8 partial, 7 open out of 24 | [Requirement ledger](#requirement-ledger). Counts describe scope, not effort. |
| Automated version-delta detectors | 19 of 19 wired to the Rust compatibility scanner | [Go registry](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L52-L72) and [Rust registry](../src/compatibility_rules.rs) |
| Build evidence | 2 explicit build rules, 41 registered checks (19 + 22) | [Catalog v2](../data/compatibility-rules-v2.json) and [schema](../schemas/compatibility-rules-v2.schema.json) |
| Table comparison | Supplied snapshots and paired native scans | [Comparator and CLI](../src/compatibility_finding_diff.rs) |
| Tested scope | Generated 1072 and 1080 structural and static checks on Windows | [Evidence](../docs/COMPATIBILITY_EVIDENCE.json). 1081–1089 lack fixtures, 1090+ is outside this evidence. No player execution. |

**Baseline.** Adapt selected capabilities from [rrzz/vpxcompat at ebb5bde](https://github.com/rrzz/vpxcompat/tree/ebb5bde5a8a026a43ce97461bb618e6190c59c45). Follow the [permission, attribution and data limits](../docs/COMPATIBILITY.md#origin-and-scope). The upstream checkout is an optional development reference. Production must work offline without Go or a private library.

**Rust checkpoints.** [#12](https://github.com/ajbergh/vpx-mcp/pull/12) added project and deployment identity, [#13](https://github.com/ajbergh/vpx-mcp/pull/13) preservation checks, [#14](https://github.com/ajbergh/vpx-mcp/pull/14) the catalog and matrix, [#15](https://github.com/ajbergh/vpx-mcp/pull/15) profile evidence and [#16](https://github.com/ajbergh/vpx-mcp/pull/16) the snapshot diff. The earlier dashboard covered main through [a6a291f](https://github.com/ajbergh/vpx-mcp/commit/a6a291f368255eccdc732f73c933654759b1668d). [#17](https://github.com/ajbergh/vpx-mcp/pull/17) adds scope, publication and byte checks at [d949904](https://github.com/ajbergh/vpx-mcp/commit/d9499045cb80e82feaf7dad2ac5c221b20ce400f) with a [Windows run](https://github.com/ajbergh/vpx-mcp/actions/runs/50577502896). These are separate checkpoints. Check the target branch before relying on the follow-up.

## Requirement ledger

**Implemented** covers the documented static or generated scope. **Partial** identifies usable functionality with unmet acceptance criteria. **Open** includes work that can reuse existing analyzers. Step numbers refer to the [PR sequence](#pull-request-sequence).

| ID | Priority | Status | Working behavior or remaining acceptance test | Step |
| --- | --- | --- | --- | --- |
| CI-01 | P0 | Implemented | [Script inventory](../src/script_sources.rs) hashes embedded CODE and sidecars. Preserve empty, mixed-ending and non-UTF-8 bytes. Report inaccessible inputs. | #12 |
| CI-02 | P0 | Implemented | Resolve 2051 Windows and 7328 desktop in search order. Test adjacent, application, preference and folder fallbacks, missing roots and unsupported profiles. | #12 |
| CI-03 | P0 | Implemented | Detect shadowed edits, conflicts, case collisions and shared scope. Test identical bytes at different origins and changed sibling names. | #12, #17 |
| CI-04 | P0 | Implemented | [Deployment](../src/project_deployment.rs) binds the receipt and selected bytes. Editing or removing a sidecar stales deployment independently of the build. | #12, #17 |
| CI-05 | P0 | Implemented | [Catalog validation](../src/compatibility_rules.rs) rejects duplicate IDs, unknown prerequisites, unknown detectors and invalid ranges. Keep executable logic in Rust. | #14 |
| CI-06 | P0 | Implemented | Publish player and layout axes separately. Preserve explicit unsupported and untested cells when refreshing the matrix. | #14 |
| CI-07 | P0 | Partial | Scans 1–8 explicit profiles. Unknown script policies block script-dependent checks. Broader player matrices and disabled-profile rehearsal remain. | 1–5 |
| CI-08 | P0 | Partial | Wall and WAV hits link to exact build evidence. Other checks retain advisory source context and unknown build status. | 1–4 |
| CI-09 | P1 | Implemented | Literal rapid and repeated calls join unique audio metadata. Dynamic, external, malformed and ambiguous sound inputs retain gaps. No playback. | 3, 6 |
| CI-10 | P1 | Partial | Selected-source API, DIP, plugin, storage, input and include checks. Dynamic execution is incomplete. No host plugin verification. | 6 |
| CI-11 | P1 | Implemented | Straight visible wall edges, camera and capture candidates. Smooth segments and ambiguous names retain gaps. No rendering claims. | 2, 6 |
| CI-12 | P1 | Implemented | Timer, gate, kicker, tuning and VPW observations, modern suppression and optional numeric ranges. No simulation or writes. | 7 |
| CI-13 | P1 | Partial | Each evidence row carries a deployment-bound manual plan. Operators must recheck the digest. No automatic invalidation of exported plans. | 8 |
| CI-14 | P0 | Partial | Generate and compare v1 snapshots from both scans. Receipts are verified by the CI harness. Standalone scans do not attest project receipts. | 4–5 |
| CI-15 | P1 | Open | Opt-in SQLite outside projects. Exercise migrations, bounded queries, interrupted rebuilds, deletion and concurrent writers. | 10 |
| CI-16 | P1 | Open | Keep binary, semantic coverage, embedded, selected and project histories distinct. Two tables sharing a script must retain separate revisions. | 10 |
| CI-17 | P1 | Open | Invalidate on mode, profile, selection, rules or snapshot changes. Test preserved timestamps, partial rescans, removed files and uncached verification. | 10 |
| CI-18 | P1 | Open | Match pinned local VPS data. Test unique title/maker/year, ambiguous editions and conflicting years. Require confirmation before assigning release identity. | 11 |
| CI-19 | P1 | Partial | Pinned local index and verified digest-named replacement matching. Broader library identity and community review remain. | 11 |
| CI-20 | P2 | Open | Inspect ZIPs read-only with bounded members, bytes, ratios, nesting and time. Reject traversal, duplicate names, encryption and unsupported methods. | 12 |
| CI-21 | P2 | Open | Export approved allowlisted JSONL. Reject private paths, raw source, unexpected fields and dangling links on import. | 13 |
| CI-22 | P1 | Partial | Strict data, registered prerequisites and fixture coverage. Independent baseline enforcement and exception expiry remain. | 1, 8 |
| CI-23 | P1 | Partial | Pinned template and two clean example builds plus synthetic sidecar drift exercise all four outcomes. Real table PR routing and independent trust remain. | 5 |
| CI-24 | P1 | Open | Bind typed copy proposals to evidence. Refuse stale inputs, verify resulting selection and unrelated bytes, then demonstrate recovery. | 9, 11 |

## Native scan evidence

Source checkpoint [01d7f79](https://github.com/ajbergh/vpx-mcp/commit/01d7f79c2ed1f45ba49a1f0928c2161105d41d6a) follows the squash of #17 at 4344737. Upstream HEAD still matched ebb5bde. The scanner adapts rrzz/vpxcompat under the permission described above. No upstream data or executable ships with the implementation.

| Implementation | Coverage and evidence |
| --- | --- |
| [Script](../src/compatibility/script.rs) | 21 checks, 12 VPW features, conversion signatures and shared call facts. See literal_and_member_cases, dip_masks, collision_guard, features, malformed_and_converted, sound_scope and selected_script_coverage. |
| [Binary](../src/compatibility/binary.rs) | 18 checks plus PHPR suppression. Generated walls, audio headers, timer and physics limits, malformed fields and generated_1080_detector_inventory. BIFF suffixes use lowercase in check IDs. |
| [Producer](../src/compatibility/mod.rs) and [catalog](../src/compatibility/catalog.rs) | Folder selection and pinned community matching bring the total to 41. [CLI tests](../tests/compatibility_scan.rs) cover profiles, paging, identity, dynamic coverage and community replacement checks. [Protocol smoke](../tests/smoke.py) compares CLI and MCP and checks all 137 tools. |
| [Pinned builds](../tests/compatibility_pipeline.py) and [binary differential](../tests/differential.rs) | The generated 1080 folder and override cases matched 13 Go version-delta IDs. A separate embedded 1080 fixture matched the remaining six. This compares sets of triggered IDs. Counts, wording, negative cases and the full 22 additional checks have no blanket differential parity claim. |

**Rehearsal.** Two example revisions differ only in documentation. Their independent 1072 builds yielded four existing findings. Controlled overrides yielded one new, five existing and one resolved. Dynamic COM yielded four existing, one resolved and one unassessed. Clean builds lacked a trusted community snapshot and a usable legacy-ball field. Checks for camera, saved values and COM were mandatory on the generated clean cases. CI verifies the job's binary digest against its own receipts. Independent release trust remains open.

**Player review.** At [01908a0](https://github.com/vpinball/vpinball/tree/01908a0fbcfed59c40bb37f69bade2c36c857fe0), core.vbs ComposeWord starts from zero. [887e7bb](https://github.com/vpinball/vpinball/commit/887e7bb9238836ceaee47330d57519ba2bc32a3e) follows the pin. The pin descends from TypeName [1702aa5](https://github.com/vpinball/vpinball/commit/1702aa503cf67d0e71e3a321bcd8ef2f7e44b04d), ROM [f307ba2](https://github.com/vpinball/vpinball/commit/f307ba2530750dde1877c7902e0b05743bd15ffc) and audio [d87989c](https://github.com/vpinball/vpinball/commit/d87989c88cbd481d83450bf5912237a5a3ea85db) changes. Source ancestry alone cannot identify the installed controller, plugin or script pack. See [per-check sources](../data/compatibility-detectors-v1.json) for TableAudit, migration, command and changelog references. Only the wall and WAV rules have explicit build assessments.

**Differences and debt.** Selection follows the profile resolver, including missing roots and folder precedence. Conversion signatures are context. Dynamic execution retains positive observations and prevents absence claims. The scanner groups repeated sites by normalized subject, limits evidence and skips unsupported binary layouts. Duplicate names and curved edges can leave gaps. A possible simultaneous rename makes the direct pair check incomplete. Supplied snapshots alone cannot recover rename history. The worker deadline cancels a whole scan. Scoped failures preserve independent observations. No cooperative resume, persistent history, live host probes or automatic fixes. Complete independent provenance review, add 108x boundary fixtures and extend source-linked build rules next.

**Generated performance.** Windows x64, Ryzen 5 3600, Rust 1.100.1 debug tests under concurrent build load. Three scans of 6,488,922 script bytes took 8.05 s total. Three 5,000-timer trials took 202–248 ms each and 2,000 WAV headers took 70–88 ms. Two isolated 41-check CLI runs with 50,000 statements took 4.50 s for one profile and 10.04 s for eight profiles. A 1,024-check diff with 10,000 findings on each side took 448 ms. These timings include debug costs and do not predict player performance. Reproduce with `cargo test --locked benchmark_ -- --ignored --nocapture`.

## Go to Rust map

All upstream links use the same immutable commit. The Rust column names existing entry points to inspect or reuse. The final column describes work and deliberate differences. No command-line or output-format compatibility is implied.

| Upstream source | Rust starting point | Port decision and remaining work |
| --- | --- | --- |
| [main.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/main.go) `run`, `scan`, `inspectMember` | [Workspace](../src/workspace.rs), [worker](../src/worker.rs), [CLI](../src/main.rs) | Bound discovery, worker count, exclusions, path lists, costs and per-table failures. Add mode-aware scans, optional cache and deterministic totals. Only inspect authorized roots. |
| [cfb.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/cfb.go), [table.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/table.go) | [BIFF](../src/gamedata_records.rs), [native](../src/native.rs), [integrity](../src/apply_plan.rs), [preservation](../src/project_preservation.rs) | Reuse CFB and VPin readers. Test malformed lengths, truncated streams, counts, unknown tags and MAC failure. Keep whole-file identity separate from structural verification. |
| [script.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go), [main.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/main.go#L92-L180) | [Resolver](../src/script_sources.rs), [lexical analysis](../src/script_analysis.rs), [cabinet](../src/cabinet.rs) | Preserve byte identity before decoding. Use the selected top-level script and explicit player search policy. Keep embedded defaults for existing callers. Surface unsupported includes and conversions. |
| [delta.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go), [issues.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/issues.go) | [Rules](../src/compatibility_rules.rs), [geometry](../src/geometry.rs), [timer audit](../src/timer_audit.rs) | Implement the [19 checks](#version-delta-checklist) under explicit targets. Keep historical build evidence independent of a table match. |
| [audio.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/audio.go), [delta.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L74-L169) | [Assets](../src/assets.rs), [asset audit](../src/asset_audit.rs), [references](../src/references.rs) | Read bounded format and routing fields, join calls to unique names, preserve skipped and unclassified counts. No playback or sample conversion. |
| [vpw.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/vpw.go), [table.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/table.go#L268-L384) | [Physics](../src/physics_analysis.rs), [lighting](../src/lighting_analysis.rs), [structured audit](../src/structured_audit.rs) | Implement the [other findings](#other-finding-checklist). Report heuristics and optional tuning separately from required fixes. |
| [patch.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/patch.go), [script.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go) | [Change sets](../src/changeset.rs), [transactions](../src/transaction.rs), [copy validation](../src/apply_plan.rs) | Review all eight fix groups individually. Use typed previews and verified new copies. Never redirect writes to an effective external script. |
| [report.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/report.go), [report.html](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/report.html) | [Finding comparison](../src/compatibility_finding_diff.rs), [project reports](../src/project.rs) | Prioritize versioned JSON and Markdown. Preserve counts, examples, coverage and partial failures. Streaming JSONL is separate from approved sharing. Offline HTML is optional. |
| [metadata.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/metadata.go) | [Fingerprints](../src/change_plan.rs), [provenance](../src/project_provenance.rs), [deployment](../src/project_deployment.rs) | Adapt local index and revision semantics to opt-in SQLite. Track path history, missing/error states, script descriptors and snapshot hashes. Never use metadata equality as binary equality. |
| [vps.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/vps.go), [script.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go#L22-L66) | [Script identities](../src/script_sources.rs) | Implement separate local VPS lookup and trusted community script matching. Record snapshot provenance, ambiguity and review. No live fetch or automatic installation. |
| [zip.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/zip.go) | [Workspace](../src/workspace.rs), [resolver](../src/script_sources.rs) | Add bounded virtual members and member-relative sidecars. Keep archive discovery opt-in. Never write through an archive path. |
| [repository.go](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/repository.go), [catalog design](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/catalog/README.md) | [Rules](../src/compatibility_rules.rs), [evidence format](../docs/COMPATIBILITY_EVIDENCE.json) | Design a separate export schema for reviewed records, stable sorting, merge deduplication and link validation. Keep the personal index private. |

**Command coverage.** `scan` needs a new producer. `verify` overlaps `vpx_verify_table` and native checks. Upstream `extract` exports the active VBS, whereas `vpx_project_extract` expands the table. Test any future VBS export against the selected hash and refuse an existing destination. `patch` maps to reviewed copies. `index`, `lookup` and `catalog` are optional library work. Track `-deep`, `-audio` and `-verify` as independent coverage choices. A disabled pass cannot contribute a clean result.

### Additional workflow fixtures

| Step | Inputs and expected observations |
| --- | --- |
| 4–5 | Run one valid and one damaged input with different worker counts. Retain the successful row, explicit error, non-success status and stable sorted counts. Exercise input lists, exclusions, read budgets and partial JSONL. Compare total hits separately from the Go limit of four examples per rule. Verify the number of distinct tables per rule. |
| 10 | Compare [index fixtures](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/metadata_test.go). Vary only an asset, only a sidecar and only the profile. Retain visited, missing and unvisited paths separately. Check stored table counts and script bytes, lines, procedures, classes, Option Explicit, includes, COM, ROM, markers and unparsed flags. |
| 11 | Exercise [VPS matching](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/vps_test.go) with synthetic names. Cover unmatched, candidate, ambiguous, edition candidate, year conflict, title/maker/year, title/year, title only and conflicting embedded title. Test longest filename boundary and numeric prefixes. |
| 12 | Scan a ZIP with two stored tables. Require explicit member selection for single-table operations. Test same-stem versus folder precedence inside the member directory. Never fall back to a host file when member coverage is incomplete. |
| 13 | Check [issue references](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/catalog/issues.jsonl) and [link tests](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/issues_test.go#L67-L99). At the pin, 6 of 25 issue records link to rules. Review the other 19 as context. An issue without a rule is not an automated check. Use synthetic links for tests and reject missing subjects, unrecognized rules and duplicate records. |

**Scope differences.** Go focuses on 1080–1089 and skips known conversion markers. Keep authorized Rust inspection available for other layouts and converted inputs. Test the markers in both CODE and sidecars, including PAD, UnSpike, SPIKE and VPMU. An unrecognized layout, NUL-containing script or failed parse needs a scoped coverage reason. Never infer a player build from saved format.

## Version delta checklist

Checks mark wired detectors with generated tests. The cases below remain the regression specification, including boundaries yet to be exercised on every platform. **Hit** identifies a static candidate, **clear** exercises a legitimate negative and **edge** specifies the boundary or uncertainty. Compare with [delta tests](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta_test.go) and [issue tests](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/issues_test.go). Use upstream IDs for traceability. Keep reviewed catalog IDs stable. Record an explicit mapping when they differ.

### First two detectors

- [x] `wall-crossing` · CI-11 · [wallDelta](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/issues.go#L118-L205) → `vpx-4634-wall-self-intersection`. **Hit** visible bow-tie with crossing straight edges, return wall and one-based edge endpoints. **Clear** rectangle, adjacent edges including closure, shared vertex or hidden top. **Edge** missing coordinates, smooth segments or over 1,024 points leave affected geometry unassessed. Bound pair comparisons.
- [x] `wav-retrigger` · CI-09 · [soundCall](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L103-L169) → `vpx-4687-wav-retrigger`. **Hit** literal finite WAV call in a hit, spin, collide, slingshot or timer callback with default or false `useExisting`. **Clear** true voice reuse or infinite loop. **Edge** nested commas must preserve argument positions. Dynamic names, unknown loops and bad headers leave coverage incomplete. For 7328 report a regression test against the reviewed fix, never observed truncation.

### Audio, script and host checks

- [x] `compressed-overlap` · CI-09. **Hit** one rapid callback or two eligible sites for the same MP3, OGG or FLAC. Retain trigger kind and both lines for multiple calls. **Clear** one ordinary call. **Edge** external audio or ambiguous name remains unassessed. A guard or `StopSound` merits review.
- [x] `folder-script` · CI-03/10. **Hit** folder fallback actually selected for 7328. **Clear** same-stem winner or ineligible 2051 fallback. **Edge** unreadable higher-priority file blocks inference. Reuse the existing resolver, including shared sibling scope.
- [x] `saved-values` · CI-10. **Hit** `LoadValue` or `SaveValue`. **Clear** quoted text or comment. **Edge** unknown user directory leaves migration location unknown. Test persistence manually across two isolated launches.
- [x] `nudge-include` · CI-10. **Hit** each of the five literal `GetTextFile` helpers in [deltaToken](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L210-L215). **Clear** unrelated helper. **Edge** computed filename or incomplete roots prevent a missing-file verdict. Distinguish a bundled omission from a local copy.
- [x] `pinup` · CI-10. **Hit** literal `PinUpPlayer.PinDisplay` or `PinUpPlayer.PUPlayer` creation. **Clear** unrelated class. **Edge** unavailable backend evidence permits a setup prompt only.
- [x] `windows-com` · CI-10. **Hit** literal shell, ADODB stream, MSXML HTTP or WinHTTP class from [the allowlist](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L203-L209). **Clear** another class. **Edge** concatenation and fallback branches require review. Never instantiate COM.
- [x] `key-conflict` · CI-10. **Hit** each of `KeyVPMVolume`, `KeyShowDips`, `KeyFrame` and `KeyDoubleSize`. **Clear** longer identifiers and comments. **Edge** missing key configuration leaves actual double actions unknown.
- [x] `element-typename` · CI-10. **Hit** `TypeName(x)` compared with a recognized element class. **Clear** comparison with a scalar type. **Edge** dynamic class or ambiguous receiver remains unassessed. Retain historical fix context.
- [x] `pinmame-roms` · CI-10. **Hit** `Games(...).Roms` access. **Clear** unrelated `.Roms`. **Edge** indirect access or unknown plugin build cannot establish support.
- [x] `dip-overwrite` · CI-10. **Hit** `New cvpmDips` with literal frame/check masks leaving bits uncovered. Report the uncovered 32-bit mask. **Clear** full mask union. **Edge** uncertain expressions route to `dip-review`. Keep issue 4586 advisory until reproducible build evidence exists.
- [x] `dip-review` · CI-10. **Hit** dynamic or malformed controls with unresolved mask coverage. **Clear** fully known controls. **Edge** test hex literals, trailing ampersands, arrays, quoted commas and missing includes. Require disposable NVRAM for manual checks.
- [x] `camera` · CI-11. **Hit** legacy view property on `Table1` or `ActiveTable`. **Clear** identically named member on a different receiver. **Edge** aliases or indirect access remain uncertain. Exercise all [listed properties](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/delta.go#L218-L222).
- [x] `videocap` · CI-11. **Hit** member access to `VideoCapUpdate`, `VideoCapHeight` or `VideoCapWidth`. **Clear** bare local variable. **Edge** dynamic receiver cannot confirm actual display routing.

### Timing and opt-in physics

For the last three checks, the Go reference treats `PHPR == 1` as modern. Test both profile states and preserve uncertainty for malformed fields. Never infer a required migration from an optional tuning suggestion.

- [x] `short-timer` · CI-12. **Hit** enabled 1 or 16 ms timer, gate or kicker timer. **Clear** disabled, 0 or 17 ms. **Edge** special negative intervals and unreadable records need separate handling. Measure cadence manually.
- [x] `gate-clearance` · CI-12. **Hit** visible legacy gate with supports, positive length L and height H where `H - 0.05L < 50` and `H + 0.088L > 0`. **Clear** hidden support or equality at either boundary. **Edge** non-finite input or unknown ball diameter prevents a clearance verdict.
- [x] `kicker-surface` · CI-12. **Hit** named surface on a non-legacy, non-fall-through kicker under the older physics profile. **Clear** fall-through, legacy mode or no surface. **Edge** unresolved surface or unknown elevation cannot prove capture height changed.
- [x] `script-tuning` · CI-12. **Hit** polarity, tricks, COR tracker, dampener or either EOS torque token on the older profile. **Clear** modern profile or comment. **Edge** dynamically loaded helpers require manual review.

## Other finding checklist

The Go `findings` array and `version_delta` overlap on `key-conflict` and `videocap`. Test both representations without counting a single subject twice. The remaining 22 findings follow. Uppercase BIFF suffixes below preserve upstream spelling. Map them explicitly to valid lowercase Rust IDs. Each row lists a positive, a negative and an edge case in that order.

### Script and framework evidence

- [x] `encoding` · CI-10. NUL-containing bytes → unsupported text. Plain UTF-8 → clear. Legacy single-byte text → preserve byte hash and report the decoding policy.
- [x] `line-endings` · CI-10. Bare CR or LF → review. CRLF only → clear. Mixed endings or empty script → retain exact bytes and distinguish empty from absent.
- [x] `community` · CI-19. Unique active hash and verified replacement → candidate. Unknown hash → no match. Conflicting rows, bad digest or path escape → refuse. Go lookup and replacement validation are separate operations.
- [x] `no-op` · CI-10. Exercise each [legacy property](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go#L111-L119) after a dot. Bare identifier → clear. Unknown receiver → report uncertainty.
- [x] `vpm-init` · CI-10. `LoadVPM` or `LoadVPMAlt` without visible `vpmInit` → review. Explicit initialization → clear. Helper supplied by an include → unknown until resolved.
- [x] `vpw-flippers` · CI-12. Neither polarity nor tricks marker → optional prompt. Either marker → clear. Hidden helpers → no claim that functionality is missing.
- [x] `vpw-audio` · CI-09. Missing pan or fade marker → review. Both present → clear. External helper → incomplete static evidence.
- [x] `vpw-ballmass` · CI-12. Literal mass 2 → tuning candidate. 1.0 → clear. Computed or duplicate constant → no automated change.
- [x] `vpw-ballsize` · CI-12. Literal size 45 → tuning candidate. 50.0 → clear. Intentional scale or expression → manual review.
- [x] `vpw-collision` · CI-12. [Recognized LF/RF wiring](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/vpw.go#L15-L109) with a missing call after `CheckLiveCatch` → candidate per side. Existing `ReProcessBalls` → clear. Duplicate bindings, conditionals or custom handlers → no insertion.

Track [all 12 feature markers](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/script.go#L111-L119) as observations. Test flipper polarity, flipper tricks, COR tracker, dampeners, slingshot correction, ball shadow, rolling, pan, fade, Fleep, drop targets and standups in code, comments and strings. Count multiple aliases once per feature.

### Stored fields and cross-checks

The six VPW numeric comparisons use the [Go reference ranges](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/table.go#L268-L315) with a 0.0001 tolerance. Test just inside and outside the tolerance. Missing, malformed or non-finite values cannot establish a pass. These are preferences, never universal physics requirements.

- [x] `legacy-ball` · CI-11. Nonzero `BLSM` → stereo/VR prompt. Zero → clear. Missing field → unknown.
- [x] `glass-height` · CI-12. Top or bottom below `100/1.0625` or bottom above top → review. Equal valid heights → clear. Missing bottom → test top fallback.
- [x] `vpw-GAVT` · CI-12. Editor gravity 0.8 → review. 0.97 → clear. Divide stored value by 1.81751 exactly once before comparing.
- [x] `vpw-FRCT` · CI-12. Friction 0.3 → review. 0.15–0.25 inclusive → clear. Test both tolerance margins.
- [x] `vpw-ELAS` · CI-12. Elasticity 0.4 → review. 0.25 → clear. Test non-finite values.
- [x] `vpw-ELFA` · CI-12. Falloff 0.1 → review. Zero → clear. Test an absent optional tag.
- [x] `vpw-PFSC` · CI-12. Playfield scatter 1 → review. Zero → clear. Test signed near-zero values.
- [x] `vpw-SCAT` · CI-12. Element scatter 0 → review. 2 → clear. Change only `PFSC` and assert this finding stays unchanged.
- [x] `negative-light` · CI-11. Negative light intensity `BWTH` → review. Zero → clear. Truncated item or skipped deep pass → incomplete or skipped.
- [x] `missing-pulse-timer` · CI-12. `vpmTimer` use with no `PulseTimer` item → review. Case-insensitive matching item → clear. Runtime-created timer → uncertain.
- [x] `missing-vpm-timer` · CI-12. VPM load without `PinMAMETimer` → review. Matching item → clear. Partial item inventory cannot prove absence.
- [x] `playfield-audio` · CI-09. Multichannel WAV with route byte zero → review. Mono or backglass route → clear. Long, truncated or oversized header/sample → unclassified count.

### Reviewed fixes

CI-24 tracks the eight [upstream fix names](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/patch.go#L66-L152). For each group below, demonstrate an eligible change, a no-op refusal and a stale-input refusal. Record unsupported operations explicitly. A match alone never authorizes a write.

| Group | Candidate and boundary |
| --- | --- |
| `ball`, `glass`, `lights` | Preview only the selected stored fields. Test optional bottom height, duplicate light names and unchanged unrelated streams. |
| `vpw-playfield`, `vpw-ball`, `vpw-collide` | Show editor units or exact script ranges. Preserve intentional tuning. Decline ambiguous wiring, constants or overlapping edits. |
| `community`, `crlf` | Check both script digests and origin, preview replacement or line endings, preserve encoding. Refuse shadowed targets, unsupported encodings, destination collisions and redirects to shared overrides. |

For a supported operation, require a fresh base and deployment check, explicit typed approval, private staging, structural verification, exact readback, comparison of unrelated records, post-copy script resolution and recovery evidence. Test cancellation, interrupted publication and replay rejection. Follow [writes and recovery](../docs/WRITES_AND_RECOVERY.md).

## Proposed Rust interfaces

The following names are design proposals. Check for existing equivalents before adding modules or public tools. Keep MCP and headless execution on the same typed services.

| Proposed location and interface | Dependencies and contract |
| --- | --- |
| `src/compatibility/scan.rs` · `analyze(request) -> ScanReport` | Resolve authorized inputs in the [native worker](../src/worker.rs). Build one immutable scan context per table/profile with fingerprint, selected bytes and origin, policy, coverage, mode and budget. Revalidate before returning. Keep partial results on independent check failures. |
| `src/compatibility/detectors/mod.rs` · `Detector::run(&ScanContext) -> CheckResult` | Register stable ID, version and prerequisites in Rust. Make [catalog validation](../src/compatibility_rules.rs) use the same registry. Validate unknown IDs and duplicates at startup. No executable JSON, arbitrary file lookups or player launch. |
| `detectors/{wall,audio,script,physics}.rs` | Consume shared bounded observations from the [source map](#go-to-rust-map). Preserve raw identity and selected-text line evidence separately. Bound item, record, byte and pair counts. Signal budget exhaustion and truncation. |
| `src/compatibility/snapshot.rs` · `to_snapshot(&ScanReport) -> Snapshot` | Produce the [existing schema](../src/compatibility_finding_diff.rs). Bind engine, catalog, configuration, target and check versions. Link the source hash, exact revision, receipt and deployment identities in companion provenance. Keep changing candidate identities out of the shared comparison context. |
| [Server](../src/server.rs), [tool profiles](../src/tool_profiles.rs), [CLI](../src/main.rs) | Expose the same read-only producer to MCP and automation. Preserve existing comparison-only behavior, bounded stdin, deterministic output and documented exit codes. Version incompatible schema changes. |
| `src/compatibility/library.rs` and `export.rs` | Optional local storage and sanitized export depend on stable identities. Keep library state out of ordinary builds, verification, release and write decisions. |

**Check contract.** Include stable check ID/version, coverage and reason, findings and bounded evidence. Use the existing `complete`, `incomplete`, `unsupported`, `skipped` and `error` values. Report a clean result only when coverage is complete and there are zero findings. Preserve findings already collected on incomplete/error paths. Skipped and unsupported checks emit none. Use stable rule and normalized subject identity for matching. Keep line numbers, severity and changing values out of the finding hash. Test reordered inputs, moved lines, renamed objects and ambiguous identities.

**Evidence contract.** Compare only identical analysis contexts and check sets. A finding on both sides is existing. Candidate-only needs complete base coverage to be new. Base-only needs complete candidate coverage to be resolved. Otherwise return unassessed. Coverage loss with no findings must still appear in the per-check report. Reject a mismatched context rather than silently dropping checks. Keep local details private and restrict public summaries to approved IDs, counts, hashes, coverage and reasons.

## Pull request sequence

Steps are proposed review units, not assigned GitHub PR numbers. Start with the earliest unfinished step whose dependencies are satisfied. Steps 10–13 can proceed independently of required builds once their inputs exist.

| Step | Depends on | Scope and completion evidence |
| --- | --- | --- |
| 1 | CI-01–06 | **Scan contract and registry.** Add the typed context, per-check budgets and test-only detector. Test hit, clear, disabled, unknown profile, missing script, cancellation and exhausted budget. Prove profile-only comparison still reports no detector execution. Keep production registry empty until a real detector lands. |
| 2 | 1 | **Wall detector.** Implement the crossing fixtures, connect the existing 4634 rule and record the exact subject and coverage. Exercise through the worker. Compare with `TestWallDelta`. |
| 3 | 1 | **WAV detector.** Join selected-script calls to stored audio, connect 4687, retain historical affected and fix evidence. Exercise `TestSoundDelta` and `TestCompressedHeader` equivalents. |
| 4 | 2, 3 | **Shared producer.** Add bounded table-to-snapshot analysis for MCP and CLI, then feed CI-14. Prove identical sanitized output under identical inputs, sidecar-only drift and refusal of stale receipts. Keep the supplied-snapshot command available. |
| 5 | 4 | **GT-15–19 and CI-23.** Pin engine, VPXTool, rules, configuration and three repository SHAs. Build base and candidate separately from clean checkouts. Exercise the generated example and a separate authorized 108x fixture. Publish an advisory summary and JSON with all four outcomes, pagination and mandatory coverage failures. |
| 6 | 4 | **Script, audio and display expansion.** Complete the remaining CI-09–11 checklist items. Split by domain as needed. Cover comments, dynamic code, missing host evidence, identical scripts with different origins and unavailable catalogs. |
| 7 | 4 | **Physics and timers.** Finish CI-12, separate modern profile behavior from opt-in tuning and show no mutation on inspection. Test both profile states and intentional exceptions. |
| 8 | 5–7 | **Manual plans and rule review.** Bind plans to candidate and setup. Review source/build evidence, owner, expiry of exceptions and positive/negative fixtures. Keep policy advisory until mandatory coverage and trusted rule review are demonstrated. |
| 9 | 8 | **Reviewed copy remediation.** Implement eligible groups from [reviewed fixes](#reviewed-fixes) using existing transaction gates. Keep community replacement pending step 11. Verify preservation and recovery or document a deliberate exclusion per group. |
| 10 | 4 | **Local index.** Implement CI-15–17. Compare a cold pass, warm pass and forced refresh. Test interrupted transactions, deleted files, restored timestamps, mode/profile switches and identical script hashes on different tables. |
| 11 | 10 | **VPS and community snapshots.** Implement CI-18–19 with separate digests. Test ambiguity, local-only lookup and stale replacements. Finish the community preview with step 9. |
| 12 | 10 | **Archive inspection.** Implement CI-20. Test stored VPX plus member-local VBS, duplicate folded names, encrypted entries, invalid sizes and bounded rejection. Verify the original archive stays unchanged. |
| 13 | 10, 11 | **Reviewed catalog exchange.** Implement CI-21. Test idempotent merge, preservation of earlier associations, private-field rejection and invalid links. Confirm fresh builds work without the index. |

## Validation and completion

**Starting tests.** Run `cargo test --locked compatibility_` for the catalog and diff and `cargo test --locked script_sources` for the resolver. Extend [protocol smoke](../tests/smoke.py) and [companion smoke](../tests/project_pipeline_smoke.py) for public behavior. Compare with [Go scanner tests](https://github.com/rrzz/vpxcompat/blob/ebb5bde5a8a026a43ce97461bb618e6190c59c45/main_test.go) for scope, sidecar, patch refusal and corrupt data cases.

**For each detector PR**

1. Record upstream SHA, file, symbol, IDs, deliberate differences, Rust module, supported profiles/layouts and fixture names. Follow the [rule policy](../docs/COMPATIBILITY.md#rule-evaluation-and-pr-policy). Link the relevant reviewed player source. Treat issue status as evidence with limits.
2. Generate inert fixtures for hit, clear and edge cases. Run both embedded and external variants where script selection matters. Prove exact source hashes before and after inspection. Use independent expected results, including missing roots and malformed records.
3. When comparing with Go, use the pinned checkout on synthetic or authorized data. Compare normalized subjects, counts, examples and scan modes. Remove paths, order and volatile metadata. Record why any output differs, especially conversion handling, player precedence and unsupported coverage. Keep private reports outside Git.
4. Run focused tests plus the repository checks below from the MCP root. Use [development setup](DEVELOPMENT.md) for the pinned Windows VPXTool and companion checkouts. The Go suite is optional reference evidence.

```powershell
cargo fmt --all -- --check
cargo test --locked
python -m unittest discover -s tests -p "test_*.py"
cargo build --release --locked
python tests/smoke.py --server target/release/vpx-mcp.exe
python tests/project_pipeline_smoke.py --server target/release/vpx-mcp.exe --template ../vpx-table-template --example ../vpx-example-table
```

**Completion gates**

- **Detector parity** requires a reviewed disposition for every checklist entry, including both report channels, with traceable positive, negative and edge evidence. Check a box only for a wired and tested detector. For an intentional exclusion, leave it unchecked and link the decision, scope and reason. State exclusions in any parity claim.
- **Workflow parity** requires tested coverage or an explicit disposition for each command, scan mode, output and fix group in the source map. Demonstrate a clean build, known change, unchanged issue, real resolution, coverage regression, partial failure and recovery. Keep approved deviations visible.
- **Release readiness** requires separate [roadmap gates](ROADMAP.md) and the [release checklist](RELEASING.md). Generated static evidence cannot certify gameplay, host configuration or compatibility across untested layouts.

**Update this file in the implementing PR.** Change the ledger row, detector checkbox and dashboard together. Link a commit or PR, fixture/test, sanitized report or workflow run and remaining coverage limits. Reconcile changes with the matrix and plans. On an upstream bump, diff the Go registry, findings, markers, commands and tests against the prior pin before changing the denominator.
