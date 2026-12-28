"""Tests for the repository-local Markdown link and GitHub anchor checker."""

from __future__ import annotations

from pathlib import Path
import tempfile
import unittest

from scripts import check_markdown_links as links


ROOT = Path(__file__).resolve().parents[1]


class MarkdownLinkTests(unittest.TestCase):
    def test_github_anchor_slug_matches_releasing_rollback_heading(self):
        self.assertEqual(
            links.heading_slug("Bundle v7 rollout and rollback"),
            "bundle-v7-rollout-and-rollback",
        )
        self.assertEqual(
            links.heading_slug(
                "Phase 3 implementation evidence \u2014 downstream promotion merged"
            ),
            "phase-3-implementation-evidence--downstream-promotion-merged",
        )

    def test_duplicate_headings_and_explicit_html_anchors(self):
        text = (
            "# Title\n"
            "## Repeat\n"
            "## Repeat\n"
            '<a id="custom-anchor"></a>\n'
            "```markdown\n"
            "## Ignored fence heading\n"
            "```\n"
        )
        self.assertEqual(
            links.markdown_anchors(text),
            {"title", "repeat", "repeat-1", "custom-anchor"},
        )

    def test_valid_links_and_anchors_pass_and_ignore_external_or_code_links(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "docs").mkdir()
            (root / "docs" / "target.md").write_text(
                "# Bundle v7 rollout and rollback\n"
                "## Repeat\n"
                "## Repeat\n",
                encoding="utf-8",
            )
            (root / "README.md").write_text(
                "[rollback](docs/target.md#bundle-v7-rollout-and-rollback)\n"
                "[duplicate](docs/target.md#repeat-1)\n"
                "[external](https://example.invalid/docs/missing.md#nope)\n"
                "[image](docs/target.md)\n"
                "`[inline code](docs/missing.md#nope)`\n"
                "```markdown\n"
                "[fenced](docs/missing.md#nope)\n"
                "```\n",
                encoding="utf-8",
            )
            failures, local_count, anchor_count = links.check_repository(root)
        self.assertEqual(failures, [])
        self.assertEqual(local_count, 3)
        self.assertEqual(anchor_count, 2)

    def test_missing_file_anchor_and_escape_fail(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "docs").mkdir()
            (root / "docs" / "target.md").write_text("# Present\n", encoding="utf-8")
            (root / "README.md").write_text(
                "[missing](docs/absent.md)\n"
                "[bad anchor](docs/target.md#absent)\n"
                "[escape](../outside.md)\n",
                encoding="utf-8",
            )
            failures, _, _ = links.check_repository(root)
        joined = "\n".join(failures)
        self.assertEqual(len(failures), 3)
        self.assertIn("missing path", joined)
        self.assertIn("has no GitHub anchor 'absent'", joined)
        self.assertIn("escapes the repository root", joined)

    def test_repository_markdown_links_and_anchors_pass(self):
        failures, local_count, anchor_count = links.check_repository(ROOT)
        self.assertEqual(failures, [])
        self.assertGreater(local_count, 0)
        self.assertGreater(anchor_count, 0)


if __name__ == "__main__":
    unittest.main()
