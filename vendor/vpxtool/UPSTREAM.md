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
