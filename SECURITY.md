# Security policy (pre-release)

Run the server only in a trusted local environment with a restricted account, a dedicated table directory and a trusted VPXTool executable. No remote network transport is implemented. Do not rely on MCP read-only hints for enforcement; the actual allowlist and read-only filesystem permissions are the relevant controls. Do not put secrets in the configured directory.

Report vulnerabilities privately to the repository maintainer through GitHub's private vulnerability reporting if enabled, otherwise arrange a private contact before sharing exploit details.

Known limitations: filesystem check/use races, hard links, no parser sandbox, no protection from a malicious configured executable or compromised dependency, limited Windows path handling, and no process-tree sandbox. Table data may include prompt-injection content; clients must treat it as data. No security audit has been completed; refer to per-revision cross-platform CI for automated runtime results.

Native VPin operations now run in separate one-shot worker processes rather than blocking tasks in the MCP server. Two workers may run concurrently, each with a 120-second deadline, 64 KiB request limit, 4 MiB stdout capture limit and 16 KiB stderr capture limit. Both server and worker validate paths. Parent attempts termination and reaping after a timeout or pipe failure, with kill-on-drop on cancellation. This is crash containment, not a sandbox: there is no OS-enforced memory ceiling, process-tree isolation or privilege reduction. Workers inherit environment and filesystem privileges. Use trusted tables and OS resource limits.

Object and collection catalogs bound returned rows and text, but VPin reads complete relevant streams before paging (including primitive mesh data). Indexes and pages are only valid for an unchanged file; no snapshot is taken. Reference matches are stored-name matches, not verified dependency links.

Image and sound catalogs read entire selected asset streams into memory even when only one metadata row is requested. They never send the embedded media or original import paths, but bounded responses do not bound memory usage. Linked images, declared dimensions, extensions and stored physics values are not validated runtime data.

Static reference graph calls load complete image and game-item streams and use in-memory name indexes. The graph is a partial stored-name model, not a runtime resolver; do not automatically delete assets or repair unmatched names based on it. External scripts, runtime defaults and dynamic references are not covered.

Script analysis is lexical only and never executes VBScript or activates COM objects. Decoded scripts are limited to 8 MiB after VPin parsing, with a per-statement token cap and bounded pages. Owner and API matches are hypotheses, not authorization to execute or edit a table. Input allocations before the script-size check remain unbounded.

Detailed object inspection uses an explicit property allowlist; primitive meshes and full drag-point arrays are never returned. The worker may still allocate the entire game-item stream set when extracting a single object. Property values are stored data, not runtime simulation results.

Structured audit invokes the upstream full-table audit, including AST parsing, within an isolated worker. The script-only filter applies after all upstream checks. Large assets, mesh validation and AST allocations may still exhaust resources. No upstream diagnostic, including unused-asset suggestions, authorizes automatic deletion, and no VBScript is executed.

Unified graph uses stored and lexical candidate evidence only. It does not open external files, activate COM, map DOF devices or execute code. A unique name match does not guarantee runtime symbol binding. Do not infer safe rename/delete or complete change impact from absent graph edges. Full image/sound/object stream allocation and lexical scanner limits still apply.

Read-only change planning computes content fingerprints and proposed script bytes in memory. A plan ID is not a signature, authorization, or persistent transaction. Manifest validation recomputes the preview against the current source, but double hashing cannot exclude adversarial swap-and-restore races. No write operation, syntax certification, encoding round-trip guarantee, approval or apply behavior is provided.

An experimental local operator CLI mode --apply-reviewed-plan is gated by VPX_ENABLE_WRITES=1 and disjoint existing VPX_OUTPUT_ROOT. It is not reachable from MCP or native worker IPC. It revalidates the preview, source and stage fingerprints, MAC, script round-trip, non-CODE GameData bytes and other stream names/hashes; refuses collisions and publishes without clobbering. This is not authenticated approval, transaction expiry, a sandbox, crash-proof publication, syntax validation or a guarantee against hostile filesystem races. Direct local CLI execution has no worker deadline. Use private directories, trusted files and explicit operator review. Never enable or expose it as an arbitrary agent shell command.

Local copy publication now refuses a script-parse-error finding from the pinned VPin AST-enabled audit. The receipt includes parser status and aggregate audit severity counts. This is a static check, not a VBScript runtime compiler or proof of harmless behavior. The audit reads the full staged table and has no local CLI memory/deadline guarantee. Other findings do not constitute automatic rejection or permission to launch code.

Local editing now requires an operator-only persisted approval and single-use transaction; direct --apply-reviewed-plan is retired. Approval binds canonical source/output roots, destination, exact manifest and a 1–3600 second wall-clock expiry. Exclusive claim files coordinate cooperating local processes; failed or interrupted claims are not retried. State files include script fragments; restrict filesystem access and retain records. Approval IDs are not credentials, local filesystem modification can defeat checks, expiry depends on wall clock, and output publication and outcome recording are not one atomic transaction. A claim without outcome requires manual inspection. No MCP write endpoint or authenticated approval UI.

Transaction inspection is local and read-only; candidate.json records the staged fingerprint before publication. Matching candidate/receipt hashes and MAC/script checks are observational evidence, not authenticated provenance. Inspection cannot prove a particular process published the destination; it does not promote unknown claims or retry them. It reads trusted files only, with no local deadline or memory sandbox.

Numeric property planning is read-only and uses a typed allowlist, stored f32 equality and source/object identity checks. Conservative policy ranges do not imply safe gameplay. The property manifest is distinct from script manifests and cannot be applied by the current transaction CLI.

Local property application accepts only the typed allowlist and reviewed expected f32 bits. It edits a staging copy, changes a single existing sized BIFF field, refuses absent/duplicate/noncanonical records, verifies typed readback, exact target stream and unchanged GameData/other stream hashes, recomputes MAC, applies AST parser gate and uses the same expiring single-use transaction. Property plans remain read-only through MCP. No runtime physics guarantee or authenticated provenance.

Asset replacement planning adds an explicit optional VPX_ASSETS_ROOT read boundary. Worker validates relative canonical paths and permitted extensions, bounds candidate reads to 32 MiB and decoded image dimensions to 4096, checks actual formats and PCM lengths, and binds source and replacement fingerprints. No asset bytes are returned or applied. Full existing asset parsing and image decoding still carry resource/parser risks; decoder limits and worker isolation are not a sandbox. Do not expose sensitive or untrusted directories.

Experimental local asset transactions bind the canonical VPX_ASSETS_ROOT and exact reviewed source/replacement fingerprints. Output root must be disjoint from the asset root. The patcher preserves raw metadata and unrelated streams, rejects MD5H/linked/bitmap images and unsupported layouts, recomputes MAC, verifies typed payload readback and retains existing expiry, single-use claims and no-clobber checks. No arbitrary asset format conversion or source mutation. Local CLI still lacks a hard deadline or memory sandbox, and state records are not authenticated. Asset inspection and planning remain read-only in MCP. Trusted inputs only; licensed real-table and runtime testing remain pending.

Global physics edits use exact existing GameData f32 records with typed validation, slope ordering, editor-lock checks and strict byte preservation. The local operator transaction path retains MAC, source hash, parser and no-clobber verification; the MCP interface is preview-only. The opt-in copy regression runner edits private temporary copies only, does not execute VBScript, and reports sanitized aggregate outcomes. Unsupported raw layouts, existing script parser errors, or resource limits can block editing. No runtime physics guarantee or authenticated approval boundary.

Batch transactions are bounded to 2–8 independently validated plans and 48 KiB of manifest JSON. They reject duplicate targets, require one source revision and preserve reviewed order. The local operator workflow uses private alternating copies, verifies every intermediate with existing gates, compares rebased intent, and publishes only the final verified destination without overwrite. This is not a single-copy implementation or a crash-atomic transaction with the outcome log; abnormal termination may leave scratch data. No automatic replay, hard CLI timeout, authenticated approval or runtime certification. Asset-containing batches bind the canonical asset root; all MCP operations remain read-only.

## Opt-in MCP source replacement

Unlike the original read-only baseline, vpx_apply_source_edit can replace source VPX files when BOTH VPX_ENABLE_MCP_WRITES=1 and VPX_ENABLE_SOURCE_WRITES=1 are set, a disjoint backup root is valid, and the request supplies the exact reviewed plan ID and explicit confirmation. The worker enforces the flags independently. All other MCP tools remain read-only. Source replacement uses a cooperating per-file marker, refuses symbolic links/reparse points and Unix hard-linked sources, retains verified original and candidate copies and prepublication evidence, uses existing strict copy validation gates, and publishes an adjacent staged file without a truncate fallback. A timeout or interrupted response may leave an unknown outcome; inspect source and backup fingerprints before retrying. No independent authenticated human approval, OS sandbox, race-free compare-and-swap, complete filesystem ACL/metadata preservation or crash-proof durability. Close external editors and use private trusted directories. Never enable for untrusted clients or inputs. Windows hard-link aliases and hostile races are not fully excluded. Mandatory backups must be retained and protected; restore manually only after verifying hashes and current destination state.

Native comparison is read-only, bounded by existing stream snapshot limits and worker timeout, and returns hashes and selected settings rather than raw media or script text. It excludes MAC stream comparisons, does not establish object identity across reordered slots, and is not a proof of semantic equivalence or runtime compatibility.

### Backup inspection and restore

Backup listing and inspection are read-only, bounded to the configured disjoint output root and exact source path. Evidence is not a signed publication history. Restore is a separate destructive MCP operation with both write flags, explicit confirmation, root-bound record, expected current and original SHA-256, matching candidate, and MAC checks. It uses the same source marker and adjacent replacement, retains a verified recovery backup of the current source, and refuses corrupt, stale or legacy unbound records. No automatic restore, arbitrary historical overwrite, backup deletion or missing-source recovery. As with source writes, trusted local paths, external editor closure and manual inspection after interruption are required. Named object/asset comparisons are read-only and treat duplicates as ambiguous; hash differences are stored-byte evidence, not runtime effects.

Expanded object editing validates exact sized BIFF records (including a selected component of a padded vector), stored f32 bits, source identity and lock state before planning. Editable-field discovery is observational, not authorization. Initial object append uses a private pinned-version template and verifies only the expected new stream, exact SEDT count change and regenerated MAC; all other stream bytes and script are preserved. It refuses ambiguous names, invalid positions, locked tables, mismatched versions and noncanonical slots. Append uses existing copy/opt-in source transactions and mandatory backups, not runtime/script execution; no automatic event wiring, arbitrary serialization of the source or gameplay certification. Field-level comparison is bounded and incomplete by design.

### Initial structural authoring (PR #3)

Native new-table creation requires both write flags, a configured disjoint backup root and explicit confirmation; it uses a single safe filename, private staging and no-clobber publication, so there is no existing source to back up. Tail-only item removal requires a source-bound plan, empty/whitespace script, unique unlocked supported item and no detected collection/group dependency. It never reindexes existing objects or rewrites the script, and verifies exact expected remaining stream hashes. The dependency policy is intentionally incomplete and conservative, not a proof of runtime safety. Source removal uses existing mandatory backups and restore gates. New and appended default objects are not certified playable. No automatic wiring, arbitrary deletion, cascading edits or mixed structural batches. Private trusted directories and external-editor closure remain required.

Asset insertion reuses bounded trusted media loading, exact source and input SHA-256, canonical external-root binding for local approvals, and exact generated stream verification; it never executes imported data. The existing source-write backup and lock rules apply. Whole-script initialization/replacement is separately discriminated, binds the entire old decoded script, enforces text and IPC caps, and uses the existing parser, byte-preservation and encoding readback gates. Neither syntax validation nor media validation guarantees runtime behavior or safety of executing a table. No mixed structural batches, arbitrary asset deletion or automatic assignment.

Configured-object duplication is limited to canonical simple streams, empty-script tables and unlocked, unique, ungrouped originals outside collections. It preserves every stored byte outside NAME and VCEN, but does not certify runtime dependencies or duplicate event wiring. Reference assignment binds exact source and old/new stream fingerprints, requires a unique existing image or rendering material and an explicit supported ASCII reference record, and verifies unrelated bytes and MAC. Absent fields, arbitrary string paths, ambiguous names and missing references are refused. Existing source-write flags, backup and transaction limits apply. No runtime execution.

Legacy material creation supports only the pinned format and complete canonical parallel rendering/physics arrays. It appends generated fixed-size rows and updates the explicit MASI count without rewriting unrelated GameData records; modern/mixed representations, invalid bounds and duplicate names are refused. Reviewed hashes, typed readback, MAC/AST checks, source-write opt-in and backups remain required. New material defaults are not certified for gameplay.

Typed boolean/RGB object edits use a fixed allowlist and strict value types, unique canonical records, exact old values and source/stream hashes. The unused color byte is preserved. Existing approval, source-write opt-in, backup, MAC, script and no-clobber gates apply; missing or unsupported nested records fail closed. Runtime behavior remains unverified.

Modern material authoring is restricted to format 1080, complete aligned unique catalogs or empty catalogs, and exact canonical target records for replacement. No automatic upgrade, rename, or dropping unknown target bytes. New compatibility rows use pinned VPin conversion; exact GameData hashes, unrelated stream verification and existing transaction/backup safeguards apply.

Table-level references require exact source, original value, explicit unique canonical GameData record and exact unique catalog destination. No arbitrary record paths, external paths, absent tags or reference clearing. Script, unrelated records/streams, MAC and existing publication/backup gates remain protected.

Control-point geometry creation uses bounded typed dimensions and coordinates, unique names, validated control segments and exact generated stream hashes. It reuses existing append-only publication and backup gates; no runtime mesh, script execution or gameplay safety guarantee.

Collection authoring requires an empty script, exact unique unlocked member names, canonical stream slots, exact old target records for replacement and no rename. Changes are limited to one collection stream, SCOL on append and MAC. Event behavior remains untested; existing review and backup gates apply.

Asset removal is tail-only and requires an empty script, known item catalog, no linked images, exact unique name and no detected stored references/name occurrences in other streams. Conservative byte scans may refuse safe assets and do not prove absence of external/encoded/runtime dependencies. Existing approval, backup and exact unrelated-stream checks remain mandatory.

Existing control-point edits require exact expected values and canonical sized nested records, preserve other bytes, refuse locked points and validate control path geometry. Runtime clearance and mesh behavior are not certified.

Structural batches permit multiple uniquely named item appends or one tail removal (not mixed), no script edit alongside structure, exclusive ownership of hash-bound object streams and duplication origins, private intermediate copies, recomputed exact intent and final cumulative readback. No partial public output.

Geometry duplication is limited to known canonical wall/ramp/rubber records, empty script, ungrouped/uncollected unlocked source and points, bounded translated control geometry and exact stream fingerprint. No runtime path clearance certification.

Batch media insertion binds independent catalog slot offsets, exact reviewed external media fingerprints and generated stream hashes, rechecks inputs before publication, and preserves the same approved asset-root restrictions.

Full GameData-hash-bound collection/material/reference/removal operations are exclusive of other GameData writers in a batch; asset removal also excludes reference assignment and replacement. Full original/proposed hash evidence is retained rather than ignored on rebase.

Tail removal rejects decoded named surface references. Wall removal additionally refuses unknown item types and any narrow/wide name occurrence outside the target stream; conservative false positives and unmodeled runtime/encoded references remain possible.

Single-copy numeric batches are limited to validated fixed-width object/global properties. Cumulative expected bytes are built independently, every stream hash and full GameData are checked after mutation, and MAC, typed readback, parser, source freshness and no-clobber publication remain mandatory. No fallback on failed validation.

Invisible polygon trigger edits/duplication require an exact canonical stored center equal to the point mean and patch that center together with nested points; other trigger shapes and rounding mismatches are refused.

Point topology changes require unlocked auto-textured non-slingshot points, exact reviewed source/count and canonical removed child bytes. Retained point records are never reserialized. Runtime geometry and texture interpolation are not certified.

Object/geometry/media append generation is restricted to exact source format 1072 or 1080, using version-matched isolated templates. This is not source version conversion or a claim of runtime compatibility.

Sequential preview simulates typed operations only on private temporary copies. Every step binds the original source hash and exact expected intermediate values; complete stream-state hashes (excluding MAC, separately verified) and normalized typed plans are replayed and compared before final publication. Existing per-operation dependency and parser gates are retained. Full and fragment script editing are last-only, sequence is bounded, and no unknown scripts are executed. A worker timeout may leave private temporary files; it does not authorize any public source replacement. No runtime certification.

Sequential replay validates manifest size, schema, source identity, plan ID, chain links and final state before staging; replays valid manifests regardless of caller-supplied hash claims. Input media and table sizes, cumulative intermediate sizes and evidence are bounded. These limits do not measure every internal I/O operation.

The append-only single-copy path is restricted to independently reviewed compatible item/media appends and numeric edits. It generates reviewed streams against the original source, binds deterministic slot offsets, and verifies the complete cumulative snapshot, parser, MAC, source and media inputs. It does not bypass sequential dependency checks.

Shaped-light geometry support is restricted to playfield lights with valid closed polygons and canonical markerless records. Translation preserves the independent light center offset; point edits do not recenter the light. Backglass coordinate layouts are excluded.

Batch topology changes use original-list indices and exact deletion values, with 2–16 actions and bounded final point count. Retained records remain untouched; geometry and center constraints are checked on the final shape, not a partially applied public state.

OBJ inspection uses the existing rooted regular-file resolver with an explicit OBJ extension policy, bounded reads, exact file hashes and a restricted parser. It never follows material libraries, external references or unsupported directives; no runtime is invoked.

Primitive mesh edits bind exact source and external OBJ fingerprints, use bounded zlib inflation and typed readback, refuse animated/playfield/explicitly bounded or partial/mixed mesh records, and preserve all nonmesh records. Existing asset-root, approval and backup gates apply. No runtime physics safety certification.

Flasher structural authoring is restricted to ordinary playfield polygons with no display links or deprecated stored center records. Removal additionally checks other streams for name occurrences. Runtime rendering is not certified.

Named surface edits require a unique exact unlocked wall destination or an explicit empty reference; all other reference policies remain unchanged. Wall dependency removal checks recognize these stored references. Runtime surface selection and collision height are not certified.

Native mesh inspection bounds raw item reads, declared counts, inflation output and response pages; rejects nonfinite vertices, out-of-range indices and incomplete/mixed storage. Animation payloads are never inflated. Mesh inspection does not certify collision geometry.

OBJ export returns text only, bounded by existing native mesh inspection/page limits and exact source SHA-256. It does not choose an output path, write files, emit external material links or decode animation frames.
