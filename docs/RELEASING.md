# Release checklist — v0.1.0-beta.1

This is a public developer prerelease, not a stable release. Do not publish solely because ordinary CI is green.

## Gates

| Gate | Evidence |
| --- | --- |
| Exact source | Merged main SHA, matching Cargo.toml/Cargo.lock/MCP version; no unreviewed changes |
| Standard CI | Locked Rust tests, release build and MCP smoke on Windows only; Linux/macOS runners are temporarily disabled |
| Release validation | Native x64 Windows package; archive extraction, executable version and full packaged MCP smoke |
| Dependencies | cargo-audit warnings/errors gate, cargo-about accepted license/notice report, CycloneDX resolved Cargo graph inventory |
| Benchmarks | Run both generated opt-in workloads manually with logical-state equality; report timing only for the measured host |
| Real-table acceptance | At least three trusted, licensed/user-owned fixtures; run inspection and copy-only regressions, record sanitized evidence privately, no unexplained failures |
| Documentation | Beta guide, known limitations, security, changelog and issue templates reviewed |
| Publication | Explicit maintainer approval; exact validated main SHA; no tag or asset overwrite; prerelease only |

Controlled VPX runtime testing is an outstanding separate acceptance gate for stronger compatibility claims, not a requirement to label this beta as gameplay-certified (it is not certified). See [runtime protocol](RUNTIME_VALIDATION.md). Do not run unknown scripts.

## CI workflow

The Beta release validation workflow runs on pushes to release branches; standard PR CI also lints workflow definitions. No branch push or PR can publish a release. On merged main, open Actions → Beta release validation → Run workflow with publish unchecked to validate without publishing.

After the real-table gate and checklist are actually reviewed, dispatch on main with both publish and acceptance_reviewed checked. The workflow rebuilds and tests the Windows package, audits dependencies, generates the license notice and SBOM, validates the checksum, and publishes the prerelease only when all jobs pass. Linux and macOS runners and packages are temporarily disabled; run the benchmarks manually as documented in [Development](DEVELOPMENT.md) before making performance claims. The workflow refuses existing release/tag names. If a prior attempt left a tag or release, investigate rather than silently overwrite.

CLI equivalent (requires authenticated GitHub CLI with workflow access):

```sh
gh workflow run release.yml --ref main -f publish=false -f acceptance_reviewed=false
# Only after documented acceptance:
gh workflow run release.yml --ref main -f publish=true -f acceptance_reviewed=true
```

The aggregate SHA256SUMS.txt and Windows archive are uploaded together. The archive contains the MIT license, generated third-party license report, CycloneDX SBOM, BUILD.json with source/target/hash metadata, docs and examples. The SBOM is a resolved Cargo graph inventory including build/test dependencies; it is not an attestation of the exact linked binary contents. Check the published release target and compare uploaded hashes; do not label a workflow artifact a release.

VPXTool is separately installed: the upstream dependency declares MIT in Cargo.toml but its LICENSE file contains Apache-2.0. Redistribution is deferred pending upstream license clarification and a separate dependency notice audit. Standard Windows CI uses the checksummed upstream 0.40.6 release for smoke tests. The release workflow still builds upstream revision `baf64e0c63affb31b5bba51554026efc4e7095a6` (0.40.5); align it with the 0.40.6 requirement and validate the release workflow before publication. Packages are unsigned and not notarized.

## Real-table local acceptance

Follow [Development](DEVELOPMENT.md) for the exact inspection and copy-regression commands. Use three distinct fixtures, with an unmodified baseline and SHA-256 evidence. The harnesses use temporary copies and do not upload files. Keep private reports out of Git. Document any partial scan or unsupported edit; do not count it as a pass.

## Post-publication

Confirm the release is marked prerelease, the tag resolves to the tested main commit and every download matches the published checksum. Test first-run installation from each archive, review issue reports and keep major features frozen until beta feedback is triaged. Never claim successful performance or real-table results until they have been obtained.
