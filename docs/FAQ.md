# Frequently asked questions

## What is VPX MCP, in one sentence?

A local, read-only-by-default MCP server that gives an AI assistant structured
tools to inspect, diagnose, review and (optionally) edit Visual Pinball X
tables, plus a set of command-line builders for making new table components.

## Is it an official Visual Pinball project?

No. VPX MCP is independent. It builds on upstream [VPin](https://github.com/francisdb/vpin)
and the vendored [VPXTool](https://github.com/francisdb/vpxtool) 0.40.6, and
does not depend on Visual Pinball, VPW, VPForums or any particular table
generator.

## Does it launch Visual Pinball, run scripts or play my table?

No. Every MCP tool and every `vpx-mcp` command described in the docs is static:
it parses bytes, plans, validates, records and compares. It does not execute
VBScript, start PinMAME or operate a ROM. The only player-related features are
`--runtime-control` and `--runtime-receipt`, which read state from a session
**you** start and turn it into evidence.

## Do I need Rust or Python to use it?

No. Use the release binary and an MCP client. Rust is needed only to build from
source, and Python only for the repository's test harnesses and helper scripts.
See [Requirements](REQUIREMENTS.md).

## Does it work on macOS or Linux?

It builds from source there, but the published package and CI cover Windows only
([Getting started](GETTING_STARTED.md)). Linux and macOS runners are currently
disabled, so nothing is verified on those platforms by CI.

## Does it send my data anywhere?

No. The server is stdio-only, has no HTTP port and makes no outbound calls.
Whatever your MCP client sends to its model provider is the client's business,
not the server's.

## Can I point it at my whole table library?

No. Use a private folder of trusted copies. Root confinement prevents escape
from `VPX_TABLES_ROOT` but is not a sandbox for hostile files, so do not use
tables you would not open yourself.

## Which table formats can it edit?

Authoring targets the two stored layouts it was written against: 1072 and 1080.
Newer stored layouts (1081 and later) are not authoring targets and remain an
open compatibility gate ([matrix](COMPATIBILITY_MATRIX.md)); see
[Capabilities](CAPABILITIES.md) for the operation-by-operation table. The
from-scratch compiler writes 1072/1080 candidates.

## What is the difference between a plan, a change set, a merge and a transaction?

- **Plan** — a deterministic, fingerprinted preview of one or more operations
  with a `plan_id`; produced by a planner and checked by its validator.
- **Change set** — a portable, named package of validated same-source
  operations with a content ID, for sharing or applying later.
- **Merge** — the combined result of two contributions against a common base.
- **Transaction** — the single-use record of an approved publication under
  `VPX_OUTPUT_ROOT` (approval TTL 1–3600 s).

None of them writes anything by itself. See
[Reviewed writes and recovery](WRITES_AND_RECOVERY.md).

## Where do backups and edits go?

Edits published as copies, retained source backups, restore backups and
transaction records all live under `VPX_OUTPUT_ROOT`, which must be disjoint
from the table, asset and project roots.

## Why is a field or object refused?

Because the tool only edits what it can prove it understands: allowlisted
properties, canonical records, unlocked tables, empty-script rules for
structural edits and conservative dependency checks. The message tells you
which rule applied; there is no override.

## Is a clean audit the same as a working table?

No. Static checks (MAC, references, AST, compatibility rules, layout, mesh
validation) are evidence, not certification. Gameplay needs a real player
session, and that evidence comes from you or your CI, not from the server.

## What is the compatibility scan actually checking?

41 static rules against an explicit player/profile/catalog identity, with
evidence and playtest requirements. Incomplete coverage cannot be reported as a
pass. See [Compatibility](COMPATIBILITY.md) and the
[compatibility matrix](COMPATIBILITY_MATRIX.md).

## Do I need a ROM set?

Only if you run a ROM-driven table yourself in your own player session. The
server and its tests never need ROMs, and no ROM is ever bundled.

## What are companion MCP servers and do I need them?

They are optional separate tools — PhotoCraft, Blender (`sandraschi/blender-mcp`),
the VPX Editor MCP and document/video helpers — that you can add beside VPX
MCP in your client. VPX MCP itself drives only PhotoCraft and Blender, and only
through `--photocraft-recipe` and `--blender-jobs`. See
[Companion MCPs and tools](COMPANION_MCPS.md).

## Why do I not see all 145 tools?

Either the client started an older executable, or `VPX_TOOL_PROFILES` limits
the list (`inspect`, `audit`, `author`, `optimize`, `project`, `cabinet`).
Unset it or use `full`; check `vpx-mcp --version`.

## Is it free to use?

The source is MIT licensed ([LICENSE](../LICENSE)). Upstream projects keep their
own licences; the vendored VPXTool provenance is in
[vendor/vpxtool/UPSTREAM.md](../vendor/vpxtool/UPSTREAM.md).

## Where do I report a bug or a vulnerability?

Bugs: open an issue with the checklist in
[Troubleshooting](TROUBLESHOOTING.md#reporting-a-problem). Security problems:
follow [SECURITY.md](../SECURITY.md).
