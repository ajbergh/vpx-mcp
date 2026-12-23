"""Verify the in-repository table project starter remains self-consistent."""
import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[1]
TEMPLATE_SCRIPTS = ROOT / "examples" / "table-project-template" / "scripts"
VALIDATOR = TEMPLATE_SCRIPTS / "validate_manifest.py"
sys.path.insert(0, str(TEMPLATE_SCRIPTS))
try:
    spec = importlib.util.spec_from_file_location("template_validator", VALIDATOR)
    validator = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(validator)
    build_spec = importlib.util.spec_from_file_location(
        "template_build", TEMPLATE_SCRIPTS / "build.py"
    )
    build = importlib.util.module_from_spec(build_spec)
    build_spec.loader.exec_module(build)
finally:
    sys.path.remove(str(TEMPLATE_SCRIPTS))


class TableProjectTemplateTests(unittest.TestCase):
    def test_manifest_paths_are_valid_without_creating_a_build(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            manifest_path = root / "vpx-project.toml"
            manifest_path.write_bytes(validator.MANIFEST.read_bytes())
            with mock.patch.object(validator, "ROOT", root), mock.patch.object(
                validator, "MANIFEST", manifest_path
            ):
                manifest, source, output = validator.load_manifest()
            self.assertEqual(manifest["toolchain"]["vpxtool"], validator.PINNED_VPXTOOL)
            self.assertFalse(source.exists())
            self.assertFalse(output.exists())

    def test_build_refuses_existing_output_before_assembly(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            source = root / "source"
            source.mkdir()
            output = root / "existing.vpx"
            output.touch()
            tool = root / "vpx-mcp.exe"
            tool.touch()
            with mock.patch.object(
                build,
                "load_manifest",
                return_value=({"toolchain": {"vpxtool": "0.40.6"}}, source, output),
            ), mock.patch.object(build, "run", return_value="VPXTool 0.40.6") as run:
                with self.assertRaises(FileExistsError):
                    build.build(tool)
            run.assert_called_once_with(
                [str(tool), "--internal-vpxtool", "--version"], 30
            )

    def test_build_refuses_mismatched_embedded_vpxtool_version(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            source = root / "source"
            source.mkdir()
            tool = root / "vpx-mcp.exe"
            tool.touch()
            with mock.patch.object(
                build, "load_manifest",
                return_value=({"toolchain": {"vpxtool": "0.40.6"}}, source, root / "output.vpx"),
            ):
                for version in ("0.39.0", "0.40.6-rc.1", "0.40.6.1"):
                    with self.subTest(version=version), mock.patch.object(
                        build, "run", return_value=f"vpxtool git:v{version}"
                    ):
                        with self.assertRaisesRegex(ValueError, "does not match"):
                            build.build(tool)

    def test_build_checks_the_json_verification_result(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            output = root / "output.vpx"
            tool = root / "vpx-mcp.exe"
            tool.touch()
            valid = False

            def run_fixture(command, timeout):
                operation = command[1]
                if operation == "--internal-vpxtool":
                    return "vpxtool git:v0.40.6"
                candidate = pathlib.Path(command[-1])
                self.assertNotEqual(candidate, output)
                self.assertFalse(output.exists())
                if operation == "assemble":
                    candidate.write_bytes(b"candidate")
                    return ""
                self.assertEqual(operation, "verify")
                self.assertEqual(candidate.read_bytes(), b"candidate")
                return json.dumps([{"valid": valid}])

            with mock.patch.object(
                build,
                "load_manifest",
                return_value=({"toolchain": {"vpxtool": "0.40.6"}}, root, output),
            ), mock.patch.object(build, "run", side_effect=run_fixture):
                with self.assertRaisesRegex(ValueError, "did not verify the candidate"):
                    build.build(tool)
                self.assertFalse(output.exists())
                self.assertEqual(set(root.iterdir()), {tool})
                valid = True
                self.assertEqual(build.build(tool), output)
                self.assertEqual(output.read_bytes(), b"candidate")

    def test_build_preserves_a_destination_created_during_verification(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            output = root / "output.vpx"
            tool = root / "vpx-mcp.exe"
            tool.touch()

            def run_fixture(command, timeout):
                if command[1] == "--internal-vpxtool":
                    return "vpxtool git:v0.40.6"
                if command[1] == "assemble":
                    pathlib.Path(command[-1]).write_bytes(b"candidate")
                    return ""
                output.write_bytes(b"other writer")
                return '[{"valid": true}]'

            with mock.patch.object(
                build, "load_manifest",
                return_value=({"toolchain": {"vpxtool": "0.40.6"}}, root, output),
            ), mock.patch.object(build, "run", side_effect=run_fixture):
                with self.assertRaisesRegex(FileExistsError, "Refusing to overwrite"):
                    build.build(tool)
            self.assertEqual(output.read_bytes(), b"other writer")


if __name__ == "__main__":
    unittest.main()
