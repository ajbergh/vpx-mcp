# PhotoCraft recipe examples

`playfield-preview.json` derives a 953 × 1976 preview from a master playfield
photograph that stays below the read root. The recipe never writes there.

Run it with `photocraft-cli` installed (see `docs/DEVELOPMENT.md`, "PhotoCraft
recipes"):

```powershell
$env:VPX_PHOTOCRAFT_EXE = "$env:USERPROFILE\.local\bin\photocraft-cli.exe"
./target/release/vpx-mcp.exe --photocraft-recipe `
  --request examples/photocraft/playfield-preview.json `
  --read-root D:\art\playfield-masters `
  --out-root $env:TEMP\art\playfield-preview-1
```

The run directory receives `recipe.json` (the request that was executed),
`photocraft.log` (the engine's stderr) and `receipt.json`; the derived image is
written by PhotoCraft as `playfield-preview.png` in the same directory.

The step ids are PhotoCraft engine commands. `command_list` on the installed
engine lists them (0.24.6 knows 961, including `image.crop`,
`image.perspectiveCrop`, `image.imageSize`, `image.imageRotation.*`,
`image.adjustments.*`, `filter.noise.*`, `filter.sharpen.*`). A recipe whose
step id the engine does not know, or cannot run on the open document, is blocked
before anything executes.
