"""Tests for the read-only local client configuration preview."""
import importlib.util
import json
import pathlib
import tempfile
import tomllib
import unittest

MODULE = pathlib.Path(__file__).resolve().parents[1] / "scripts" / "preview_setup.py"
spec = importlib.util.spec_from_file_location("preview_setup", MODULE)
setup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup)


class SetupPreviewTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.temp.name)
        self.server = self.root / "vpx-mcp.exe"
        self.vpxtool = self.root / "vpxtool.exe"
        self.tables = self.root / "Tables"
        self.server.touch()
        self.vpxtool.touch()
        self.tables.mkdir()

    def tearDown(self):
        self.temp.cleanup()

    def test_codex_preview_parses_existing_config_without_mutating_it(self):
        config = self.root / "config.toml"
        config.write_text('[other]\nvalue = 7\n', encoding="utf-8")
        before = config.read_bytes()
        _, _, _, status, snippet = setup.preview(
            "codex", self.server, self.tables, self.vpxtool, config)
        result = tomllib.loads(snippet)
        self.assertEqual(status, "absent")
        self.assertEqual(result["mcp_servers"]["vpx"]["command"], str(self.server.resolve()))
        self.assertEqual(config.read_bytes(), before)

    def test_existing_codex_entry_is_detected_without_printing_or_replacing_it(self):
        config = self.root / "config.toml"
        config.write_text('[mcp_servers.vpx]\ncommand = "existing"\n', encoding="utf-8")
        before = config.read_bytes()
        _, _, _, status, _ = setup.preview(
            "codex", self.server, self.tables, self.vpxtool, config)
        self.assertEqual(status, "present")
        self.assertEqual(config.read_bytes(), before)

    def test_vscode_preview_is_valid_json_and_configuration_errors_fail_closed(self):
        _, _, _, status, snippet = setup.preview(
            "vscode", self.server, self.tables, self.vpxtool)
        result = json.loads(snippet)
        self.assertEqual(status, "not supplied")
        self.assertEqual(result["servers"]["vpx"]["type"], "stdio")
        with self.assertRaises(ValueError):
            setup.preview("codex", "relative.exe", self.tables, self.vpxtool)


if __name__ == "__main__":
    unittest.main()
