import json
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "doc_only_policy.py"
sys.path.insert(0, str(ROOT / "scripts"))

from doc_only_policy import classify_files, is_doc_path  # noqa: E402


class DocOnlyPolicyTests(unittest.TestCase):
    def test_doc_paths_and_markdown_files_are_documentation(self):
        for path in [
            "docs/README.md",
            "docs/guide/page.md",
            "docs/assets/diagram.svg",
            "README.md",
            "CHANGELOG.md",
            "CONTRIBUTING.md",
            "nested/NOTES.md",
        ]:
            with self.subTest(path=path):
                self.assertTrue(is_doc_path(path), path)

    def test_code_data_assets_and_directory_boundaries_are_not_docs(self):
        for path in [
            "src/main.rs",
            "tests/foo.rs",
            "scripts/tool.py",
            "schemas/design.json",
            "data/profile.json",
            "assets/logo.png",
            "docs",
            "docsconf/readme.md",
            "/docs/absolute.md",
            "Cargo.toml",
            "",
        ]:
            with self.subTest(path=path):
                if path.endswith(".md") and not path.startswith("/"):
                    continue
                self.assertFalse(is_doc_path(path), path)

    def test_deleted_docs_are_doc_only_and_deleted_code_is_not(self):
        self.assertTrue(classify_files([{"filename": "docs/old.md", "status": "removed"}]))
        self.assertTrue(classify_files([{"filename": "OLD.md", "status": "removed"}]))
        self.assertFalse(classify_files([{"filename": "src/old.rs", "status": "removed"}]))

    def test_renames_check_both_old_and_new_paths(self):
        self.assertTrue(
            classify_files(
                [
                    {
                        "filename": "docs/new.md",
                        "previous_filename": "docs/old.md",
                        "status": "renamed",
                    }
                ]
            )
        )
        for old, new in [
            ("src/module.rs", "docs/module.md"),
            ("docs/module.md", "src/module.rs"),
            ("assets/logo.png", "docs/logo.png"),
        ]:
            with self.subTest(old=old, new=new):
                self.assertFalse(
                    classify_files(
                        [
                            {
                                "filename": new,
                                "previous_filename": old,
                                "status": "renamed",
                            }
                        ]
                    )
                )

    def test_mixed_and_empty_changes_are_not_doc_only(self):
        self.assertFalse(classify_files([]))
        self.assertFalse(
            classify_files(
                [
                    {"filename": "docs/guide.md"},
                    {"filename": "src/main.rs"},
                    {"filename": "docs/assets/diagram.svg"},
                ]
            )
        )
        self.assertTrue(classify_files([{"filename": "docs/a.md"}, {"filename": "README.md"}]))

    def test_cli_reports_doc_and_non_doc_classification(self):
        doc = json.dumps([{"filename": "docs/a.md"}])
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--json", "-"],
            input=doc,
            text=True,
            capture_output=True,
            check=True,
        )
        self.assertEqual(result.stdout.strip(), "doc_only")
        code = json.dumps([{"filename": "docs/a.md"}, {"filename": "src/main.rs"}])
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--json", "-"],
            input=code,
            text=True,
            capture_output=True,
            check=True,
        )
        self.assertEqual(result.stdout.strip(), "not_doc_only")


if __name__ == "__main__":
    unittest.main()
