# Vendored VPXTool

This is a modified copy of [Francis DB and contributors’ VPXTool 0.40.6](https://github.com/francisdb/vpxtool/tree/9718210dfa1af799f3f9a1e633b13fa99775f32d). The copy incorporates the VPX 10.9 changes from [ajbergh/vpxtool-new](https://github.com/ajbergh/vpxtool-new) and integration changes from VPX MCP. The upstream base revision is recorded in `UPSTREAM.json`. The vendored source digest and engine revision identify the copy used in a release.

The upstream revision's [LICENSE](https://github.com/francisdb/vpxtool/blob/9718210dfa1af799f3f9a1e633b13fa99775f32d/LICENSE) contains Apache-2.0. Its Cargo manifest declares MIT. This copy preserves the upstream license text, declares Apache-2.0 in its own manifest, and includes the license in binary packages. The VPX MCP application has its own MIT license.

Changes relative to the upstream base

- `Cargo.toml` links the library into VPX MCP, obtains the displayed version from the package, and resolves VPin 0.43.1 instead of the upstream 0.42 series.
- `build.rs` fingerprints the vendored build inputs.
- `src/cli.rs` accepts explicit arguments for isolated backend calls, keeps wildcard handling in the public CLI, reports missing subcommands through Clap, and returns a failing status when verification fails in either output format. Help text documents the fork's VPX 10.9 target.
- `src/config.rs` looks for the VPX 10.9 preferences directory.
- `src/fixprint.rs` accepts a function or closure to support both entry points.
- Jiff supplies local save dates, UTC play-log times, and table index timestamps in the existing formats.
- `src/indexer.rs` has comment and formatting changes. `src/optimize.rs` documents VPX 10.9 playback considerations.
- `src/gamedata_resilience.rs` (new) reads tables whose `GameStg/GameData` `CODE` record understates its string by one to three bytes: the declared length is extended over the residual bytes on a temporary copy, the anomaly is reported as `gamedata.code-length-residual`, and the MAC is compared with the residual counted and with it removed. `cfb` is added as a dependency for the stream read and repair. Read-only commands (`extractvbs`, `script show`, `gamedata show`, `ls`, the `… list` commands, `verify`, `audit`, `extract`, `table diff`, `info show`, `script diff`, `romname`) use it.
- `src/controller.rs` (new) detects the controller a script talks to from its text alone (`VPMU.Controller`, `Spike2VPX.Controller`, `UnSpike.Controller`, `VPinMAME.Controller`, `spike2.vbs`, `PadSpike2`, `LoadVPM`) for `romname --json` and `indexer::rom_info_from_vpx`.
- `romname` reports the `cGameName` constant for any controller instead of only for a VPinMAME-requiring script, and gains `--json`.
- `verify` prints one verdict line, `[verify] <path> ok mac=valid|absent|invalid`, reports `mac_basis` and any `warnings` in `--json`, and exits `0` valid, `3` findings, `4` unreadable.
- `extract`, `assemble`, `convert`, `export vpxz` and `info extract` (new `--force`) no longer prompt without a terminal: they fail with the flag that answers the prompt. `extract` exits `2` with `output directory exists; pass --force to overwrite`.
- `path_exists` and the read paths retry a file another process holds open three times, 200 ms apart, then report `cannot open <path>: file is in use by another process (Visual Pinball or another VPXTool command running?)` with exit `2` (`io::ErrorKind::WouldBlock`, mapped in `fixprint::safe_main`).
- The `extractvbs` and `importvbs` help text names the lock hazard, and `importvbs` warns that it writes without a backup or reviewed plan. `importvbs` and `script import` read the script back from the table after writing and print its byte count and SHA-256 alongside `IMPORTED <path>`; `importvbs --dry-run` writes nothing and reports the byte count and SHA-256 of the script that would be imported.
- `src/script_sidecar.rs` (new) detects a `<table>.vbs` sidecar beside a table, its size and bounded SHA-256. `verify --json` reports it as `sidecar_script` and text output warns on stderr with `VPX_SIDECAR_SCRIPT_WARNING`; `importvbs` prints the same warning when the sidecar remains beside the table after an import.
- `extract` warns on stderr with the resolved next-to-table directory and mentions `-o/--output-dir` when no output directory is given. `ls` and `extract` help (and `docs/CLI_REFERENCE.md`) explain that `ls` lists the container layout rather than a dump of the extracted contents.
