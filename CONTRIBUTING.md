# Contributing to VPX MCP

Thanks for helping improve independent, general-purpose Visual Pinball tooling. Start with the [project README](README.md), [development guide](docs/DEVELOPMENT.md) and [current roadmap](docs/ROADMAP.md).

Create a focused branch and pull request. Use generated minimal VPX fixtures or assets with explicit redistribution rights. Never commit proprietary VPX tables, ROMs, extracted assets, transaction/backup records or private reports.

Before submitting, run locked Rust tests, a release build and the release MCP smoke test with the pinned upstream VPXTool. See [development and testing](docs/DEVELOPMENT.md) for exact commands. Report the tested revision/platforms, failures or skipped tests, and limitations. Keep formatting changes focused.

New tools need typed requests, bounded results, rooted paths and tests. Mutations require explicit supported layouts, deterministic reviewed plans, exact preservation evidence and approval/backup integration. Never add arbitrary shell commands or automatic script execution. See the [security policy](SECURITY.md).

Update user docs, the tool inventory/field allowlists and the active roadmap for capability changes. The [documentation index](docs/README.md) lists every guide by task; update it, the [tool reference](docs/TOOL_REFERENCE.md), the [CLI and environment reference](docs/CLI_REFERENCE.md) and the tool counts in README/CAPABILITIES together when a tool or command changes, and run `python scripts/tool_inventory.py` to confirm. Preserve historical engineering detail without treating obsolete status notes as current instructions.
