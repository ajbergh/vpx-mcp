# Changelog

## 0.1.0-beta.1 — first public beta (unreleased until GitHub publication)

- 127 MCP tools (120 read-only, seven write-capable; write paths remain independently gated).
- Native inspection, static dependency/script diagnostics, table consistency audit and semantic comparisons.
- 147 numeric, 31 typed and 35 object reference fields; seven global numeric fields.
- Creation of 16 object types, control-point authoring, embedded media, legacy/modern materials and collections.
- Reviewed copy and source writes, retained backups, recovery, independent batches and 23 single-stage dependent sequence operation kinds.
- Versioned table-project workflow, scoped editor-save review, portable change sets and conservative common-base contribution merges.
- Static OBJ and restricted embedded glTF/GLB mesh import, inspection, export and optimization previews.
- Explicit-reference planar group alignment, static asset duplicate/orphan candidates, timer event candidates, and metadata-gated screenshot comparisons.
- Read-only Codex/VS Code setup preview and an in-repository table-project starter; no persistent client settings or table assets are changed.
- Windows x64 release packaging; Linux/macOS CI and packaged smoke remain disabled. VPXTool is separately installed.
- SHA-256 checksums, license inventory and dependency SBOM included in release packaging.

Limitations: trusted local inputs only; source writes experimental; no runtime script execution, gameplay certification, arbitrary deletion/reindexing, or cascading rename. Dynamic references may be missed by static audits; exact screenshot pixels do not establish perceptual equivalence. Generated fixtures validate supported layouts, not arbitrary real-world tables. See docs/CAPABILITIES.md and SECURITY.md.
