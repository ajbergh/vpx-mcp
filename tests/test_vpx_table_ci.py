"""Tests for trusted revision resolution and sanitized reusable-workflow outputs."""

import hashlib
import json
import pathlib
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from scripts import vpx_table_ci as table_ci


SHA_A = "a" * 40
SHA_B = "b" * 40
SHA_C = "c" * 40
SHA_D = "d" * 40
HASH_A = "a" * 64
HASH_B = "b" * 64
HASH_C = "c" * 64


def trusted_pins():
    return {
        "schema_version": 1,
        "engine": {
            "repository": "ajbergh/vpx-mcp",
            "revision": SHA_A,
            "cargo_lock_sha256": HASH_C,
            "rust_toolchain": "1.100.1",
        },
        "catalog_sha256": HASH_B,
        "vpxtool": {
            "version": "0.40.6",
            "revision": SHA_C,
            "windows_x64_executable_sha256": HASH_C,
            "windows_x64_archive_sha256": HASH_A,
        },
    }


def sample_report():
    def build(revision):
        return {
            "revision": revision,
            "target": "10.9",
            "manifest_sha256": HASH_A,
            "source_sha256": HASH_B,
            "output_sha256": HASH_C,
            "receipt_sha256": HASH_A,
            "embedded_script_sha256": HASH_B,
            "engine_sha256": HASH_A,
            "vpxtool_sha256": HASH_A,
        }

    return {
        "schema_version": 1,
        "policy_outcome": "review_ready",
        "exit_code": 0,
        "target": "10.9",
        "profile": {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
        "context": {
            "id": "deployment",
            "mandatory_evidence": [
                {"id": "application-root", "status": "observed", "detail": "Declared alias observed."}
            ],
            "external_inputs": ["application-root", "preferences-root"],
            "package_profile_complete": True,
            "candidate_authorized": True,
        },
        "base": build(SHA_A),
        "candidate": build(SHA_B),
        "compatibility": {
            "counts": {"new": 0, "existing": 2, "resolved": 0, "unassessed": 0},
            "findings": [{"raw_script": "never include"}],
        },
        "setting_changes": [{
            "field": "friction",
            "before": 0.075,
            "after": 0.12,
            "percent_change": 60.0,
            "zero_baseline": False,
            "classification": "in_scope",
        }],
        "scope_drift": ["object:private-name"],
        "unknowns": ["C:\\Users\\personal\\scripts"],
        "object_fields": [{
            "name": "private-object",
            "status": "complete",
            "truncated": False,
            "total_changed_fields": 1,
        }],
        "dependencies": {
            "base_total": 1,
            "candidate_total": 1,
            "changes": [{"identity": "C:\\Users\\personal\\dependency"}],
            "base_truncated": False,
            "candidate_truncated": False,
        },
        "effective_scripts": [
            {
                "selected_sha256": HASH_A,
                "embedded_sha256": HASH_A,
                "search_policy_sha256": HASH_B,
                "inventory_sha256": HASH_C,
                "coverage_complete": True,
            },
            {
                "selected_sha256": HASH_B,
                "embedded_sha256": HASH_B,
                "search_policy_sha256": HASH_B,
                "inventory_sha256": HASH_C,
                "coverage_complete": True,
            },
        ],
        "coverage_pages": [{
            "native_streams": {"changes": [{"path": "C:\\Users\\personal\\stream"}]},
            "named_objects": {"rows": [{"match_name": "private-object"}]},
            "named_assets": {"rows": [{"match_name": "private-asset"}]},
        }],
        "evidence_truncated": False,
    }


class TableCiTests(unittest.TestCase):
    def test_legacy_engine_requires_the_pinned_standalone_binary(self):
        pins = trusted_pins()
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            engine = root / "engine.exe"
            standalone = root / "vpxtool.exe"
            engine.write_bytes(b"legacy engine")
            standalone.write_bytes(b"standalone VPXTool")
            pins["vpxtool"]["windows_x64_executable_sha256"] = table_ci.file_digest(standalone)
            rules = json.dumps({"catalog_sha256": pins["catalog_sha256"]}).encode()
            with (
                patch.object(table_ci, "verify_engine_source", return_value=None),
                patch.object(table_ci.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, rules)),
            ):
                tools = table_ci.verify_tools(root, engine, pins, standalone)
                self.assertEqual(tools.standalone_vpxtool, standalone.resolve())
                self.assertEqual(tools.vpxtool_sha256, pins["vpxtool"]["windows_x64_executable_sha256"])
                with self.assertRaisesRegex(table_ci.ValidationError, "required by this engine"):
                    table_ci.verify_tools(root, engine, pins)
                with self.assertRaisesRegex(table_ci.ValidationError, "differs from the pinned binary"):
                    table_ci.verify_tools(root, engine, pins, engine)

    def test_candidate_publication_requires_deployment_context_and_complete_profile(self):
        self.assertFalse(table_ci.should_publish_candidate("allow", False, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "source", False
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", False
        ))
        self.assertTrue(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", True
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", True, "review_ready", "release", True
        ))
    def setUp(self):
        self.workflow_ref = f"ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml@{SHA_D}"

    def test_pull_request_uses_exact_fork_shas_and_keeps_merge_ref_separate(self):
        event = {
            "pull_request": {
                "number": 17,
                "base": {"sha": SHA_A, "repo": {"full_name": "table-owner/table"}},
                "head": {"sha": SHA_B, "repo": {"full_name": "contributor/table"}},
            }
        }
        revisions = table_ci.resolve_revisions(
            "pull_request", event, {}, SHA_C, "refs/pull/17/merge",
            "table-owner/table", self.workflow_ref, SHA_D,
        )
        self.assertEqual(revisions.base_sha, SHA_A)
        self.assertEqual(revisions.head_sha, SHA_B)
        self.assertEqual(revisions.merge_ref_sha, SHA_C)
        self.assertTrue(revisions.is_fork)
        with self.assertRaisesRegex(table_ci.ValidationError, "substituted"):
            table_ci.resolve_revisions(
                "pull_request", event, {"head-sha": SHA_C}, SHA_C,
                "refs/pull/17/merge", "table-owner/table", self.workflow_ref, SHA_D,
            )

    def test_push_and_dispatch_require_real_revisions(self):
        push = {"before": SHA_A, "after": SHA_B}
        revisions = table_ci.resolve_revisions(
            "push", push, {}, SHA_B, "refs/heads/main",
            "table-owner/table", self.workflow_ref, SHA_D,
        )
        self.assertIsNone(revisions.merge_ref_sha)
        with self.assertRaisesRegex(table_ci.ValidationError, "no base"):
            table_ci.resolve_revisions(
                "push", {"before": table_ci.ZERO_SHA, "after": SHA_B}, {},
                SHA_B, "refs/heads/main", "table-owner/table", self.workflow_ref, SHA_D,
            )
        dispatched = table_ci.resolve_revisions(
            "workflow_dispatch", {}, {"base-sha": SHA_A, "head-sha": SHA_B},
            SHA_B, "refs/heads/test", "table-owner/table", self.workflow_ref, SHA_D,
        )
        self.assertEqual(dispatched.base_sha, SHA_A)
        self.assertIsNone(dispatched.merge_ref_sha)
        with self.assertRaisesRegex(table_ci.ValidationError, "no verified merge ref"):
            table_ci.resolve_revisions(
                "workflow_dispatch", {},
                {"base-sha": SHA_A, "head-sha": SHA_B, "merge-ref-sha": SHA_C},
                SHA_B, "refs/heads/test", "table-owner/table", self.workflow_ref, SHA_D,
            )
        with self.assertRaisesRegex(table_ci.ValidationError, "must equal"):
            table_ci.resolve_revisions(
                "workflow_dispatch", {}, {"base-sha": SHA_A, "head-sha": SHA_C},
                SHA_B, "refs/heads/test", "table-owner/table", self.workflow_ref, SHA_D,
            )

    def test_workflow_requires_immutable_caller_pin(self):
        with self.assertRaisesRegex(table_ci.ValidationError, "immutable"):
            table_ci.resolve_revisions(
                "push", {"before": SHA_A, "after": SHA_B}, {}, SHA_B,
                "refs/heads/main", "table-owner/table",
                "ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml@main", SHA_D,
            )
        with self.assertRaisesRegex(table_ci.ValidationError, "canonical repository"):
            table_ci.resolve_revisions(
                "push", {"before": SHA_A, "after": SHA_B}, {}, SHA_B,
                "refs/heads/main", "table-owner/table",
                f"contributor/vpx-mcp/.github/workflows/vpx-table-ci.yml@{SHA_D}", SHA_D,
            )

    def test_missing_and_malformed_trusted_pins_fail_closed(self):
        with tempfile.TemporaryDirectory() as temp:
            missing = pathlib.Path(temp) / "missing.json"
            with self.assertRaisesRegex(table_ci.ValidationError, "unavailable"):
                table_ci.load_pins(missing)
            malformed = trusted_pins()
            malformed["engine"]["cargo_lock_sha256"] = "not-a-digest"
            path = pathlib.Path(temp) / "pins.json"
            path.write_text(json.dumps(malformed), encoding="utf-8")
            with self.assertRaisesRegex(table_ci.ValidationError, "Cargo.lock digest"):
                table_ci.load_pins(path)

    def test_cargo_lock_pin_is_independent_of_checkout_line_endings(self):
        with tempfile.TemporaryDirectory() as temp:
            path = pathlib.Path(temp) / "Cargo.lock"
            path.write_bytes(b"[[package]]\nname = \"fixture\"\n")
            lf_digest = table_ci.normalized_file_digest(path)
            path.write_bytes(b"[[package]]\r\nname = \"fixture\"\r\n")
            self.assertEqual(table_ci.normalized_file_digest(path), lf_digest)

    def test_sanitizer_rejects_boolean_values_for_numeric_fields(self):
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        cases = (
            ("schema_version", lambda raw: raw.__setitem__("schema_version", True)),
            ("exit_code", lambda raw: raw.__setitem__("exit_code", False)),
            ("profile", lambda raw: raw["profile"].__setitem__("player_build", True)),
        )
        for field, corrupt in cases:
            with self.subTest(field=field):
                raw = sample_report()
                corrupt(raw)
                with self.assertRaises(table_ci.ValidationError):
                    table_ci.sanitize_report(
                        raw,
                        revisions,
                        trusted_pins(),
                        "10.9",
                        {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
                        "advisory",
                        HASH_A,
                    )

    def test_project_target_is_read_per_project_and_validated(self):
        with tempfile.TemporaryDirectory() as temp:
            project = pathlib.Path(temp)
            (project / "vpx-project.toml").write_text(
                '[toolchain]\nvpx_target = "10.8"\n',
                encoding="utf-8",
            )
            self.assertEqual(table_ci.project_target(project), "10.8")
            (project / "vpx-project.toml").write_text(
                '[toolchain]\nvpx_target = "../bad"\n',
                encoding="utf-8",
            )
            with self.assertRaisesRegex(table_ci.ValidationError, "target"):
                table_ci.project_target(project)

    def test_checkout_revision_and_project_path_are_verified(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "checkout"
            (root / "project").mkdir(parents=True)
            (root / "project" / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.email", "ci@example.invalid"], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.name", "CI fixture"], check=True)
            subprocess.run(["git", "-C", str(root), "add", "."], check=True)
            subprocess.run(["git", "-C", str(root), "commit", "-q", "-m", "generated fixture"], check=True)
            revision = subprocess.check_output(
                ["git", "-C", str(root), "rev-parse", "HEAD"], text=True
            ).strip()
            self.assertEqual(
                table_ci.verify_checkout(root, revision, "project"),
                (root / "project").resolve(),
            )
            with self.assertRaisesRegex(table_ci.ValidationError, "stale source"):
                table_ci.verify_checkout(root, SHA_A, "project")
            with self.assertRaisesRegex(table_ci.ValidationError, "escapes"):
                table_ci.verify_checkout(root, revision, "../project")

    def test_checkout_root_project_is_supported(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "checkout"
            root.mkdir()
            (root / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.email", "ci@example.invalid"], check=True)
            subprocess.run(["git", "-C", str(root), "config", "user.name", "CI fixture"], check=True)
            subprocess.run(["git", "-C", str(root), "add", "."], check=True)
            subprocess.run(["git", "-C", str(root), "commit", "-q", "-m", "root project fixture"], check=True)
            revision = subprocess.check_output(
                ["git", "-C", str(root), "rev-parse", "HEAD"], text=True
            ).strip()
            self.assertEqual(
                table_ci.verify_checkout(root, revision, "."),
                root.resolve(),
            )

    def test_nested_metadata_and_affected_project_selection_are_conservative(self):
        with tempfile.TemporaryDirectory() as temp:
            base = pathlib.Path(temp) / "base"
            head = pathlib.Path(temp) / "head"
            for checkout in (base, head):
                (checkout / "fixtures" / "engineering-lab").mkdir(parents=True)
                (checkout / "fixtures" / "generated-1080").mkdir(parents=True)
                (checkout / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
                (checkout / "fixtures" / "engineering-lab" / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
                (checkout / "fixtures" / "generated-1080" / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
                subprocess.run(["git", "init", "-q", str(checkout)], check=True)
                subprocess.run(["git", "-C", str(checkout), "config", "user.email", "ci@example.invalid"], check=True)
                subprocess.run(["git", "-C", str(checkout), "config", "user.name", "CI fixture"], check=True)
                subprocess.run(["git", "-C", str(checkout), "add", "."], check=True)
                subprocess.run(["git", "-C", str(checkout), "commit", "-q", "-m", "generated fixture"], check=True)
            base_sha = subprocess.check_output(["git", "-C", str(base), "rev-parse", "HEAD"], text=True).strip()
            head_sha = subprocess.check_output(["git", "-C", str(head), "rev-parse", "HEAD"], text=True).strip()

            (head / "fixtures" / "engineering-lab" / "lab-only.txt").write_text("lab\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(head), "add", "."], check=True)
            subprocess.run(["git", "-C", str(head), "commit", "-q", "-m", "lab-only"], check=True)
            lab_head_sha = subprocess.check_output(["git", "-C", str(head), "rev-parse", "HEAD"], text=True).strip()
            selected = table_ci.select_affected_projects(base, head, base_sha, lab_head_sha)
            self.assertEqual(set(selected), {"fixtures/engineering-lab"})

            (head / "shared.txt").write_text("shared\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(head), "add", "."], check=True)
            subprocess.run(["git", "-C", str(head), "commit", "-q", "-m", "shared"], check=True)
            shared_head_sha = subprocess.check_output(["git", "-C", str(head), "rev-parse", "HEAD"], text=True).strip()
            selected = table_ci.select_affected_projects(base, head, base_sha, shared_head_sha)
            self.assertEqual(
                set(selected),
                {".", "fixtures/engineering-lab", "fixtures/generated-1080"},
            )
            with self.assertRaisesRegex(table_ci.ValidationError, "missing"):
                table_ci.select_affected_projects(
                    base, head, base_sha, shared_head_sha,
                    explicit_project="fixtures/missing",
                )

            try:
                (base / "lab-link").symlink_to(
                    base / "fixtures" / "engineering-lab",
                    target_is_directory=True,
                )
                with self.assertRaisesRegex(table_ci.ValidationError, "link"):
                    table_ci.verify_checkout(base, base_sha, "lab-link")
            except (OSError, NotImplementedError):
                pass

            (base / "fixtures" / "engineering-lab" / ".git").mkdir()
            with self.assertRaisesRegex(table_ci.ValidationError, "nested"):
                table_ci.verify_checkout(base, base_sha, "fixtures/engineering-lab")

    def test_report_outputs_are_exact_files_inside_reports_directory(self):
        with tempfile.TemporaryDirectory() as temp:
            workspace = pathlib.Path(temp)
            self.assertEqual(
                table_ci.validate_output_path(workspace, "reports/review.json", set(), ".json"),
                workspace.resolve() / "reports" / "review.json",
            )
            for value, suffix in (
                ("../review.json", ".json"),
                ("reports/*.json", ".json"),
                ("_table/base/review.json", ".json"),
                ("reports/nested/review.json", ".json"),
                ("Reports/review.json", ".json"),
                ("reports/review.json", ".md"),
            ):
                with self.subTest(value=value, suffix=suffix):
                    with self.assertRaises(table_ci.ValidationError):
                        table_ci.validate_output_path(workspace, value, {"_table"}, suffix)

    def test_candidate_package_uses_manifest_output_and_matches_receipt_hash(self):
        with tempfile.TemporaryDirectory() as temp:
            project = pathlib.Path(temp) / "project"
            output = project / "dist" / "win64"
            decoy = project / "build" / "unrelated.vpx"
            output.mkdir(parents=True)
            decoy.parent.mkdir()
            candidate_bytes = b"generated candidate VPX"
            candidate = output / "Reviewed Table.vpx"
            candidate.write_bytes(candidate_bytes)
            decoy.write_bytes(b"not the manifest output")
            (project / "vpx-project.toml").write_text(
                '[build]\ndirectory = "dist/win64"\nfilename = "Reviewed Table.vpx"\n',
                encoding="utf-8",
            )
            expected_sha256 = hashlib.sha256(candidate_bytes).hexdigest()
            self.assertEqual(
                table_ci._candidate_output(project, expected_sha256),
                candidate.resolve(),
            )
            with self.assertRaisesRegex(table_ci.ValidationError, "do not match"):
                table_ci._candidate_output(project, HASH_A)

    def test_sanitized_report_excludes_untrusted_paths_names_and_raw_script_text(self):
        revisions = table_ci.Revisions(
            "pull_request", SHA_A, SHA_B, SHA_C,
            "table-owner/table", "contributor/table", True, "refs/pull/17/merge",
        )
        result = table_ci.sanitize_report(
            sample_report(),
            revisions,
            trusted_pins(),
            "10.9",
            {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
            "advisory",
            HASH_A,
        )
        serialized = json.dumps(result)
        for secret in ("C:\\Users\\personal", "private-object", "private-asset", "never include"):
            self.assertNotIn(secret, serialized)
        self.assertEqual(result["native_changes"]["settings"][0]["percent_change"], 60.0)
        self.assertEqual(result["compatibility"]["new"], 0)
        self.assertEqual(result["event"]["merge_ref_sha"], SHA_C)
        self.assertEqual(result["context"]["id"], "deployment")
        self.assertEqual(
            result["context"]["mandatory_evidence"][0]["status"],
            "observed",
        )

    def test_fork_and_default_policy_block_candidate_upload(self):
        self.assertFalse(table_ci.should_publish_candidate("deny", False, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate("allow", True, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate("allow", False, "scope_drift"))
        self.assertTrue(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", True
        ))
        with self.assertRaisesRegex(table_ci.ValidationError, "must be deny or allow"):
            table_ci.should_publish_candidate("yes", False, "review_ready")

    def test_generated_positive_candidate_package_has_checksums(self):
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        report = table_ci.sanitize_report(
            sample_report(),
            revisions,
            trusted_pins(),
            "10.9",
            {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
            "require-ready",
            HASH_A,
        )
        markdown = table_ci.render_summary(report)
        self.assertIn("`friction`", markdown)
        self.assertIn("+60%", markdown)
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            candidate = root / "generated.vpx"
            candidate.write_bytes(b"generated fixture, not a real table")
            package = table_ci.create_candidate_package(
                root / "package", candidate, report, markdown
            )
            sums = (package / "SHA256SUMS.txt").read_text(encoding="ascii")
            self.assertIn(hashlib.sha256(candidate.read_bytes()).hexdigest(), sums)
            self.assertTrue((package / "candidate.vpx").is_file())
            self.assertTrue((package / "PLAYTEST.md").is_file())
            self.assertNotIn("generated.vpx", sums)


if __name__ == "__main__":
    unittest.main()
