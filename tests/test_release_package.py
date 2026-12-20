"""Unit tests for release metadata and archive integrity (no Rust build)."""
import importlib.util
import pathlib
import tempfile
import unittest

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
        pin = release.vpxtool_pin()
        self.assertFalse(pin["vpxtool_bundled"])
        self.assertRegex(pin["vpxtool_revision"], r"^[0-9a-f]{40}$")
        rust = (release.ROOT / "src" / "project.rs").read_text(encoding="utf-8")
        self.assertIn(f'VPXTOOL_PINNED_VERSION: &str = "{pin["vpxtool_version"]}"', rust)

    def test_sha(self):
        with tempfile.TemporaryDirectory() as d:
            p = pathlib.Path(d) / "test"
            p.write_bytes(b"abc")
            self.assertEqual(release.sha(p), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")

    def test_refuses_non_beta_and_invalid_revision(self):
        for version, revision in [("0.1.0", "a"*40), ("0.1.0-beta.1", "invalid")]:
            with self.assertRaises(ValueError):
                release.package("x86_64-unknown-linux-gnu", version, revision, "unused", "unused", "unused", "unused")


if __name__ == "__main__":
    unittest.main()
