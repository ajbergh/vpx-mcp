# Project configuration and safe tree assembly

## `.vpx-mcp.toml`

`vpx-mcp` discovers a project-level `.vpx-mcp.toml` upward from an explicitly
supplied config file, table file, project directory or ordinary directory (or
from the current working directory), bounded to 32 ancestor levels. Discovery
never modifies the file, and symlinked config files are refused.

Create a starter file in an existing directory with:

```text
vpx-mcp --init-project [--root <dir>] [--json]
```

The command refuses to clobber an existing file, directory, symlink or reparse
point. The starter keeps every write gate disabled.

Example configuration:

```toml
tables_root = "tables"
projects_root = "projects"
assets_root = "assets"
output_root = "out"
tool_profiles = "inspect,project" # or ["inspect", "project"]

[write_gates]
mcp_writes = false
source_writes = false
project_writes = false
copy_writes = false
```

Relative roots resolve from the directory containing `.vpx-mcp.toml`. The
corresponding environment variables (`VPX_TABLES_ROOT`, `VPX_PROJECTS_ROOT`,
`VPX_ASSETS_ROOT`, `VPX_OUTPUT_ROOT`, `VPX_TOOL_PROFILES`,
`VPX_ENABLE_MCP_WRITES`, `VPX_ENABLE_SOURCE_WRITES`,
`VPX_ENABLE_PROJECT_WRITES`, `VPX_ENABLE_WRITES`) always take precedence when
set. `--doctor` and `--capabilities` report the discovered config and effective
roots, tool profiles and configured write-gate booleans. This build reports
those values for planning only: active write gates remain enforced by the
`VPX_ENABLE_*` environment variables, so a config file cannot enable writes or
weaken existing gates. `--doctor` redacts paths unless `--show-paths` is given.

## Safe extracted-tree assembly

```text
vpx-mcp --assemble-tree <tree> <out.vpx> [--force] [--backup]
       [--verify-roundtrip [--original <table.vpx>]] [--allow-warnings] [--json]
```

The command:

1. validates the extracted tree with `assemble_validation` (errors and
   truncated findings always block; warning/info findings block unless
   `--allow-warnings` is passed);
2. refuses to overwrite an existing output unless `--force`;
3. assembles with the embedded VPXTool in a fresh private staging directory;
4. verifies the candidate MAC and structured table fields;
5. optionally compares stream equivalence with the original table
   (`--original`, or the existing destination when `--force` replaces it) and
   refuses publication on unexplained drift;
6. optionally keeps a labelled copy of an existing destination under
   `labelled-backups/` when `--backup` is passed; and
7. publishes atomically.

The source table and extracted tree are never modified. Exit codes are `0`
success, `2` invalid input/refused overwrite, `3` validation or round-trip
findings, and `4` execution or output error. `--json` prints the structured
report including `exit_code`.
