# Release checklist — v0.3.0-beta.1

This is a public developer prerelease, not a stable release. Do not publish solely because ordinary CI is green.

## Gates

| Gate | Evidence |
| --- | --- |
| Exact source | Merged main SHA, matching Cargo.toml/Cargo.lock/MCP version; no unreviewed changes |
| Standard CI | Locked Rust tests, release build and MCP smoke on Windows only; Linux/macOS runners are temporarily disabled |
| Release validation | Native x64 Windows package, verified archive extraction, engine version, embedded VPXTool source identity and full packaged MCP smoke |
| Dependencies | cargo-audit warnings/errors gate, cargo-about accepted license/notice report, CycloneDX resolved Cargo graph inventory |
| Benchmarks | Run both generated opt-in workloads manually with logical-state equality; report timing only for the measured host |
| Real-table acceptance | At least three trusted, licensed/user-owned fixtures; run inspection and copy-only regressions, record sanitized evidence privately, no unexplained failures |
| Documentation | Beta guide, known limitations, security, changelog and issue templates reviewed |
| Publication | Explicit maintainer approval; exact validated main SHA; no tag or asset overwrite; prerelease only |

Controlled VPX runtime testing is an outstanding separate acceptance gate for stronger compatibility claims, not a requirement to label this beta as gameplay-certified (it is not certified). See [runtime protocol](RUNTIME_VALIDATION.md). Do not run unknown scripts.

## Version bump

The version lives in `Cargo.toml`; the MCP server reports it from `CARGO_PKG_VERSION`
(no second copy in the source). A bump updates `Cargo.toml` and `Cargo.lock`, the
`VERSION` environment value in `.github/workflows/release.yml`, the heading of
this checklist, the archive names and tool count in
[BETA_INSTALL.md](../docs/BETA_INSTALL.md), [BETA_RELEASE_NOTES.md](../docs/BETA_RELEASE_NOTES.md),
the public-beta paragraph of the README and adds the `CHANGELOG.md` section.
`tests/test_release_package.py` fails when any of those disagree, and
`tests/smoke.py` checks the handshake's `serverInfo.version` against
`Cargo.toml`. `scripts/release_package.py` accepts only explicit `0.x.y-beta.n`
prerelease versions.

Keep the changelog honest about skipped versions: a version that merged but was
never tagged or published stays recorded as superseded inside the section that
actually shipped (for example `0.1.0-beta.2`, superseded by `0.2.0-beta.1`), and
a published beta's heading records its release date. The currently published
prerelease stays named in [BETA_INSTALL.md](../docs/BETA_INSTALL.md) and the README
until the new tag exists.

## CI workflow

The Beta release validation workflow runs on pushes to release branches; standard PR CI also lints workflow definitions. No branch push or PR can publish a release. On merged main, open Actions → Beta release validation → Run workflow with publish unchecked to validate without publishing.

After the real-table gate and checklist are actually reviewed, dispatch on main with both publish and acceptance_reviewed checked. The workflow rebuilds and tests the Windows package, audits dependencies, generates the license notice and SBOM, validates the checksum, and publishes the prerelease only when all jobs pass. Linux and macOS runners and packages are temporarily disabled; run the benchmarks manually as documented in [Development](DEVELOPMENT.md) before making performance claims. The workflow refuses existing release/tag names. If a prior attempt left a tag or release, investigate rather than silently overwrite.

CLI equivalent (requires authenticated GitHub CLI with workflow access):

```sh
gh workflow run release.yml --ref main -f publish=false -f acceptance_reviewed=false
# Only after documented acceptance:
gh workflow run release.yml --ref main -f publish=true -f acceptance_reviewed=true
```

The aggregate SHA256SUMS.txt and Windows archive are uploaded together. The archive contains VPX MCP's MIT license, the vendored VPXTool license and attribution, the generated third-party license report, the CycloneDX SBOM, `BUILD.json`, docs and examples. The SBOM inventories the resolved Cargo graph, including build and test dependencies. Check the published release target and compare uploaded hashes.

The Windows package embeds the [vendored VPXTool 0.40.6 build](../vendor/vpxtool/UPSTREAM.md). Packaging checks the vendored checkout and the executable's source identity against the selected Git revision. `BUILD.json` records the upstream base revision, the vendored source digest and the packaged binary digest. Smoke tests run the extracted executable. Packages are unsigned.

## Real-table local acceptance

Follow [Development](DEVELOPMENT.md) for the exact inspection and copy-regression commands. Use three distinct fixtures, with an unmodified baseline and SHA-256 evidence. The harnesses use temporary copies and do not upload files. Keep private reports out of Git. Document any partial scan or unsupported edit; do not count it as a pass.

## Table releases (separate from engine releases)

Table repositories adopt [`.github/workflows/vpx-table-release.yml`](../.github/workflows/vpx-table-release.yml) by full 40-character commit SHA; the engine beta workflow (`.github/workflows/release.yml`) stays completely separate. Table release validation defaults to `publish: false` (dry-run, `contents: read`), verifies merged commit ancestry and tag uniqueness, checks `rights`, `credits`, `dependencies`, `manual_evidence`, and `known_limitations`, builds cleanly with pinned P1 tools, packages only allowlisted files + `SHA256SUMS.txt` into a verifiable zip matching [`table-release-v1.schema.json`](../schemas/table-release-v1.schema.json), and refuses publication unless external `VPX_TABLE_RELEASE_POLICY=allow` and exact `VPX_TABLE_RELEASE_APPROVAL` match the artifact (or explicitly authorized `approved_extracted_tree_sha256` equivalence).

For recovery and rollback: clean up failed dry-run staging directories before retrying, never force-push or reuse a published tag/release, and remediate defective published releases by reverting on the protected default branch, revalidating, and publishing a new patch version tag (`v<next>`).

## Bundle v7 rollout and rollback

Bundle v7 pins merged workflow/release revision `76dcc716c06951ccfb3a8f4257b516408d451134` while retaining engine `7b249ac29f19bceaa6b837e3fab4f1b8d9f0a2d8` and embedded VPXTool 0.40.6. Its rollout notes, merged heads, example CI run [52226268193](https://github.com/ajbergh/vpx-example-table/actions/runs/52226268193), and release links are recorded in [ROADMAP.md](ROADMAP.md#phase-3-implementation-evidence--downstream-promotion-merged). The bundle releases are:

- [`vpx-mcp` bundle-v7](https://github.com/ajbergh/vpx-mcp/releases/tag/bundle-v7) — tag at `2752549ceef27b53141492b2d807fa7442047d8b`
- [`vpx-table-template` bundle-v7](https://github.com/ajbergh/vpx-table-template/releases/tag/bundle-v7) — tag at `e04afea53f795879e1d3e077ab2eae670740939f`
- [`vpx-example-table` bundle-v7](https://github.com/ajbergh/vpx-example-table/releases/tag/bundle-v7) — tag at `59795253e8cf241b25d7f134a5b280c54f203676`

The rollback target is bundle v6 at `ddba48a059b09336c5a588f29fffa92f0684d6bc`. Roll back through reviewed commits restoring both workflow callers and `scripts/trusted-pipeline.json` pins across the consumers; re-run generated checks and applicable project validation, and never overwrite or reuse tags/releases.

## Post-publication

Confirm the release is marked prerelease, the tag resolves to the tested main commit and every download matches the published checksum. Test first-run installation from each archive, review issue reports and keep major features frozen until beta feedback is triaged. Never claim successful performance or real-table results until they have been obtained.
