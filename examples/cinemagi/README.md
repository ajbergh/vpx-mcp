# CinemaGI lighting plan examples

`strip-lighting.json` is a typed lighting plan for a baked-light table: four
lamp binds (a white insert, a live RGB insert, a warm white GI string and a
flasher), two part layers (one static, one a mover shell gated by `Toy`), an air
sheet, a lens, two table lights, the manual's lamp table with one unbound
cabinet lamp and the exception that answers it. `host-hooks.vbs` is the matching
host-side skeleton: `GcLevel`, the `GcInit`/`GcFrame`/`GcInput`/`GcApply` calls
and the empty `GcFollow`/`GcBindAll` that the generated block replaces. The
lamp numbers, object names and manual rows are invented to match the guide's own
host example; replace them with the table's own.

Generate the block and lint the host script (see `docs/DEVELOPMENT.md`,
"CinemaGI lighting plans"):

```powershell
./target/release/vpx-mcp.exe --cinemagi-plan `
  --request examples/cinemagi/strip-lighting.json `
  --host-script examples/cinemagi/host-hooks.vbs `
  --out D:\art\strip-bind-all.vbs
```

The report on stdout carries the generated `Sub GcBindAll()` block, its sha256
and every issue; `--out` writes the same bytes to a new file and never replaces
one. Paste the block as `GcBindAll` in the table script and paste the guide's
`CinemaGI.vbs` runtime after it.

The plan renders nothing. The per-lamp Cycles and LuxCore bakes, the VLM
import, the layers and the in-VPX looks (log `0 bad lines`, all off, all on, one
lamp at a time) stay manual: they need Blender, an RTX card and the table's own
media. See `docs/CINEMAGI.md` for the method these checks come from.
