# Reviewed writes, backups and recovery

## Project output publication

`VPX_ENABLE_PROJECT_WRITES=1` permits only new project artifacts under the separate project root. Initialization requires explicit confirmation. Extraction leaves the original VPX intact and reserves an absent destination. Assembly validates a private snapshot, refuses an existing VPX or receipt, and rechecks source and manifest before copying verified output into place.

Keep a verified VPX with its `provenance.json`. To rebuild, archive those files together or configure and review a new build directory. An interrupted assembly can leave a receipt without its VPX. A project check treats that pair as incomplete. Inspect the project and archive the incomplete evidence before retrying. A stale or invalid receipt never makes a candidate eligible for required checks. The receipt is local drift evidence from a trusted build process. Obtain publishable evidence by rebuilding the reviewed Git revision in trusted CI. [Project check and deployment](https://github.com/ajbergh/vpx-mcp/blob/main/internal/GITHUB_PIPELINE.md#project-integrity-and-deployment)

Extraction and assembly check cancellation before publishing the receipt. Once publication begins, allow it to finish and inspect the resulting files if the client disconnects. If extraction fails after reserving its destination, inspect any remaining files and archive the incomplete destination before retrying. Publication preserves files created in the destination by another process.

VPX MCP is read-only by default. There are two separate publication modes: a local operator-controlled copy workflow and an explicitly enabled MCP source-write workflow. The latter replaces the selected VPX. Begin with a disposable table and close Visual Pinball and other editors before modifying it.

## Choose the right publication mode

| Mode | Source modified? | Enablement | Destination |
| --- | --- | --- | --- |
| Inspect / plan / validate | No | None | No public output; sequences can simulate privately |
| Local copy approval | No | VPX_ENABLE_WRITES=1 | New filename under disjoint VPX_OUTPUT_ROOT |
| MCP change-set application | No | VPX_ENABLE_WRITES=1, exact content ID and confirm_apply=true | New filename under disjoint VPX_OUTPUT_ROOT |
| MCP editor-import application | No | VPX_ENABLE_WRITES=1, exact expected_import_id and confirm_apply=true | New filename (and optional fresh extracted source dir) under disjoint VPX_OUTPUT_ROOT |
| MCP merge application | No | VPX_ENABLE_WRITES=1, exact merge ID and confirm_apply=true | New filename under disjoint VPX_OUTPUT_ROOT |
| MCP source replacement | Yes | Both MCP write flags + disjoint VPX_OUTPUT_ROOT | Original path with mandatory retained backup |
| MCP create table | Creates a new file only | Both MCP write flags + disjoint VPX_OUTPUT_ROOT | New safe filename at table root |
| MCP restore | Yes | Both MCP write flags + disjoint VPX_OUTPUT_ROOT | Existing source; retains a recovery backup |

Use the copy workflow first. Enable source replacement only for trusted clients with suitable permission settings. MCP hints and request confirmation are **not an authenticated human approval system**.

## Common planning and review

1. Obtain the current source SHA-256 with `vpx_get_table_fingerprint`. Inspect actual object/asset indices, exact names, values and eligibility.
2. Generate the appropriate planner request. Do not guess old values or reuse indices from another revision.
3. Review the entire returned manifest: source path/fingerprint, target, exact old/new values, external inputs, ordered evidence and plan ID. Ask the assistant to summarize the proposed change, but save the original JSON object, not its summary or a wrapper around it.
4. Recompute using the matching validator from the [tool reference](TOOL_REFERENCE.md). A validation error blocks publication. Regenerate against the new source if stale.
5. Explicitly approve the chosen publication mode. The field `apply_enabled:false` is normal in preview manifests; it does not mean that a separate, explicitly authorized apply is impossible.
6. After publication verify the receipt, inspect target values, compare revisions and run integrity/static diagnostics. Keep backups and receipts private.

Plan IDs are deterministic content fingerprints, not signatures, credentials or persistent approvals. Preview is not a runtime check.

## Apply and reverse a portable change set

`vpx_changeset_apply` revalidates the supplied envelope against the exact current source and any configured external inputs, checks the caller-supplied `expected_changeset_id`, and creates/applies a single-use transaction. Configure `VPX_OUTPUT_ROOT` as an existing directory separate from `VPX_TABLES_ROOT`, and set `VPX_ENABLE_WRITES=1` in the MCP server environment. The request must include `confirm_apply:true`, a safe new `output_name`, and `ttl_seconds` from 1 through 3600. The destination must not already exist. This changeset mode never overwrites the source and does not use or require the separate MCP source-write flags.

The deterministic change-set ID is an integrity fingerprint, not a signature or proof of human approval. Review the complete envelope and explicitly confirm the exact ID before application. Retain the returned transaction ID and receipt. After an interruption, inspect with `--transaction-status ID` and `--inspect-transaction ID`; an unknown claim is not safe to replay. These local inspection commands require the same configured roots but do not require the write opt-in.

`vpx_changeset_reverse` creates a new preview; it does not apply it. It supports script, object scalar-property and global scalar-property edits only, and first verifies that the current candidate exactly matches the original change set's proposed source/script state. Ambiguous fragments, unsupported operation kinds, stale candidates and non-lossless reversals are refused. To reverse an output candidate, configure that candidate's directory as `VPX_TABLES_ROOT` and a different existing directory as `VPX_OUTPUT_ROOT`, then validate and explicitly apply the returned inverse change set. Keep the original and candidate files; when an inverse is refused, recover from a separately verified original or backup.

## Reviewed editor import and rollback

`vpx_project_create_working_copy` (requires `VPX_ENABLE_PROJECT_WRITES=1`) assembles a clean base VPX into a fresh directory under `VPX_OUTPUT_ROOT` alongside `editor-copy.vpx` and a fingerprinted `working-copy.json` (with optional effective-script baseline). `vpx_project_plan_import`, `vpx_project_select_changes`, and `vpx_project_export_changeset` compare a separate editor save against `base.vpx`, keep excluded incidental changes, verified normalizations, rename/ambiguity findings, sidecar shadowing, and unresolved native differences visible, reject unsupported selections and unacknowledged unresolved differences, and export a bounded `ImportChangeSet`.

`vpx_project_apply_import` requires `VPX_ENABLE_WRITES=1`, `confirm_apply=true`, `expected_import_id`, and `ttl_seconds` (1–3600). It revalidates project source, `base.vpx`, and effective script before claiming a single-use transaction under `VPX_OUTPUT_ROOT/.vpx-mcp-editor-import-transactions`, patches only approved edits into a fresh candidate file (with optional fresh VPXTool source extraction), and refuses replay or overwrite. `vpx_project_verify_import` independently rebuilds from `base.vpx` (and optional extracted source) to confirm zero unexpected edits. `vpx_project_reverse_import` emits a preview-only rollback `ImportChangeSet` (and 2–8 op `portable_changeset` when applicable) from the applied candidate back to `base.vpx`. Headless wrappers use `--editor-import status|discard` for transaction inspection and cancellation.

## Merge two contributions

`vpx_merge_analyze` revalidates both contributions against the same source path and exact base fingerprint. It identifies identical scalar changes, divergent same-target values and overlapping script ranges; unsupported structural/media/reference operations are manual-review-only. `vpx_merge_plan` deduplicates identical operations, combines disjoint supported script edits into one bounded fragment, reruns the batch planner and records both parent change-set IDs. It refuses conflicts, unmergeable spans and failed coupled-value/dependency checks. `vpx_merge_validate` rechecks the merge envelope and common base.

After reviewing and validating the merge plan, `vpx_merge_apply` requires the exact `expected_merge_id`, `confirm_apply:true`, `VPX_ENABLE_WRITES=1` and a new filename in `VPX_OUTPUT_ROOT`. It uses the same single-use transaction engine as change-set application. `vpx_merge_validate_candidate` independently rebuilds the plan in private staging, verifies the published candidate MAC and compares exact fingerprints; mismatches are reported, not repaired. This remains static validation, not a gameplay test.

## A. Publish a separate edited VPX copy (recommended first)

This uses the local CLI, **not** an MCP tool. Keep the source, destination and optional media roots disjoint and existing. Save the exact reviewed manifest as `reviewed-plan.json` outside the source folder. Use a new destination filename with .vpx extension.

### Windows PowerShell

Run from the cloned repository:

```powershell
$env:VPX_TABLES_ROOT = 'D:/VPX-Development/Tables'
$env:VPX_OUTPUT_ROOT = 'D:/VPX-Development/EditedTables'
# Only if the plan uses external media or OBJ:
$env:VPX_ASSETS_ROOT = 'D:/VPX-Development/Media'
$env:VPX_ENABLE_WRITES = '1'

$plan = Get-Content .\reviewed-plan.json -Raw | ConvertFrom-Json
$approval = .\target\release\vpx-mcp.exe --approve-reviewed-plan .\reviewed-plan.json Development-edited.vpx $plan.plan_id 600 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or -not $approval.transaction_id) { throw 'Approval failed' }

# Review approval before running:
.\target\release\vpx-mcp.exe --apply-transaction $approval.transaction_id
Remove-Item Env:VPX_ENABLE_WRITES

.\target\release\vpx-mcp.exe --transaction-status $approval.transaction_id
.\target\release\vpx-mcp.exe --inspect-transaction $approval.transaction_id
```

### Linux/macOS shell

Run from the cloned repository; supply the exact reviewed plan ID manually (no additional JSON CLI dependency required):

```sh
export VPX_TABLES_ROOT="/absolute/path/to/tables"
export VPX_OUTPUT_ROOT="/absolute/path/to/edited-tables"
# Optional, for external media/OBJ:
export VPX_ASSETS_ROOT="/absolute/path/to/media"
export VPX_ENABLE_WRITES=1

./target/release/vpx-mcp --approve-reviewed-plan reviewed-plan.json Development-edited.vpx ACTUAL_REVIEWED_PLAN_ID 600

# Read the returned transaction_id and review the approval:
./target/release/vpx-mcp --apply-transaction ACTUAL_TRANSACTION_ID
unset VPX_ENABLE_WRITES

./target/release/vpx-mcp --transaction-status ACTUAL_TRANSACTION_ID
./target/release/vpx-mcp --inspect-transaction ACTUAL_TRANSACTION_ID
```

Replace placeholders and stop if any command fails. The output directory must already exist. Approval TTL is 1–3600 seconds, checked before claim and final publication. Approvals bind canonical roots, destination and exact manifest; asset-containing plans bind the asset root. No overwrite of an existing output is allowed. The old `--apply-reviewed-plan` option is retired.

### Persistent transactions and cancellation

The CLI stores records under `VPX_OUTPUT_ROOT/.vpx-mcp-transactions`. Records may include scripts or source identifiers. Keep them private and retain them to prevent replay.

- `--transaction-status ID` reports recorded state (no write opt-in required).
- `--inspect-transaction ID` checks source/destination and available candidate/receipt evidence (no write opt-in required).
- `--discard-transaction ID` consumes an unclaimed approval; requires VPX_ENABLE_WRITES=1.
- `--apply-transaction ID` consumes one approval. A failed, discarded or interrupted claim must not be automatically retried.

A cooperating create-new claim file permits one consumer. The local CLI has no hard process deadline. Publication and status logging are not crash-atomic; a claim without outcome is `claimed_outcome_unknown`. Inspect the destination and its fingerprints rather than assuming a missing receipt means no publication.

## B. Enable MCP source editing (optional)

Configure your MCP client to launch the server with both write flags and a disjoint, existing backup root. Example Codex configuration:

```toml
[mcp_servers.vpx]
command = 'C:\Tools\vpx-mcp\target\release\vpx-mcp.exe'
[mcp_servers.vpx.env]
VPX_TABLES_ROOT = 'D:\VPX-Development\Tables'
VPX_OUTPUT_ROOT = 'D:\VPX-Development\Backups'
VPX_ENABLE_MCP_WRITES = '1'
VPX_ENABLE_SOURCE_WRITES = '1'
VPX_ASSETS_ROOT = 'D:\VPX-Development\Media'
```

Omit VPX_ASSETS_ROOT if not using external inputs. Adjust paths and restart the client. Check `vpx_get_write_capabilities` and confirm `source_writes_enabled:true`. Do not set the local CLI write flag as a substitute for the two MCP flags.

### Apply one reviewed manifest

After review/validation and your explicit approval, call `vpx_apply_source_edit`. Example request shape:

```json
{
  "path":"Development.vpx",
  "request":{
    "plan":{},
    "reviewed_plan_id":"<exact returned plan_id>",
    "confirm_source_write":true
  }
}
```

**Replace the empty plan object with the entire actual returned manifest**. This is a template, not a valid plan as written. Do not hand-edit the contents or supply a quoted JSON string. Single operations, eligible independent batches and dependent sequences use the same endpoint.

On success, retain the receipt including `backup_directory`, original and updated fingerprints. Re-read the changed file and compare to the intended result. A later plan must use the new SHA-256. Do not blindly replay.

### What happens internally?

The source writer uses a cooperating per-file exclusive marker, refuses unsupported aliases/read-only source paths, validates the exact manifest, and retains original and candidate copies with prepublication evidence under the output root. The underlying copy engine verifies selective byte changes, expected unrelated streams, typed readback, MAC and AST parser status as appropriate to the operation. It then stages an adjacent replacement file and publishes at the source path without a truncate fallback.

Source replacement is experimental and does not provide race-free compare-and-swap, full metadata/ACL preservation, hostile-local-filesystem defense or crash-proof durability. Backups, candidates and temporary stages need disk space. Keep external editors closed, and do not enable this for untrusted clients or files.

## C. Create a new empty table

With the MCP flags and backup root enabled, call `vpx_create_table`:

```json
{"path":"NewTable.vpx","request":{"confirm_create":true}}
```

Use a single safe root filename. It creates a minimal version-1072 table without overwrite and verifies it. No existing file is replaced, so there is no original backup. This is not a playable game by itself. Use the [authoring guide](HOW_TO.md) to populate it.

## D. Inspect and restore a source backup

Backup inspection is read-only and works with the output root configured even if write flags are disabled.

1. `vpx_list_backups` with `{"path":"Development.vpx","query":{"limit":20}}` lists recorded source revisions.
2. `vpx_inspect_backup` with `{"path":"Development.vpx","backup_directory":"<returned backup directory>"}` checks original/candidate SHA-256, MAC, current source relation and eligibility.
3. Review evidence. A record is prepublication evidence, not a guarantee that the write completed. The current file must exist and match the candidate for automated restore.
4. Enable both MCP write flags only if you explicitly want to restore. Call `vpx_restore_backup`:

```json
{
  "path":"Development.vpx",
  "request":{
    "backup_directory":"<returned backup directory>",
    "expected_current_sha256":"<current candidate SHA-256>",
    "expected_backup_sha256":"<verified original SHA-256>",
    "confirm_restore":true
  }
}
```

Restore refuses a stale, mismatched, corrupt or unbound backup. It stages a verified replacement and creates a fresh backup of the revision being replaced. This new record can support a deliberate redo when eligible. Verify the resulting source fingerprint; keep both records. No arbitrary historical overwrite, missing-source restore or automatic deletion is provided.

Backup directories contain at least the retained original/candidate VPX copies and prepublication evidence. Do not store them in a public directory or commit them. Preserve your independent offline backups as well.

## E. Handle interruptions and failures

| Situation | Safe response |
| --- | --- |
| Validation rejects a stale source | Inspect again, regenerate and review; do not alter fingerprints. |
| Source write times out or connection drops | Treat outcome as unknown; get current fingerprint, list and inspect backups, compare original/candidate/current. |
| Source lock remains | Check for an active process or external editor; inspect evidence before any manual lock cleanup. Never remove a live marker. |
| CLI approval claimed, no outcome | Run status and inspect. Verify candidate/destination evidence; do not retry the consumed transaction. |
| Output already exists | Choose a new filename and fresh approval. Do not overwrite it. |
| Backup does not match current revision | Do not force a restore; preserve all revisions and inspect manually. |
| AST parser error or unsupported record | Investigate the original and proposed data. Do not bypass validation to get a write through. |

Disable the two MCP write flags and restart when you no longer need source editing. Keep the backup root configured for read-only history inspection if desired.

See [security policy](../SECURITY.md) for trust assumptions and [development/testing](https://github.com/ajbergh/vpx-mcp/blob/main/internal/DEVELOPMENT.md) for regression coverage.
