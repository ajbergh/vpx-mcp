"""Unit tests for release metadata and archive integrity (no Rust build)."""
import importlib.util
import json
import pathlib
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

MODULE = pathlib.Path(__file__).resolve().parents[1] / "scripts" / "release_package.py"
spec = importlib.util.spec_from_file_location("release_package", MODULE)
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleaseTests(unittest.TestCase):
    def test_inventory(self):
        meta = {
            "packages": [
                {"id": "root", "name": "vpx-mcp", "version": "0.1.0-beta.1", "license": "MIT", "source": None},
                {"id": "lib", "name": "lib", "version": "1.0.0", "license": "MIT OR Apache-2.0", "source": "registry+https://example.invalid"},
                {"id": "unused", "name": "unused", "version": "1.0.0"}],
            "resolve": {"root": "root", "nodes": [
                {"id": "root", "dependencies": ["lib"]},
                {"id": "lib", "dependencies": []},
                {"id": "unused", "dependencies": []}]}}
        doc = release.sbom(meta, "x86_64-unknown-linux-gnu", "a" * 40)
        self.assertEqual(doc["bomFormat"], "CycloneDX")
        self.assertEqual(doc["metadata"]["component"]["name"], "vpx-mcp")
        self.assertEqual([c["name"] for c in doc["components"]], ["lib"])
        self.assertEqual(doc["components"][0]["purl"], "pkg:cargo/lib@1.0.0")
        self.assertEqual({d["ref"] for d in doc["dependencies"]}, {"root", "lib"})

    def test_smoke_dependency_matches_project_pin(self):
        pin = json.loads((release.ROOT / "scripts" / "vpxtool-pin.json").read_bytes())
        identity = release.vpxtool_provenance.source_identity(release.ROOT)
        self.assertEqual(identity["upstream_revision"], pin["revision"])
        self.assertEqual(identity["version"], pin["version"])
        rust = (release.ROOT / "src" / "project.rs").read_text(encoding="utf-8")
        self.assertIn(f'VPXTOOL_PINNED_VERSION: &str = "{pin["version"]}"', rust)

    def test_rejects_embedded_provenance_with_same_version_but_different_source(self):
        pin = json.loads((release.ROOT / "scripts" / "vpxtool-pin.json").read_bytes())
        provenance = release.vpxtool_provenance
        expected = provenance.source_identity(release.ROOT)
        actual = {**expected, "source_sha256": "0" * 64}
        with patch.object(provenance.subprocess, "check_output", return_value=json.dumps(actual)):
            with self.assertRaisesRegex(ValueError, "differs from the trusted source"):
                provenance.verify_embedded(pathlib.Path("unused"), expected, pin)

    def test_vendored_source_must_match_pinned_commit(self):
        provenance = release.vpxtool_provenance
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            git = ["git", "-C", str(root)]
            subprocess.run([*git, "init", "-q"], check=True)
            (root / "README.md").touch()
            subprocess.run([*git, "add", "README.md"], check=True)
            identity = ["-c", "user.email=ci@example.invalid", "-c", "user.name=CI Fixture"]
            subprocess.run([*git, *identity, "commit", "-qm", "Legacy fixture"], check=True)
            legacy = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
            self.assertIsNone(provenance.pinned_source_identity(root, legacy))

            vendor = root / provenance.VENDOR_PATH
            vendor.mkdir(parents=True)
            for name in provenance.BUILD_FILES:
                (vendor / name).write_bytes((release.ROOT / provenance.VENDOR_PATH / name).read_bytes())
            (vendor / "src").mkdir()
            source = vendor / "src" / "lib.rs"
            source.write_bytes(b"// fixture\r\n")
            with self.assertRaisesRegex(ValueError, "absent from the pinned engine revision"):
                provenance.pinned_source_identity(root, legacy)
            subprocess.run([*git, "add", "vendor"], check=True)
            subprocess.run([*git, *identity, "commit", "-qm", "Embedded fixture"], check=True)
            revision = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
            source.write_bytes(b"// fixture\n")
            self.assertEqual(provenance.pinned_source_identity(root, revision), provenance.source_identity(root))

            extra = vendor / "src" / "untracked.rs"
            extra.touch()
            with self.assertRaisesRegex(ValueError, "differs from the pinned Git tree"):
                provenance.pinned_source_identity(root, revision)
            extra.unlink()
            source.write_bytes(b"// modified\n")
            with self.assertRaisesRegex(ValueError, "differs from the pinned Git tree"):
                provenance.pinned_source_identity(root, revision)

    def test_sha(self):
        with tempfile.TemporaryDirectory() as d:
            p = pathlib.Path(d) / "test"
            p.write_bytes(b"abc")
            self.assertEqual(release.sha(p), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")

    def test_package_includes_docs_named_by_help(self):
        version = "0.3.0-beta.1"
        revision = "a" * 40
        meta = {
            "packages": [{"id": "root", "name": "vpx-mcp", "version": version,
                          "license": "MIT", "source": None}],
            "resolve": {"root": "root", "nodes": [
                {"id": "root", "dependencies": []}]},
        }
        identity = {
            "version": "0.40.6",
            "upstream_repository": "https://example.invalid/vpxtool",
            "upstream_revision": "b" * 40,
            "source_sha256": "c" * 64,
        }
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            binary = root / "vpx-mcp.exe"
            binary.write_bytes(b"stub")
            notices = root / "THIRD_PARTY_LICENSES.html"
            notices.write_text("<html>stub</html>\n", encoding="utf-8")
            out = root / "dist"
            extracted = root / "extracted"
            with patch.object(release, "metadata", return_value=meta), \
                 patch.object(release.vpxtool_provenance, "pinned_source_identity",
                              return_value=identity), \
                 patch.object(release.vpxtool_provenance, "verify_embedded",
                              return_value=identity), \
                 patch.object(release.subprocess, "check_output",
                              return_value=f"vpx-mcp {version}\n"):
                release.package(
                    "x86_64-pc-windows-msvc", version, revision,
                    str(binary), str(notices), str(out), str(extracted))
            archive = out / f"vpx-mcp-{version}-windows-x64.zip"
            self.assertTrue(archive.is_file())
            for doc in ("CLI_REFERENCE.md", "CAPABILITIES.md", "TROUBLESHOOTING.md"):
                self.assertTrue((extracted / "docs" / doc).is_file(), doc)
            self.assertFalse((extracted / "docs" / "history").exists())
            self.assertFalse((extracted / "docs" / "RELEASING.md").exists())
            self.assertFalse((extracted / "internal").exists())

    def test_help_pointer_names_a_packaged_document(self):
        rust = (release.ROOT / "src" / "capabilities.rs").read_text(encoding="utf-8")
        self.assertIn("docs/CLI_REFERENCE.md", rust)
        for doc in release.REQUIRED_DOCS:
            self.assertTrue((release.ROOT / "docs" / doc).is_file(), doc)

    def test_refuses_non_beta_and_invalid_revision(self):
        for version, revision in [("0.1.0", "a"*40), ("0.1.0-beta.1", "invalid")]:
            with self.assertRaises(ValueError):
                release.package("x86_64-unknown-linux-gnu", version, revision, "unused", "unused", "unused", "unused")


class ReleaseMetadataTests(unittest.TestCase):
    """The release metadata and the docs agree on one version, and it is a beta."""

    def test_release_metadata_agrees_on_one_version(self):
        root = release.ROOT
        cargo = (root / "Cargo.toml").read_text(encoding="utf-8")
        match = re.search(r'^version = "([^"]+)"$', cargo, re.M)
        self.assertIsNotNone(match, "Cargo.toml has no package version")
        version = match.group(1)
        self.assertRegex(version, r"^0\.\d+\.\d+-beta\.[1-9]\d*$")
        lock = (root / "Cargo.lock").read_text(encoding="utf-8").replace("\r\n", "\n")
        self.assertIn('name = "vpx-mcp"\nversion = "%s"' % version, lock)
        workflow = (root / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("VERSION: %s\n" % version, workflow.replace("\r\n", "\n"))
        checklist = (root / "internal/RELEASING.md").read_text(encoding="utf-8")
        self.assertIn("# Release checklist \u2014 v%s" % version, checklist)
        install = (root / "docs/BETA_INSTALL.md").read_text(encoding="utf-8")
        self.assertIn("vpx-mcp-%s-windows-x64.zip" % version, install)
        notes = (root / "docs/BETA_RELEASE_NOTES.md").read_text(encoding="utf-8")
        self.assertIn("(%s)" % version, notes)
        changelog = (root / "CHANGELOG.md").read_text(encoding="utf-8")
        self.assertIn("## %s \u2014" % version, changelog)
        readme = (root / "README.md").read_text(encoding="utf-8")
        self.assertIn("v%s" % version, readme)

    def test_the_server_does_not_hardcode_a_second_version(self):
        rust = (release.ROOT / "src" / "server.rs").read_text(encoding="utf-8")
        self.assertNotRegex(rust, r'tool_handler\([^)]*version\s*=')
        self.assertIn('#[tool_handler(router = self.tool_router, name = "vpx-mcp",', rust)


if __name__ == "__main__":
    unittest.main()
