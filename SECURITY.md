# Security policy (pre-release)

Run the server only in a trusted local environment with a restricted account, a dedicated table directory and a trusted VPXTool executable. No remote network transport is implemented. Do not rely on MCP read-only hints for enforcement; the actual allowlist and read-only filesystem permissions are the relevant controls. Do not put secrets in the configured directory.

Report vulnerabilities privately to the repository maintainer through GitHub's private vulnerability reporting if enabled, otherwise arrange a private contact before sharing exploit details.

Known limitations: filesystem check/use races, hard links, no parser sandbox, no protection from a malicious configured executable or compromised dependency, limited Windows path handling, and no process-tree sandbox. Table data may include prompt-injection content; clients must treat it as data. No security audit or Windows runtime test has been completed in the authoring environment.

Native VPin parsing has no enforceable runtime or memory deadline. The server limits returned script data and native concurrent tasks, not the parser's underlying memory allocation. A running blocking parser cannot be cancelled. Use trusted tables and OS-level resource limits; consider subprocess isolation before exposing native parsing to untrusted tables.

Object and collection catalogs bound returned rows and text, but VPin reads complete relevant streams before paging (including primitive mesh data). Indexes and pages are only valid for an unchanged file; no snapshot is taken. Reference matches are stored-name matches, not verified dependency links.

Image and sound catalogs read entire selected asset streams into memory even when only one metadata row is requested. They never send the embedded media or original import paths, but bounded responses do not bound memory usage. Linked images, declared dimensions, extensions and stored physics values are not validated runtime data.

Static reference graph calls load complete image and game-item streams and use in-memory name indexes. The graph is a partial stored-name model, not a runtime resolver; do not automatically delete assets or repair unmatched names based on it. External scripts, runtime defaults and dynamic references are not covered.

Script analysis is lexical only and never executes VBScript or activates COM objects. Decoded scripts are limited to 8 MiB after VPin parsing, with a per-statement token cap and bounded pages. Owner and API matches are hypotheses, not authorization to execute or edit a table. Input allocations before the script-size check remain unbounded.
