# Visual Pinball 10.9 — table files, VPZ packs and on-disk structures

vpx-mcp's own summary of the upstream file-format material. Sources: `VPZ File
Format.md`, `FileLayout.md`, `Mobile.md`, `Command Line.md`, `Changelog.txt`
(10.9.0) in
[upstream docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs).
The binary layout of the `.vpx` container itself is not described in the
upstream `docs/` folder; vpx-mcp reads and writes it through the vendored
VPXTool/VPin libraries (`vendor/vpxtool/UPSTREAM.md`).

## `.vpx`

- A `.vpx` file is an **OLE compound document** (structured storage) holding the
  table definition (game items, table properties, collections, materials, render
  probes) and its embedded assets (images, sounds, fonts, scripts) as streams.
- A `.vpx` is normally opened by VPX itself; a table's local `.vbs` and `.ini`
  overrides sit beside it (see [overview.md](overview.md)).
- 10.9 replaced the Windows OLE reader in every build with a heavily modified
  POLE implementation, made loading of broken or malicious files more robust,
  stores table texts as **UTF-8** (older files are read as Windows-1252), and
  saves through a temporary file so a failed save keeps the old table.
- Element and material names are matched case-insensitively in 10.9; image and
  sound names that differ only by case are reported when the table loads.
- A `.vbs` file with the table's name beside the `.vpx` overrides the embedded
  script; a `.ini` with the table's (or its folder's) name overrides settings.

## VPZ table pack (preliminary)

VPZ is an open, diffable alternative to the `.vpx` container: the table
definition and every asset in standard formats. Upstream marks the format as
**preliminary** — it may still change incompatibly.

- Two strictly equivalent forms: a **directory** (optionally named `*.vpz`) or a
  **`.vpz` file** (the same content as a zip). Written by the editor (save to
  `.vpz` or an existing folder) or with `-Convert <src> <dst>` in either
  direction (a folder target selects folder-pack mode). All text files are
  UTF-8.
- **Naming**: every named entity (scene node, collection, material, image,
  sound, font, mesh) is stored in a file named after its unique name, so names
  are normally not stored inside the files. When a name has to be sanitised for
  the filesystem (`/ \ : * ? " < > |`, control characters replaced by `_`,
  trailing dots/spaces stripped, empty → `_`) or made unique (`_2`, `_3`, …),
  the document carries a `name` property with the original name.
- **Layout**:

  ```
  manifest.json                pack identity and properties
  table.json                   the table definition
  script.vbs                   the VBS script
  parts/<name>.json            one file per scene node (part or part group)
  collections/<name>.json      collections
  materials/<name>.json        materials
  renderprobes/<name>.json     render probes
  images/<name>.<ext>          image in its imported format, untouched
  images/<name>.json           image properties sidecar
  sounds/<name>.<ext>  sounds/<name>.json
  fonts/<name>.<ext>   fonts/<name>.json
  meshes/<name>.glb            primitive mesh, glTF binary
  ```

- Every JSON document starts with a `"$type"` property (`"manifest"`,
  `"table"`, the part type such as `"bumper"`, `"flipper"`, `"primitive"`,
  `"surface"`, `"light"`, `"partgroup"`, or `"collection"`, `"material"`,
  `"renderprobe"`, `"image"`, `"sound"`, `"font"`). Properties are serialised in
  a canonical order so a file only changes when its content does.
- `manifest.json`: `$type` `"manifest"`, `file_format` `"vpinball-pack"` (a pack
  may be partial), `file_version` 1, `name`, `author`, `version`, `description`,
  `save_date`.
- `table.json`: the persisted table properties (dimensions, physics, rendering,
  view layouts, …), the table information fields (`table_name`, `author`,
  `table_version`, `release_date`, `author_email`, `web_site`, `blurb`,
  `description`, `rules`, `date_saved`, `save_rev`), `custom_tags`, the ordered
  name lists `parts`, `collections`, `materials`, `renderprobes` (editor order /
  z-order; files present but unlisted are still loaded), the three view layouts
  `desktop_view`, `cabinet_view`, `fullsinglescreen_view` (`mode`, `rotation`,
  `inclination`, `layback`, `fov`, `view_x/y/z`, `scale_x/y/z`,
  `horizontal_ofs`, `vertical_ofs`, `window_top_z_ofs`, `window_bot_z_ofs`),
  `is_fullsinglescreen_view_enabled` and `vbs_script` (the `script.vbs` file).
- Part files reference other nodes and assets by unique name; a primitive names
  its image and a `mesh` property pointing at `meshes/<name>.glb`. Part groups
  store `reference_space` (0 = inherit, 1 = playfield, 2 = room; the legacy
  `space_reference` field uses older numbering and is read for compatibility).
- Asset sidecars: images (`import_path`, `width`, `height`, `alpha_test` 0–255
  or negative when disabled, `opaque`, optional `link` for legacy binary
  sharing); sounds (`import_path`, `output_target` `playfield`/`backglass`,
  `volume_offset`, `left_right_offset` −100…+100, `rear_front_offset`
  −100…+100); fonts (`import_path`).
- Meshes are glTF binary (`.glb`) in **metres**, +Y up and the player side
  toward +Z (Blender's glTF defaults); mesh animation frames are morph targets.
- A **partial pack** (assets and/or scene nodes without `table.json`) is valid;
  the editor's part export writes one.

## Other on-disk structures

- `cache/<table>/` — compressed textures, `used_textures.xml` and the
  `last_played` stamp; VPX removes stale cache folders and rebuilds them on
  demand (Frontend `TextureCacheLimit`, `CacheDiscardStale`).
- `user/VPReg.ini` — values saved by `SaveValue`; a legacy `VPReg.stg` is still
  read.
- `medias/(Type) name.ext` — frontend media slots (see [overview.md](overview.md)).
- `<name>.info` — frontend metadata plus the play statistics VPX updates.
- `.directb2s` backglass, `altsound/`, `pupvideos/`, `serum/`, `vni/`,
  `pinmame/…` — companion folders per component (see [overview.md](overview.md)).
- `.vpxz` — mobile bundle: a zip of a table folder, renamed; archives can be
  extracted in the mobile web file manager.