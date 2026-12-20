# VPX MCP documentation

This documentation describes the current implementation on main, including the compatibility rules and tested evidence merged in [PR #14](https://github.com/ajbergh/vpx-mcp/pull/14). The public tool schemas exposed by MCP and the Rust implementation are authoritative when details change. See the [roadmap](ROADMAP.md) for outstanding release and compatibility evidence.

## Choose your workflow

| I want to… | Read |
| --- | --- |
| Install and connect my AI client | [Getting started](GETTING_STARTED.md) |
| Explore a table without changing it | [How-to: inspect and diagnose](HOW_TO.md#1-inspect-and-diagnose-a-table) |
| Tune physics, geometry or rendering | [How-to guide](HOW_TO.md) |
| Build a new table subsystem | [How-to: dependency-aware authoring](HOW_TO.md#8-build-a-subsystem-in-one-reviewed-sequence) |
| Import or export 3D models | [How-to: primitive meshes](HOW_TO.md#7-import-inspect-and-export-primitive-meshes) |
| Save a separate edited copy or enable source editing | [Reviewed writes and recovery](WRITES_AND_RECOVERY.md) |
| Check exact field and format support | [Capabilities](CAPABILITIES.md) |
| Find an MCP tool by name | [Tool reference](TOOL_REFERENCE.md) |
| Develop, test or contribute | [Development](DEVELOPMENT.md) |
| Review the post-PR 18 gaps and preview sequence | [Community pipeline](COMMUNITY_PIPELINE.md) |
| Start a scoped implementation PR in Codex | [Per-PR prompts](COMMUNITY_PIPELINE_PROMPTS.md) |
| Plan table repository automation | [GitHub pipeline](GITHUB_PIPELINE.md) |
| Review the VPXCompat adaptation and rule design | [Compatibility engineering](COMPATIBILITY.md) |
| Pick the next detector, fixture or integration task | [VPXCompat refactor tracker](VPXCOMPAT_REFACTOR.md) |
| Review project and authoring architecture | [Table engineering](TABLE_ENGINEERING.md) |
| See what is next | [Roadmap](ROADMAP.md) |

Read the [security policy](../SECURITY.md) before enabling writes. All examples assume local trusted VPX copies, not production tables. The server never runs the game or embedded script.

[Project README](../README.md) · [Client examples](../examples/) · [Contributing](../CONTRIBUTING.md)
