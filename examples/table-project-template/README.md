# Visual Pinball table project template

Start a table repository from this directory. Replace the manifest's project name and target version and review the root-level `.gitignore` before adding private assets. Keep `src/table/` absent until the first extraction, or add an already extracted and authorized source tree.

## Requirements

- Python 3.11 or newer for manifest validation.
- A `vpx-mcp` executable with embedded VPXTool 0.40.6 for assembly.
- A locally authorized source table or extracted source tree. This template does not include table content.

Run the local checks:

```powershell
python scripts\validate_manifest.py
python scripts\build.py --server 'C:\Tools\vpx-mcp.exe'
```

Manifest validation works on the initialized starter before source exists. The build command requires extracted source and publishes a candidate after verification. A failed build leaves the output path available for a retry. Use `vpx_project_extract`, `vpx_project_assemble` and `vpx_project_check` under a separate MCP project root to obtain source-bound MCP provenance. Use a fresh build destination when switching producers. See the [build and deployment guide](../../docs/HOW_TO.md#check-build-and-deployment-evidence).

Do not commit ROMs, NVRAM, private client settings, restricted table binaries or assets without redistribution permission. Record manual gameplay checks separately; a successful build is not gameplay certification.

## Contribution workflow

Use the pull request template and issue forms under `.github/`. Replace the commented CODEOWNERS example with authorized GitHub usernames or teams before enabling required reviews. Keep build outputs and local settings out of source control.
