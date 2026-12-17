# Changelog

## 0.1.0-beta.1 — first public beta (unreleased until GitHub publication)

- 103 MCP tools (100 read-only, three explicitly opt-in write tools).
- Native inspection, static dependency/script diagnostics, table consistency audit and semantic comparisons.
- 147 numeric, 31 typed and 35 object reference fields; seven global numeric fields.
- Creation of 16 object types, control-point authoring, embedded media, legacy/modern materials and collections.
- Reviewed copy and source writes, retained backups, recovery, independent batches and 23 single-stage dependent sequence operation kinds.
- Static OBJ and restricted embedded glTF/GLB mesh import, inspection, export and optimization previews.
- Windows x64, Linux x64, macOS ARM64 and Intel archive targets; separately installed pinned VPXTool.
- SHA-256 checksums, license inventory and dependency SBOM included in release packaging.

Limitations: trusted local inputs only; source writes experimental; no runtime script execution, gameplay certification, arbitrary deletion/reindexing, or cascading rename. Generated fixtures validate supported layouts, not arbitrary real-world tables. See docs/CAPABILITIES.md and SECURITY.md.
