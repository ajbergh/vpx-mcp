# Visual Pinball table project template

Start a table repository from this directory. Replace the manifest's project name and target version, place only authorized table source files under `src/table/`, and review the root-level `.gitignore` before adding any private assets.

## Requirements

- Python 3.11 or newer for manifest validation.
- VPXTool 0.40.6 for assembly.
- A locally authorized source table or extracted source tree. This template does not include table content.

Run the local checks:

```powershell
python scripts\validate_manifest.py
python scripts\build.py --vpxtool 'D:\VPinballX-10.9.0\vpxtool.exe'
```

The build command validates the pinned VPXTool version, refuses an existing output, assembles a new candidate and verifies that candidate. It does not execute table scripts or modify the source tree. For a full private extraction/round-trip workflow, configure VPX MCP's separate project root and use its project tools.

Do not commit ROMs, NVRAM, private client settings, restricted table binaries or assets without redistribution permission. Record manual gameplay checks separately; a successful build is not gameplay certification.

## Contribution workflow

Use the pull request template and issue forms under `.github/`. Replace the commented CODEOWNERS example with authorized GitHub usernames or teams before enabling required reviews. Keep build outputs and local settings out of source control.
