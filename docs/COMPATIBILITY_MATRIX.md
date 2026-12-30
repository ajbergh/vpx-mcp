# Tested compatibility evidence matrix

See the [VPXCompat refactor tracker](https://github.com/ajbergh/vpx-mcp/blob/main/internal/VPXCOMPAT_REFACTOR.md) for the implementation status and missing detector fixtures.

This matrix separates the configured Visual Pinball player from the saved VPX
layout. The player is selected from explicit build and platform configuration;
the file version never selects a player. A source or format parser accepting a
file is not evidence that a particular player opens, saves, renders or plays it.

The tested release run's executable identities, source revision, exact MCP tool
inventory, generated fixtures and checks are published in
[COMPATIBILITY_EVIDENCE.json](COMPATIBILITY_EVIDENCE.json). That report contains
only public-safe metadata and generated-fixture results.

## Player build and platform

| Explicit player profile | Platform | Static profile coverage | Player execution |
| --- | --- | --- | --- |
| Visual Pinball 10.8.0, build 2051 | Windows | Explicit profile was exercised in generated deployment smoke on a 1072 fixture. Compatibility catalog records the WAV issue's reported unaffected baseline. | Not run. |
| Visual Pinball 10.9 Beta 2, build 7328 | Windows | Explicit profile was exercised in generated deployment smoke on a 1072 fixture. Catalog records a source-reviewed WAV fix commit and the still-open wall change; neither is runtime evidence. | Not run. |
| VPX 10.8.1 build 5436 and VPX 10.9 build 7267 | Windows | Compatibility catalog records these issue-reported affected build points; player execution was not performed. | Not run. |
| Other builds/platform pairs | Windows, Linux, macOS | Catalog build outcome is unknown unless explicitly source-linked; this does not imply unaffected behavior or supported platform coverage. | Not run. |

These are historical profiles, not recommendations to install or use either
player. Linux and macOS MCP behavior, mobile builds and cabinet-specific
configurations are not covered by this Windows run. A source-reviewed lookup
policy is not a host integration or gameplay result.

## Saved VPX layout

| Saved format/layout | Evidence | Classification and boundary |
| --- | --- | --- |
| 1072 | VPXTool 0.40.6 generated fixtures; extraction, assembly, native verification and repeat-build round-trip checks executed. | Executed generated structural checks. Includes only the documented exact empty `CustomInfoTags` normalization; unexplained differences remain visible. |
| 1080 | VPXTool 0.40.6 generated fixture; repeated assembly and round-trip checks executed. | Executed generated structural checks; no player launch or gameplay. |
| 1081–1089 | No generated or authorized fixture in this increment. | Incomplete input coverage; no blanket parse, edit, round-trip or player-support claim. |
| 1090 and newer | No generated or authorized fixture in this increment. Current upstream source review is not fixture evidence. | Unsupported by this evidence matrix; actual MCP behavior is unassessed. |
| Other/unknown layouts | No fixture unless specifically listed above. | Unsupported or incomplete for the operation under review; retain explicit unknowns. |

## Native scanner evidence

The Windows rehearsal uses generated 1072 base and candidate builds, 1080 script overrides and a separate 1080 audio and geometry fixture. All 19 delta IDs matched the [reference](https://github.com/ajbergh/vpx-mcp/blob/main/internal/VPXCOMPAT_REFACTOR.md#native-scan-evidence) across the fixtures. The exact build catalog covers two checks. A detector hit alone carries no player support claim. Binary layouts outside 1072 and 1080 have incomplete binary coverage. The full local report can contain private names. The pipeline publishes a restricted subset.

## Cross-axis interpretation

The generated project and script-resolution tests do not launch Visual Pinball.
The 1072 and 1080 VPXTool round trips therefore establish layout-specific
structural behavior only; they do not prove compatibility for either player
profile. The 2051 and 7328 profile cases exercise explicit resolver
configuration on 1072. The native 7328 rehearsal adds 1080 static checks, not player rendering or gameplay. The
`vpx_compare_player_versions` tool evaluates catalog records for explicit
build/platform inputs; it is not an executable player comparison and does not
inspect a table. No untested player/layout combination is inferred from either
axis.

Classifications mean:

- **Executed:** the named check ran on the named generated fixture and result.
- **Source-reviewed:** pinned source was inspected; runtime behavior was not run.
- **Incomplete:** required fixture/input or host information is absent.
- **Unsupported by this evidence:** no support claim is made for that target.

Manual playtest recommendations in the rule catalog are guidance only. Player
execution and gameplay remain separately authorized manual validation. Routine
builds and CI never launch a table or execute its script.

## Extending the matrix

1. Prefer a new minimal VPXTool-generated fixture for a new saved layout. Use an
   authorized fixture only when generated coverage cannot represent the case;
   keep proprietary tables, scripts, media, filenames and paths out of public
   reports and CI artifacts.
2. Record the fixture's saved format separately from the explicit player build
   and platform. Do not select or infer the player from the file version.
3. Use an isolated copy and the release executable. Add focused Rust or smoke
   tests for the exact operation, preserve the original fixture hash, and record
   executable SHA-256 identities and the tested source revision.
4. Mark each result executed, source-reviewed, incomplete or unsupported.
   Record manual player outcomes separately, with the exact candidate hash and
   authorized environment. Never promote source review or structural parsing
   into a gameplay claim.
5. Add a compatibility rule only after reviewing immutable upstream source and
   the original issue/fix. Give it a stable ID, exact build boundaries,
   confidence, existing prerequisites and manual guidance. Keep detector IDs
   empty until a detector is implemented and registered.

The public template and example repositories remain unchanged by this matrix
increment; their pinned Windows smoke is still a separate integration check.
