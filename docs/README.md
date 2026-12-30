# VPX MCP documentation

The public tool schemas exposed by MCP and the Rust implementation are
authoritative when details change. The working tree is the `0.3.0-beta.1`
public beta candidate; `0.2.0-beta.1` is the previously published prerelease (see
[Releasing](RELEASING.md) and the [beta release notes](BETA_RELEASE_NOTES.md)).
The [roadmap](ROADMAP.md) records the post-PR #36 assessment and remaining
release evidence; the
[from-scratch progress record](VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md) tracks
the latest builder work.

## Start here

| I want to… | Read |
| --- | --- |
| Take a guided first session | [Tutorial](TUTORIAL.md) |
| Install and connect my AI client | [Getting started](GETTING_STARTED.md) |
| Check platform, toolchain and companion requirements | [Requirements](REQUIREMENTS.md) |
| See what the server can do for me (with prompts) | [What can I do with VPX MCP?](WHAT_CAN_I_DO.md) |
| Have a quick question answered | [FAQ](FAQ.md) |
| Fix a problem | [Troubleshooting](TROUBLESHOOTING.md) |
| Look up a term | [Glossary](GLOSSARY.md) |

## Use the server

| I want to… | Read |
| --- | --- |
| Explore a table without changing it | [How-to: inspect and diagnose](HOW_TO.md#1-inspect-and-diagnose-a-table) |
| Tune physics, geometry or rendering | [How-to guide](HOW_TO.md) |
| Convert a table to another emulated system (VPMU / Spike 3) | [How-to: conversion](HOW_TO.md#11-convert-a-table-to-another-emulated-system) · [Conversion workflow changes](VPMU_CONVERSION_WORKFLOW.md) |
| Build a new table subsystem | [How-to: dependency-aware authoring](HOW_TO.md#8-build-a-subsystem-in-one-reviewed-sequence) |
| Import or export 3D models | [How-to: primitive meshes](HOW_TO.md#7-import-inspect-and-export-primitive-meshes) |
| Save a separate edited copy or enable source editing | [Reviewed writes and recovery](WRITES_AND_RECOVERY.md) |
| Check exact field and format support | [Capabilities](CAPABILITIES.md) |
| Find an MCP tool by name | [Tool reference](TOOL_REFERENCE.md) |
| Lint a script for Windows VBScript traps | [Script lint](SCRIPT_LINT.md) |
| Audit table conventions (timers, layers, flasher names) | [Table conventions](TABLE_CONVENTIONS.md) |
| Look up a command-line flag or environment variable | [CLI and environment reference](CLI_REFERENCE.md) |
| Add PhotoCraft, Blender or an editor MCP beside VPX MCP | [Companion MCPs and tools](COMPANION_MCPS.md) |
| Look up how Visual Pinball 10.9 works | [Visual Pinball 10.9 reference](vpinball/README.md) · [CinemaGI baked light](CINEMAGI.md) |
| Scan compatibility or compare player evidence | [Compatibility engineering](COMPATIBILITY.md) · [Compatibility matrix](COMPATIBILITY_MATRIX.md) |
| Plan table repository automation | [GitHub pipeline](GITHUB_PIPELINE.md) |

## Build, release and contribute

| I want to… | Read |
| --- | --- |
| Develop, test or contribute | [Development](DEVELOPMENT.md) · [Contributing](../CONTRIBUTING.md) |
| Cut or publish a beta release | [Releasing](RELEASING.md) · [Beta release notes](BETA_RELEASE_NOTES.md) · [Changelog](../CHANGELOG.md) |
| Install the beta binary | [Beta install](BETA_INSTALL.md) |
| Review project and authoring architecture | [Table engineering](TABLE_ENGINEERING.md) |
| Build from VPW Basic or a blank table | [From-scratch roadmap](VPX-FROM-SCRATCH-2026-12-24.md) · [Progress record](VPX-FROM-SCRATCH-PROGRESS-2026-12-25.md) · [Codex prompts](VPX-FROM-SCRATCH-2026-12-24-CODEX.md) |
| Build a table autonomously from a manual | [Autonomous build review](AUTONOMOUS_BUILD_REVIEW.md) · [Autonomous build roadmap](AUTONOMOUS_BUILD_ROADMAP.md) · [Roadmap status](ROADMAP-STATUS.md) |
| Start a release candidate phase | [Codex prompts](ROADMAP_PROMPTS.md) |
| See what is next | [Roadmap](ROADMAP.md) |

## History and archives

| I want to… | Read |
| --- | --- |
| Review the prior RC cycle | [Archived roadmap](ROADMAP-PR24-36.md) · [Archived prompts](ROADMAP_PROMPTS-PR24-36.md) |
| Look up earlier engineering evidence | [Roadmap archive through PR #23](ROADMAP-PR1-23.md) |
| Review the post-PR 18 gaps and preview sequence | [Community pipeline](COMMUNITY_PIPELINE.md) |
| Look up earlier public preview prompts | [Per-PR prompts](COMMUNITY_PIPELINE_PROMPTS.md) |
| Review the VPXCompat adaptation and rule design | [Compatibility engineering](COMPATIBILITY.md) |
| Pick the next detector, fixture or integration task | [VPXCompat refactor tracker](VPXCOMPAT_REFACTOR.md) |

Read the [security policy](../SECURITY.md) before enabling writes. All examples
assume local trusted VPX copies, not production tables. The server never runs
the game or embedded script.

[Project README](../README.md) · [Client examples](../examples/) · [Contributing](../CONTRIBUTING.md)
