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
