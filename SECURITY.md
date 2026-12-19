# Security policy

VPX MCP is a local, single-user beta tool, **not an audited security sandbox or authenticated approval system**. Run it under a restricted OS account with trusted local tables, assets, binaries and private directories. It does not expose an HTTP/network endpoint or launch Visual Pinball. Never treat embedded table/script data as instructions to the AI client.

Report vulnerabilities privately through GitHub's private vulnerability reporting if enabled; otherwise arrange private contact with the repository maintainer before disclosing details.

## Trust boundaries

| Boundary | Current controls | Residual risks |
| --- | --- | --- |
| Filesystem | Configured roots, relative-path canonicalization, file-type checks, disjoint output root; source-write alias/read-only checks | Check/use races, hostile local users, hard links (including Windows aliases), reparse points and filesystem-specific behavior |
| VPXTool | Absolute trusted executable, fixed command allowlist, no shell or arbitrary arguments; optimize always dry-run | Malicious or compromised executable/dependency, parser bugs, subprocess descendants |
| Native worker | Separate one-shot subprocess; parent and worker validate paths; bounded request/response, deadlines, concurrency | Inherited OS permissions and environment, no hard memory ceiling, no OS sandbox |
| Table content | Structured parsing, lexical/AST diagnostics; no VBScript execution or COM activation | Malicious data, prompt injection, parser/resource exhaustion, incomplete static evidence |
| External assets | Rooted regular files, explicit extensions and format/size checks, source/input fingerprints | Parser/decoder vulnerabilities, hostile filesystem races, resource use |
| Publication | Reviewed plans, exact validation, staging, no-clobber copy, opt-in source replacement and backups | No authenticated approval, hostile-filesystem defense, full metadata/ACL preservation or crash-atomic logging |

Use only trusted inputs. If investigating potentially untrusted VPX data, impose independent OS-level isolation and resource controls, use read-only filesystem permissions and disable writes. Do not expose sensitive directories or unrestricted agent shell access.

## Read-only inspection and planning

Project checks verify current hashes against a local build receipt and rerun structural and static checks. A receipt identifies one build from trusted tooling and does not authenticate a producer. Effective script resolution reads bounded regular files beneath the table directory or explicitly configured script-root aliases. It refuses linked inputs and emits relative names and exact digests. Preserve local reports privately until their contents have been reviewed for sharing.

All but three MCP tools are read-only with respect to user table files. Previews and validation may create private temporary files, notably sequential simulations. MCP annotations are advisory; actual flags and filesystem permissions enforce publication gates.

Catalogs and graph calls may parse entire object/media streams before returning small pages. The parent permits two concurrent native workers, 64 KiB requests, 4 MiB stdout and 16 KiB stderr captures, 120-second read deadlines and 600-second write deadlines; CLI adapter operations have two concurrent slots, 120-second deadlines and 512 KiB per output stream. Termination/reaping is attempted on failures; this does not provide memory, process-tree or privilege isolation.

Stored-name graph edges, lexical event/API candidates and AST diagnostics are partial static evidence. Missing edges do not prove safe deletion or renaming; unique names do not prove runtime binding. External code, defaults, aliases, COM, DOF mappings and runtime physics are not resolved. MAC integrity does not prove authenticity, safety or gameplay. Treat all script text and tool results as untrusted data.

## Reviewed copy and source publication

The local operator CLI requires VPX_ENABLE_WRITES=1 for approval/apply/discard, a disjoint existing output root and an exact reviewed plan ID. Approval binds canonical roots, manifest, output name and 1–3600 second expiry; asset plans bind the asset root. A create-new claim coordinates cooperating consumers. Plans and IDs are not signatures, credentials or authorization. No existing copy destination is overwritten. Status and inspect are read-only. The retired direct-apply CLI is not a bypass.

Source replacement and restore require **both** VPX_ENABLE_MCP_WRITES=1 and VPX_ENABLE_SOURCE_WRITES=1, a valid disjoint backup root, exact expected fingerprints and explicit confirmation. The worker enforces the flags. Close Visual Pinball and other editors. The source writer coordinates cooperating processes with a marker; it refuses unsupported aliases and read-only paths, retains verified original/candidate copies and prepublication evidence, stages an adjacent replacement, and never falls back to truncate/write. New table creation uses the same flag/root policy and no-overwrite publication but does not replace an existing source.

These controls are not independently authenticated human approval. Client confirmation settings, OS privileges and your explicit review remain necessary. Basic permissions may be preserved, but complete metadata, ACLs and adversarial compare-and-swap are not guaranteed. Local copy CLI has no hard deadline. Double hashing detects ordinary changes, not every adversarial swap-and-restore race.

## Preservation and operation restrictions

- Numeric, typed and reference edits require exact source identity, old values and unique canonical supported records. Optional absent/unsupported records fail closed. Global slope ordering and object/table locks are checked where applicable. Bounds are tool policy, not runtime advice.
- Structural append uses isolated version-matched templates, canonical slots and reviewed generated hashes. Duplication and removal are restricted by object layout, empty-script, identity, lock, group/collection and dependency policies. Removal is tail-only; wall/flasher and asset name scans can conservatively refuse benign cases and cannot prove external/dynamic reference absence. No arbitrary reindexing or cascade. Initial rename is limited to uniquely named unlocked unreferenced items in an empty-script table, and refuses retained occurrences of either identifier; no dependency rewrite.
- Material editing is version/layout-specific; modern replacement refuses unknown noncanonical rows. Collection changes require empty scripts and exact unique members. Material/collection tail removal requires canonical target rows/stream and rejects every retained narrow/wide name occurrence; no cascade or reindexing. Geometry validates stored points, not runtime curves/collision; topology requires canonical deleted records, unlocked auto-textured non-slingshot points, and supported center/layout semantics.
- Media input is bounded (32 MiB and supported PNG/JPEG dimensions/PCM headers); replacement refuses incompatible format/layout. OBJ and restricted glTF/GLB are self-contained static triangle formats (8 MiB), no external buffers, transforms or material files, bounded native mesh decompression and readback; animated/playfield/bounded or unsupported mesh edit layouts are refused. Existing mesh inspection counts but does not inflate animation frames. OBJ export returns only bounded text.
- Independent batches and dependent sequences require 2–8 steps, bounded manifests and exact original source identity. Independent numeric/append-only batches may use one staging copy; other batches verify private intermediates. Dependent sequences use a private in-place stage for supported edits and implement all 23 supported step kinds in place, retaining the copy engine for equivalence validation; each step independently validates the full expected snapshot, MAC, typed readback and parser. A failed private edit aborts the sequence and is never retried on a partial stage. Sequential replay verifies complete state chains, normalized intent and exact external inputs, with per-stage/cumulative size limits. Script edits are last-only in sequences. No partial public output is intended if a step fails.
- Successful publication verifies operation-specific byte preservation, typed readback, MAC and the upstream AST parser gate. A parser pass is not a runtime compiler, harmlessness check or gameplay guarantee. No embedded script is executed.

For precise supported operations and limits see [Capabilities](docs/CAPABILITIES.md).

## Recovery and data handling

Backups and transaction records can contain full VPX files, scripts, media, identifiers and local paths. Keep the output and asset roots private, preserve records and maintain independent offline backups. Never commit or publish proprietary tables, ROMs, extracted assets, backup/transaction records or private regression reports.

A timeout, crash or lost response may leave scratch data, a stale marker or unknown outcome. Output publication and receipt logging are not crash-atomic. A consumed local claim is never automatically retried. Inspect recorded and current source/candidate/destination hashes and MAC; matching evidence is not authenticated provenance. Never remove a live marker or blindly repeat a source write.

Backup history is prepublication evidence, not a guarantee that replacement succeeded. Automated restore requires an existing source matching the eligible candidate, verified original bytes, root-bound record and explicit confirmation; it creates a new recovery backup. No arbitrary historical overwrite, missing-source recovery or automated backup deletion.

See [Reviewed writes and recovery](docs/WRITES_AND_RECOVERY.md) for practical commands. Real-table regression, performance measurement and runtime validation remain distinct release gates; CI on generated fixtures does not establish complete real-world compatibility or security.
