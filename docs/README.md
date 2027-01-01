# VPX MCP documentation

The public tool schemas exposed by MCP and the Rust implementation are
authoritative when details change. The working tree is the `0.3.0-beta.2`
public beta candidate; see the [beta release notes](BETA_RELEASE_NOTES.md) and
the [changelog](../CHANGELOG.md) for what changed.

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
| Run or track headless simulation (`vpinball -HeadlessSim`) | [Headless simulation roadmap](HEADLESS_SIM_ROADMAP.md) · [MCP runbook](HEADLESS_SIM_RUNBOOK.md) — Phases 1–3 implemented: CLI runner, headless receipt validation and gated MCP runtime tools (registries absent unless both `VPX_ENABLE_RUNTIME_MCP=1` and `VPX_ENABLE_HEADLESS_SIM=1`; manual real-engine test open) |
| Add PhotoCraft, Blender or an editor MCP beside VPX MCP | [Companion MCPs and tools](COMPANION_MCPS.md) |
| Look up how Visual Pinball 10.9 works | [Visual Pinball 10.9 reference](vpinball/README.md) · [CinemaGI baked light](CINEMAGI.md) |
| Scan compatibility or compare player evidence | [Compatibility engineering](COMPATIBILITY.md) · [Compatibility matrix](COMPATIBILITY_MATRIX.md) |

## Releases and project

| I want to… | Read |
| --- | --- |
| Install the beta binary | [Beta install](BETA_INSTALL.md) |
| See what changed in this beta | [Beta release notes](BETA_RELEASE_NOTES.md) |
| Review the full version history | [Changelog](../CHANGELOG.md) |
| Read the trust boundaries and security policy | [Security policy](../SECURITY.md) |
| Return to the project overview | [Project README](../README.md) |
| Browse client configuration examples | [Client examples](../examples/) |

All examples assume local trusted VPX copies, not production tables. The server
never runs the game or embedded script.
