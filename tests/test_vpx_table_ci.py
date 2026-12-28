"""Tests for trusted revision resolution and sanitized reusable-workflow outputs."""

import copy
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
        },
    }


def sample_report():
    def build(revision):
        return {
            "revision": revision,
            "project_path": ".",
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
                {"id": "application-root", "status": "observed", "detail": "Declared alias observed."},
                {"id": "comparison-evidence", "status": "observed", "detail": "Complete generated evidence."},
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
        "scope_drift": [],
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
                "selected_bytes": 12,
                "embedded_sha256": HASH_A,
                "origin": "tablename",
                "root_alias": "application",
                "search_step": "application",
                "relative_file": "Scripts/Example.vbs",
                "search_policy_sha256": HASH_B,
                "inventory_sha256": HASH_C,
                "coverage_complete": True,
                "root_evidence": [
                    {"role": "application", "alias": "application", "status": "observed",
                     "inventory_sha256": HASH_A, "script_count": 1, "total_bytes": 12},
                    {"role": "preferences", "alias": "preferences", "status": "observed",
                     "inventory_sha256": HASH_B, "script_count": 1, "total_bytes": 12},
                ],
            },
            {
                "selected_sha256": HASH_B,
                "selected_bytes": 12,
                "embedded_sha256": HASH_B,
                "origin": "tablename",
                "root_alias": "application",
                "search_step": "application",
                "relative_file": "Scripts/Example.vbs",
                "search_policy_sha256": HASH_B,
                "inventory_sha256": HASH_C,
                "coverage_complete": True,
                "root_evidence": [
                    {"role": "application", "alias": "application", "status": "observed",
                     "inventory_sha256": HASH_A, "script_count": 1, "total_bytes": 12},
                    {"role": "preferences", "alias": "preferences", "status": "observed",
                     "inventory_sha256": HASH_B, "script_count": 1, "total_bytes": 12},
                ],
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
    def test_embedded_verification_binds_the_backend_to_the_engine(self):
        pins = trusted_pins()
        identity = {"version": pins["vpxtool"]["version"]}
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            engine = root / "engine.exe"
            engine.write_bytes(b"embedding fixture")
            rules = json.dumps({"catalog_sha256": pins["catalog_sha256"]}).encode()
            with (
                patch.object(table_ci, "verify_engine_source", return_value=identity),
                patch.object(table_ci.vpxtool_provenance, "verify_embedded") as verify,
                patch.object(table_ci.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, rules)),
            ):
                tools = table_ci.verify_tools(root, engine, pins)
                verify.assert_called_once_with(engine.resolve(), identity, pins["vpxtool"])
                self.assertEqual(tools.engine_sha256, table_ci.file_digest(engine))
                self.assertEqual(tools.vpxtool_sha256, tools.engine_sha256)

    def test_candidate_publication_requires_deployment_context_and_complete_profile(self):
        self.assertFalse(table_ci.should_publish_candidate("allow", False, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "source", False
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", False
        ))
        self.assertTrue(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", True, True
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", True, "review_ready", "release", True
        ))
    def setUp(self):
        self.workflow_ref = f"ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml@{SHA_D}"

    def _deployment_package(self, root, profile=None, head_sha=SHA_B):
        profile = profile or {
            "id": "windows-7328",
            "player_build": 7328,
            "platform": "windows",
        }
        package = root / "runtime"
        application = package / "application"
        preferences = package / "preferences"
        application.mkdir(parents=True)
        preferences.mkdir()
        script = application / "Example.vbs"
        script.write_bytes(b"' authorized generated fixture\r\n")
        (preferences / "Preferences.vbs").write_bytes(
            b"' second authorized generated fixture\r\n"
        )
        roots = {}
        for role, directory in (("application", application), ("preferences", preferences)):
            inventory = table_ci._script_root_inventory(directory)
            roots[role] = {
                "path": role,
                "inventory_sha256": inventory["inventory_sha256"],
            }
        manifest = {
            "schema_version": 1,
            "project_path": ".",
            "head_sha": head_sha,
            "profile": profile,
            "roots": roots,
        }
        (package / "deployment-package.json").write_text(
            json.dumps(manifest), encoding="utf-8"
        )
        return package, script, profile, roots

    def test_community_index_environment_is_deterministic_empty_pin(self):
        with tempfile.TemporaryDirectory() as temp:
            environment = table_ci.community_index_environment(pathlib.Path(temp))
            index = pathlib.Path(environment["VPX_COMMUNITY_INDEX"])
            payload = index.read_bytes()
            self.assertEqual(payload, b'{"schema_version":1,"entries":[]}\n')
            self.assertEqual(
                environment["VPX_COMMUNITY_SHA256"],
                hashlib.sha256(payload).hexdigest(),
            )

    def test_deployment_package_binds_roots_profile_revision_and_selected_bytes(self):
        with tempfile.TemporaryDirectory() as temp:
            project = pathlib.Path(temp)
            package_path, script, profile, _ = self._deployment_package(project)
            package = table_ci.load_deployment_package(
                project, "runtime", profile, ".", SHA_B
            )
            evidence = [
                {
                    "role": role,
                    "alias": role,
                    "status": root["status"],
                    "inventory_sha256": root["inventory_sha256"],
                    "script_count": root["script_count"],
                    "total_bytes": root["total_bytes"],
                }
                for role, root in package["roots"].items()
            ]
            identity = {
                "origin": "tablename",
                "root_alias": "application",
                "search_step": "application",
                "relative_file": "Example.vbs",
                "selected_sha256": table_ci.file_digest(script),
                "selected_bytes": script.stat().st_size,
                "root_evidence": evidence,
            }
            table_ci.verify_deployment_script_evidence(
                {
                    "profile": profile,
                    "effective_scripts": [identity, identity],
                },
                package,
                package,
                profile,
            )
            for corruption, expected_message in (
                ({"relative_file": "../outside.vbs"}, "origin"),
                ({"selected_sha256": HASH_C}, "bytes"),
                ({"root_alias": "preferences"}, "origin is outside"),
            ):
                invalid = {**identity, **corruption}
                with self.subTest(corruption=corruption):
                    with self.assertRaisesRegex(
                        table_ci.ValidationError, expected_message
                    ):
                        table_ci.verify_deployment_script_evidence(
                            {
                                "profile": profile,
                                "effective_scripts": [invalid, identity],
                            },
                            package,
                            package,
                            profile,
                        )
            duplicated_roots = copy.deepcopy(identity)
            duplicated_roots["root_evidence"][1] = duplicated_roots["root_evidence"][0]
            with self.assertRaisesRegex(table_ci.ValidationError, "roles"):
                table_ci.verify_deployment_script_evidence(
                    {
                        "profile": profile,
                        "effective_scripts": [duplicated_roots, identity],
                    },
                    package,
                    package,
                    profile,
                )
            script.write_bytes(b"' changed after review\r\n")
            with self.assertRaisesRegex(table_ci.ValidationError, "changed after"):
                table_ci.verify_deployment_script_evidence(
                    {
                        "profile": profile,
                        "effective_scripts": [identity, identity],
                    },
                    package,
                    package,
                    profile,
                )

            with self.assertRaisesRegex(table_ci.ValidationError, "revision"):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_C
                )
            with self.assertRaisesRegex(table_ci.ValidationError, "normalized"):
                table_ci.load_deployment_package(
                    project, "runtime/../runtime", profile, ".", SHA_B
                )
            manifest = json.loads(
                (package_path / "deployment-package.json").read_text(encoding="utf-8")
            )
            manifest["roots"]["application"]["inventory_sha256"] = HASH_A
            (package_path / "deployment-package.json").write_text(
                json.dumps(manifest), encoding="utf-8"
            )
            with self.assertRaisesRegex(table_ci.ValidationError, "inventory digest"):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B
                )

    def test_deployment_package_rejects_mixed_profile_and_missing_root(self):
        with tempfile.TemporaryDirectory() as temp:
            project = pathlib.Path(temp)
            _, _, profile, _ = self._deployment_package(project)
            with self.assertRaisesRegex(table_ci.ValidationError, "profile"):
                table_ci.load_deployment_package(
                    project,
                    "runtime",
                    {**profile, "player_build": 10_980},
                    ".",
                    SHA_B,
                )
            (project / "runtime" / "preferences" / "Preferences.vbs").unlink()
            (project / "runtime" / "preferences").rmdir()
            with self.assertRaisesRegex(table_ci.ValidationError, "preferences root"):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B
                )

    def _deployment_package_v2(
        self, root, profile=None, base_sha=SHA_A, head_sha=SHA_B
    ):
        profile = profile or {
            "id": "windows-7328",
            "player_build": 7328,
            "platform": "windows",
        }
        package = root / "runtime"
        scripts = {}
        roots = {}
        contents = {
            "base": {
                "application": ("Example.vbs", b"' base application fixture\r\n"),
                "preferences": ("Preferences.vbs", b"' base preferences fixture\r\n"),
            },
            "head": {
                "application": ("Example.vbs", b"' head application fixture\r\n"),
                "preferences": ("Preferences.vbs", b"' head preferences fixture\r\n"),
            },
        }
        for side in ("base", "head"):
            roots[side] = {}
            scripts[side] = {}
            for role in ("application", "preferences"):
                directory = package / side / role
                directory.mkdir(parents=True)
                name, payload = contents[side][role]
                script = directory / name
                script.write_bytes(payload)
                scripts[side][role] = script
                inventory = table_ci._script_root_inventory(directory)
                roots[side][role] = {
                    "path": f"{side}/{role}",
                    "inventory_sha256": inventory["inventory_sha256"],
                }
        manifest = {
            "schema_version": 2,
            "project_path": ".",
            "base_sha": base_sha,
            "head_sha": head_sha,
            "profile": profile,
            "roots": roots,
        }
        (package / "deployment-package.json").write_text(
            json.dumps(manifest), encoding="utf-8"
        )
        return package, profile, roots, scripts

    def _script_identity(self, roots, script):
        evidence = [
            {
                "role": role,
                "alias": role,
                "status": root["status"],
                "inventory_sha256": root["inventory_sha256"],
                "script_count": root["script_count"],
                "total_bytes": root["total_bytes"],
            }
            for role, root in roots.items()
        ]
        return {
            "origin": "tablename",
            "root_alias": "application",
            "search_step": "application",
            "relative_file": script.name,
            "selected_sha256": table_ci.file_digest(script),
            "selected_bytes": script.stat().st_size,
            "root_evidence": evidence,
        }

    def test_deployment_package_v2_binds_separate_base_and_head_roots(self):
        with tempfile.TemporaryDirectory() as temp:
            project = pathlib.Path(temp)
            package_path, profile, _, scripts = self._deployment_package_v2(project)
            package = table_ci.load_deployment_package(
                project, "runtime", profile, ".", SHA_B, SHA_A
            )
            self.assertEqual(package["schema_version"], 2)
            self.assertEqual(package["base_sha"], SHA_A)
            self.assertEqual(package["head_sha"], SHA_B)
            self.assertNotEqual(
                package["base_roots"]["application"]["path"],
                package["roots"]["application"]["path"],
            )
            base_identity = self._script_identity(
                package["base_roots"], scripts["base"]["application"]
            )
            head_identity = self._script_identity(
                package["roots"], scripts["head"]["application"]
            )
            table_ci.verify_deployment_script_evidence(
                {
                    "profile": profile,
                    "effective_scripts": [base_identity, head_identity],
                },
                package,
                package,
                profile,
            )
            # Release validates only the candidate/head side against head roots.
            table_ci.verify_deployment_script_evidence(
                {
                    "profile": profile,
                    "effective_scripts": [head_identity, head_identity],
                },
                package,
                package,
                profile,
                sides=("candidate",),
            )
            # Reusing head evidence for the base side is refused for v2.
            with self.assertRaisesRegex(table_ci.ValidationError, "base application"):
                table_ci.verify_deployment_script_evidence(
                    {
                        "profile": profile,
                        "effective_scripts": [head_identity, head_identity],
                    },
                    package,
                    package,
                    profile,
                )
            with self.assertRaisesRegex(table_ci.ValidationError, "base revision"):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B, SHA_C
                )
            # Root path traversal is refused.
            manifest_path = package_path / "deployment-package.json"
            original_manifest = manifest_path.read_text(encoding="utf-8")
            manifest = json.loads(original_manifest)
            manifest["roots"]["base"]["application"]["path"] = "../outside"
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            with self.assertRaises(table_ci.ValidationError):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B, SHA_A
                )
            manifest = json.loads(original_manifest)
            del manifest["roots"]["head"]["preferences"]
            manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
            with self.assertRaisesRegex(table_ci.ValidationError, "head"):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B, SHA_A
                )
            manifest_path.write_text(original_manifest, encoding="utf-8")
            package = table_ci.load_deployment_package(
                project, "runtime", profile, ".", SHA_B, SHA_A
            )
            omitted_head = json.loads(original_manifest)
            omitted_head.pop("head_sha")
            manifest_path.write_text(json.dumps(omitted_head), encoding="utf-8")
            checkout_bound = table_ci.load_deployment_package(
                project, "runtime", profile, ".", SHA_B, SHA_A
            )
            self.assertEqual(checkout_bound["schema_version"], 2)
            self.assertEqual(checkout_bound["base_sha"], SHA_A)
            self.assertEqual(checkout_bound["head_sha"], SHA_B)
            mismatched_head = dict(omitted_head, head_sha=SHA_C)
            manifest_path.write_text(json.dumps(mismatched_head), encoding="utf-8")
            with self.assertRaises(table_ci.ValidationError):
                table_ci.load_deployment_package(
                    project, "runtime", profile, ".", SHA_B, SHA_A
                )
            manifest_path.write_text(original_manifest, encoding="utf-8")
            package = table_ci.load_deployment_package(
                project, "runtime", profile, ".", SHA_B, SHA_A
            )
            scripts["base"]["application"].write_bytes(b"' tampered base script\r\n")
            with self.assertRaisesRegex(table_ci.ValidationError, "base application root changed"):
                table_ci.verify_deployment_package_unchanged(package)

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

    def test_root_project_change_isolated_and_removed_or_moved_projects_fail_closed(self):
        with tempfile.TemporaryDirectory() as temp:
            base = pathlib.Path(temp) / "base"
            head = pathlib.Path(temp) / "head"
            for checkout in (base, head):
                (checkout / "src" / "table").mkdir(parents=True)
                (checkout / "fixtures" / "engineering-lab").mkdir(parents=True)
                (checkout / "fixtures" / "generated-1080").mkdir(parents=True)
                (checkout / "vpx-project.toml").write_text("[project]\n", encoding="utf-8")
                (checkout / "fixtures" / "engineering-lab" / "vpx-project.toml").write_text(
                    "[project]\n", encoding="utf-8"
                )
                (checkout / "fixtures" / "generated-1080" / "vpx-project.toml").write_text(
                    "[project]\n", encoding="utf-8"
                )
                subprocess.run(["git", "init", "-q", str(checkout)], check=True)
                subprocess.run(
                    ["git", "-C", str(checkout), "config", "user.email", "ci@example.invalid"],
                    check=True,
                )
                subprocess.run(
                    ["git", "-C", str(checkout), "config", "user.name", "CI fixture"],
                    check=True,
                )
                subprocess.run(["git", "-C", str(checkout), "add", "."], check=True)
                subprocess.run(
                    ["git", "-C", str(checkout), "commit", "-q", "-m", "generated fixture"],
                    check=True,
                )
            base_sha = subprocess.check_output(
                ["git", "-C", str(base), "rev-parse", "HEAD"], text=True
            ).strip()
            (head / "src" / "table" / "root-only.vbs").write_text(
                "' generated inert fixture\n", encoding="utf-8"
            )
            subprocess.run(["git", "-C", str(head), "add", "."], check=True)
            subprocess.run(
                ["git", "-C", str(head), "commit", "-q", "-m", "root-only source change"],
                check=True,
            )
            root_head_sha = subprocess.check_output(
                ["git", "-C", str(head), "rev-parse", "HEAD"], text=True
            ).strip()
            self.assertEqual(
                table_ci.select_affected_projects(base, head, base_sha, root_head_sha),
                ["."],
            )

            moved = head / "fixtures" / "engineering-lab"
            destination = head / "fixtures" / "lab-renamed"
            moved.rename(destination)
            subprocess.run(["git", "-C", str(head), "add", "-A"], check=True)
            subprocess.run(
                ["git", "-C", str(head), "commit", "-q", "-m", "move lab project"],
                check=True,
            )
            moved_head_sha = subprocess.check_output(
                ["git", "-C", str(head), "rev-parse", "HEAD"], text=True
            ).strip()
            affected = table_ci.select_affected_projects(
                base, head, base_sha, moved_head_sha
            )
            self.assertIn("fixtures/engineering-lab", affected)
            self.assertIn("fixtures/lab-renamed", affected)
            with self.assertRaisesRegex(table_ci.ValidationError, "missing"):
                table_ci.verify_checkout(head, moved_head_sha, "fixtures/engineering-lab")

    def test_workspace_aggregation_preserves_project_results_and_is_order_independent(self):
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        profile = {"id": "windows-7328", "player_build": 7328, "platform": "windows"}

        def project(path, target, output_hash, outcome, exit_code):
            raw = sample_report()
            raw["target"] = target
            raw["policy_outcome"] = outcome
            raw["exit_code"] = exit_code
            raw["base"]["project_path"] = path
            raw["candidate"]["project_path"] = path
            raw["base"]["target"] = target
            raw["candidate"]["target"] = target
            raw["candidate"]["output_sha256"] = output_hash
            raw["context"]["candidate_authorized"] = outcome == "review_ready"
            if outcome == "scope_drift":
                raw["scope_drift"] = ["object:fixture-drift"]
            elif outcome == "review_required":
                raw["compatibility"]["counts"]["new"] = 1
            return raw

        root = project(".", "10.9", HASH_A, "scope_drift", 1)
        lab = project("fixtures/engineering-lab", "10.9", HASH_B, "incomplete_evidence", 3)
        lab["context"]["package_profile_complete"] = False
        lab["context"]["candidate_authorized"] = False
        lab["context"]["mandatory_evidence"][0]["status"] = "missing"
        lab["scope_drift"] = ["object:fixture-drift", "setting:fixture-drift"]
        control = project("fixtures/generated-1080", "10.8", HASH_C, "review_required", 1)
        control["setting_changes"] = []
        lab["effective_scripts"][1]["coverage_complete"] = False
        lab["effective_scripts"][1]["selected_sha256"] = None
        lab["effective_scripts"][1]["selected_bytes"] = None
        lab["evidence_truncated"] = True
        original_root_policy = dict(root["context"])
        first = table_ci.aggregate_project_reports(
            [root, lab, control],
            revisions,
            trusted_pins(),
            "10.9",
            profile,
            "advisory",
            HASH_A,
            HASH_A,
            "fixtures/engineering-lab",
        )
        second = table_ci.aggregate_project_reports(
            [control, lab, root],
            revisions,
            trusted_pins(),
            "10.9",
            profile,
            "advisory",
            HASH_A,
            HASH_A,
            "fixtures/engineering-lab",
        )

        self.assertEqual(first["schema_version"], 2)
        self.assertEqual(first["workspace"]["policy"]["outcome"], "incomplete_evidence")
        self.assertEqual(first["workspace"]["policy"]["exit_code"], 3)
        self.assertEqual(
            [(item["project_path"], item["policy"]["outcome"], item["policy"]["exit_code"])
             for item in first["projects"]],
            [
                (".", "scope_drift", 1),
                ("fixtures/engineering-lab", "incomplete_evidence", 3),
                ("fixtures/generated-1080", "review_required", 1),
            ],
        )
        self.assertEqual(first, second)
        self.assertEqual(root["context"], original_root_policy)
        self.assertEqual(first["workspace"]["profiles"], [
            {"target": "10.8", "profile": profile},
            {"target": "10.9", "profile": profile},
        ])
        self.assertEqual(
            [
                (item["target"], item["totals"]["findings"]["existing"])
                for item in first["workspace"]["profile_totals"]
            ],
            [("10.8", 2), ("10.9", 4)],
        )
        self.assertEqual(first["workspace"]["totals"]["findings"], {
            "new": 1, "existing": 6, "resolved": 0, "unassessed": 0,
        })
        self.assertEqual(first["workspace"]["totals"]["modeled_changes"], {
            "streams": 3,
            "objects": 3,
            "assets": 3,
            "settings": 2,
            "object_field_changes": 3,
            "dependencies": 3,
        })
        self.assertEqual(first["workspace"]["totals"]["scope_drift"], 3)
        self.assertEqual(first["workspace"]["totals"]["unknowns"], 3)
        self.assertTrue(first["workspace"]["totals"]["truncation"]["any"])
        self.assertFalse(first["workspace"]["candidate_project"]["project_authorized"])
        self.assertFalse(first["workspace"]["candidate_project"]["workspace_authorized"])
        markdown = table_ci.render_summary(first)
        self.assertIn("`friction` | `0.075` | `0.12` | +60%", markdown)
        self.assertIn("_No setting changes reported_", markdown)
        self.assertIn("lost coverage: `yes`", markdown)
        self.assertIn("## Totals by target/profile", markdown)
        self.assertIn("Missing mandatory evidence: `application-root`", markdown)
        serialized = json.dumps(first)
        for secret in ("C:\\Users\\personal", "private-object", "private-asset", "never include"):
            self.assertNotIn(secret, serialized)
        self.assertNotIn("C:\\Users\\personal", markdown)
        root_failure = project(".", "10.9", HASH_A, "incomplete_evidence", 3)
        lab_ready = project(
            "fixtures/engineering-lab", "10.9", HASH_B, "review_ready", 0
        )
        control_ready = project(
            "fixtures/generated-1080", "10.8", HASH_C, "review_ready", 0
        )
        mandatory_failure = table_ci.aggregate_project_reports(
            [root_failure, lab_ready, control_ready],
            revisions,
            trusted_pins(),
            "10.9",
            profile,
            "advisory",
            HASH_A,
            HASH_A,
            "fixtures/engineering-lab",
        )
        self.assertEqual(
            mandatory_failure["workspace"]["candidate_project"]["policy"]["outcome"],
            "review_ready",
        )
        self.assertTrue(
            mandatory_failure["workspace"]["candidate_project"]["project_authorized"]
        )
        self.assertEqual(
            mandatory_failure["workspace"]["policy"]["outcome"],
            "incomplete_evidence",
        )
        self.assertFalse(
            mandatory_failure["workspace"]["candidate_project"]["workspace_authorized"]
        )

    def test_candidate_digest_mismatch_fails_before_writing_reports(self):
        with tempfile.TemporaryDirectory() as temp:
            workspace = pathlib.Path(temp) / "workspace"
            base_checkout = pathlib.Path(temp) / "base"
            head_checkout = pathlib.Path(temp) / "head"
            base_project = base_checkout / "fixtures" / "engineering-lab"
            head_project = head_checkout / "fixtures" / "engineering-lab"
            for project in (base_project, head_project):
                (project / "dist").mkdir(parents=True)
                (project / "vpx-project.toml").write_text(
                    '[toolchain]\nvpx_target = "10.9"\n'
                    '[build]\ndirectory = "dist"\nfilename = "candidate.vpx"\n',
                    encoding="utf-8",
                )
            candidate_bytes = b"generated candidate with wrong receipt digest"
            (head_project / "dist" / "candidate.vpx").write_bytes(candidate_bytes)
            head_manifest_sha = table_ci.file_digest(head_project / "vpx-project.toml")
            revisions_path = pathlib.Path(temp) / "revisions.json"
            revisions_path.write_text(json.dumps({
                "event_name": "push",
                "base_sha": SHA_A,
                "head_sha": SHA_B,
                "merge_ref_sha": None,
                "base_repository": "table-owner/table",
                "head_repository": "table-owner/table",
                "is_fork": False,
                "event_ref": "refs/heads/main",
            }), encoding="utf-8")
            environment = {
                "GITHUB_WORKSPACE": str(workspace),
                "INPUT_REPORT_JSON": "reports/review.json",
                "INPUT_REPORT_MARKDOWN": "reports/review.md",
                "REVISIONS_JSON": str(revisions_path),
                "BASE_CHECKOUT": str(base_checkout),
                "HEAD_CHECKOUT": str(head_checkout),
                "PROJECT_PATH": "fixtures/engineering-lab",
                "TRUSTED_WORKFLOW_ROOT": str(temp),
                "INPUT_PROFILE_ID": "windows-7328",
                "INPUT_PLAYER_BUILD": "7328",
                "INPUT_PLATFORM": "windows",
                "INPUT_TARGET": "10.9",
                "INPUT_REVIEW_POLICY": "advisory",
                "INPUT_REVIEW_CONTEXT": "source",
                "INPUT_EXPECTED_SCOPE": "",
                "REUSABLE_WORKFLOW_SHA": SHA_D,
                "GITHUB_OUTPUT": str(pathlib.Path(temp) / "outputs.txt"),
                "RUNNER_TEMP": str(pathlib.Path(temp) / "runner-temp"),
                "CANDIDATE_ARTIFACT_POLICY": "allow",
            }
            raw = sample_report()
            raw["base"]["project_path"] = "fixtures/engineering-lab"
            raw["candidate"]["project_path"] = "fixtures/engineering-lab"
            raw["base"]["target"] = "10.9"
            raw["candidate"]["target"] = "10.9"
            raw["candidate"]["manifest_sha256"] = head_manifest_sha
            raw["candidate"]["output_sha256"] = HASH_A

            def run_review(command, **_kwargs):
                raw_json = pathlib.Path(command[command.index("--json") + 1])
                raw_markdown = pathlib.Path(command[command.index("--markdown") + 1])
                raw_json.write_text(json.dumps(raw), encoding="utf-8")
                raw_markdown.write_text("private raw markdown must not be published", encoding="utf-8")
                return subprocess.CompletedProcess(command, 0, b"", b"")

            def verified_project(checkout, _revision, project_path):
                return (pathlib.Path(checkout) / project_path).resolve()

            with (
                patch.dict(table_ci.os.environ, environment, clear=True),
                patch.object(table_ci, "load_pins", return_value=trusted_pins()),
                patch.object(
                    table_ci, "configured_tools",
                    return_value=table_ci.VerifiedTools(pathlib.Path(temp) / "engine", HASH_A),
                ),
                patch.object(table_ci, "verify_checkout", side_effect=verified_project),
                patch.object(
                    table_ci, "select_affected_projects",
                    return_value=["fixtures/engineering-lab"],
                ),
                patch.object(table_ci.subprocess, "run", side_effect=run_review),
            ):
                with self.assertRaisesRegex(table_ci.ValidationError, "do not match"):
                    table_ci.command_review()

            self.assertFalse((workspace / "reports" / "review.json").exists())
            self.assertFalse((workspace / "reports" / "review.md").exists())
            self.assertFalse(pathlib.Path(environment["GITHUB_OUTPUT"]).exists())

    def test_review_command_verifies_and_attests_deployment_package(self):
        with tempfile.TemporaryDirectory() as temp:
            workspace = pathlib.Path(temp) / "workspace"
            base_checkout = pathlib.Path(temp) / "base"
            head_checkout = pathlib.Path(temp) / "head"
            base_project = base_checkout
            head_project = head_checkout
            manifest = (
                '[toolchain]\nvpx_target = "10.9"\n'
                '[build]\ndirectory = "build"\nfilename = "Example.vpx"\n'
            )
            for project in (base_project, head_project):
                project.mkdir(parents=True)
                (project / "vpx-project.toml").write_text(manifest, encoding="utf-8")
            output = head_project / "build" / "Example.vpx"
            output.parent.mkdir()
            output.write_bytes(b"authorized generated candidate bytes")
            (head_project / "PLAYTEST.md").write_text(
                "# Generated deployment checklist\n", encoding="utf-8"
            )
            profile = {
                "id": "windows-7328",
                "player_build": 7328,
                "platform": "windows",
            }
            package_path, script, _, _ = self._deployment_package(head_project, profile)
            package = table_ci.load_deployment_package(
                head_project, "runtime", profile, ".", SHA_B
            )
            root_evidence = [
                {
                    "role": role,
                    "alias": role,
                    "status": root["status"],
                    "inventory_sha256": root["inventory_sha256"],
                    "script_count": root["script_count"],
                    "total_bytes": root["total_bytes"],
                }
                for role, root in package["roots"].items()
            ]
            identity = {
                "selected_sha256": table_ci.file_digest(script),
                "selected_bytes": script.stat().st_size,
                "embedded_sha256": HASH_A,
                "origin": "tablename",
                "root_alias": "application",
                "search_step": "application",
                "relative_file": "Example.vbs",
                "search_policy_sha256": HASH_B,
                "inventory_sha256": HASH_C,
                "coverage_complete": True,
                "root_evidence": root_evidence,
            }
            raw = sample_report()
            raw["policy_outcome"] = "review_ready"
            raw["exit_code"] = 0
            raw["base"]["project_path"] = "."
            raw["candidate"]["project_path"] = "."
            raw["base"]["revision"] = SHA_A
            raw["candidate"]["revision"] = SHA_B
            raw["candidate"]["manifest_sha256"] = table_ci.file_digest(
                head_project / "vpx-project.toml"
            )
            raw["candidate"]["output_sha256"] = table_ci.file_digest(output)
            raw["context"] = {
                "id": "deployment",
                "mandatory_evidence": [
                    {"id": name, "status": "observed", "detail": "generated fixture"}
                    for name in (
                        "source-tree",
                        "clean-build",
                        "comparison-evidence",
                        "effective-script-search",
                        "application-root-base",
                        "preferences-root-base",
                        "application-root-candidate",
                        "preferences-root-candidate",
                    )
                ],
                "external_inputs": [
                    "vpxtool",
                    "application-root",
                    "preferences-root",
                ],
                "package_profile_complete": True,
                "candidate_authorized": True,
            }
            raw["effective_scripts"] = [identity, identity]
            revisions_path = pathlib.Path(temp) / "revisions.json"
            revisions_path.write_text(
                json.dumps({
                    "event_name": "push",
                    "base_sha": SHA_A,
                    "head_sha": SHA_B,
                    "merge_ref_sha": None,
                    "base_repository": "table-owner/table",
                    "head_repository": "table-owner/table",
                    "is_fork": False,
                    "event_ref": "refs/heads/main",
                }),
                encoding="utf-8",
            )
            runner_temp = pathlib.Path(temp) / "runner-temp"
            runner_temp.mkdir()
            environment = {
                "GITHUB_WORKSPACE": str(workspace),
                "INPUT_REPORT_JSON": "reports/review.json",
                "INPUT_REPORT_MARKDOWN": "reports/review.md",
                "REVISIONS_JSON": str(revisions_path),
                "BASE_CHECKOUT": str(base_checkout),
                "HEAD_CHECKOUT": str(head_checkout),
                "PROJECT_PATH": ".",
                "TRUSTED_WORKFLOW_ROOT": str(temp),
                "INPUT_PROFILE_ID": profile["id"],
                "INPUT_PLAYER_BUILD": str(profile["player_build"]),
                "INPUT_PLATFORM": profile["platform"],
                "INPUT_TARGET": "10.9",
                "INPUT_REVIEW_POLICY": "advisory",
                "INPUT_REVIEW_CONTEXT": "deployment",
                "INPUT_DEPLOYMENT_PACKAGE_PATH": "runtime",
                "INPUT_EXPECTED_SCOPE": "",
                "REUSABLE_WORKFLOW_SHA": SHA_D,
                "GITHUB_OUTPUT": str(pathlib.Path(temp) / "outputs.txt"),
                "GITHUB_REPOSITORY": "table-owner/table",
                "GITHUB_RUN_ID": "123",
                "GITHUB_SERVER_URL": "https://github.com",
                "RUNNER_TEMP": str(runner_temp),
                "CANDIDATE_ARTIFACT_POLICY": "allow",
            }

            def verified_project(checkout, _revision, project_path):
                self.assertEqual(project_path, ".")
                return pathlib.Path(checkout).resolve()

            def run_review(command, **_kwargs):
                self.assertIn(str(package["roots"]["application"]["path"]), command)
                raw_json = pathlib.Path(command[command.index("--json") + 1])
                raw_markdown = pathlib.Path(command[command.index("--markdown") + 1])
                raw_json.write_text(json.dumps(raw), encoding="utf-8")
                raw_markdown.write_text(
                    "PRIVATE RAW REVIEW CONTENT MUST NOT BE PUBLISHED", encoding="utf-8"
                )
                return subprocess.CompletedProcess(command, 0, b"", b"")

            with (
                patch.dict(table_ci.os.environ, environment, clear=True),
                patch.object(table_ci, "load_pins", return_value=trusted_pins()),
                patch.object(
                    table_ci,
                    "configured_tools",
                    return_value=table_ci.VerifiedTools(
                        pathlib.Path(temp) / "engine", HASH_A
                    ),
                ),
                patch.object(table_ci, "verify_checkout", side_effect=verified_project),
                patch.object(
                    table_ci, "select_affected_projects", return_value=["."]
                ),
                patch.object(table_ci.subprocess, "run", side_effect=run_review),
            ):
                table_ci.command_review()

            result = json.loads((workspace / "reports" / "review.json").read_text())
            project_report = result["projects"][0]
            self.assertTrue(result["workspace"]["candidate_project"]["workspace_authorized"])
            self.assertEqual(
                project_report["deployment_package"]["manifest_sha256"],
                package["manifest_sha256"],
            )
            self.assertEqual(
                project_report["deployment_package"]["head_sha"], SHA_B
            )
            self.assertNotIn(str(package_path), json.dumps(result))
            self.assertNotIn(
                "PRIVATE RAW REVIEW CONTENT MUST NOT BE PUBLISHED",
                (workspace / "reports" / "review.md").read_text(encoding="utf-8"),
            )
            output_values = pathlib.Path(environment["GITHUB_OUTPUT"]).read_text()
            self.assertIn("candidate_allowed=true", output_values)

    def test_review_command_passes_separate_base_and_head_roots_for_v2_package(self):
        with tempfile.TemporaryDirectory() as temp:
            workspace = pathlib.Path(temp) / "workspace"
            base_checkout = pathlib.Path(temp) / "base"
            head_checkout = pathlib.Path(temp) / "head"
            manifest_text = (
                '[toolchain]\nvpx_target = "10.9"\n'
                '[build]\ndirectory = "build"\nfilename = "Example.vpx"\n'
            )
            for project in (base_checkout, head_checkout):
                project.mkdir(parents=True)
                (project / "vpx-project.toml").write_text(manifest_text, encoding="utf-8")
            output = head_checkout / "build" / "Example.vpx"
            output.parent.mkdir()
            output.write_bytes(b"authorized generated candidate bytes")
            (head_checkout / "PLAYTEST.md").write_text(
                "# Generated deployment checklist\n", encoding="utf-8"
            )
            profile = {
                "id": "windows-7328",
                "player_build": 7328,
                "platform": "windows",
            }
            package_path, _, _, scripts = self._deployment_package_v2(
                head_checkout, profile, SHA_A, SHA_B
            )
            package = table_ci.load_deployment_package(
                head_checkout, "runtime", profile, ".", SHA_B, SHA_A
            )

            def identity(roots, script):
                value = copy.deepcopy(sample_report()["effective_scripts"][0])
                value.update(self._script_identity(roots, script))
                value["embedded_sha256"] = HASH_B
                return value

            base_identity = identity(
                package["base_roots"], scripts["base"]["application"]
            )
            head_identity = identity(
                package["roots"], scripts["head"]["application"]
            )
            raw = sample_report()
            raw["policy_outcome"] = "review_ready"
            raw["exit_code"] = 0
            raw["base"]["project_path"] = "."
            raw["candidate"]["project_path"] = "."
            raw["base"]["revision"] = SHA_A
            raw["candidate"]["revision"] = SHA_B
            raw["candidate"]["manifest_sha256"] = table_ci.file_digest(
                head_checkout / "vpx-project.toml"
            )
            raw["candidate"]["output_sha256"] = table_ci.file_digest(output)
            raw["context"] = {
                "id": "deployment",
                "mandatory_evidence": [
                    {"id": name, "status": "observed", "detail": "generated fixture"}
                    for name in (
                        "source-tree",
                        "clean-build",
                        "comparison-evidence",
                        "effective-script-search",
                        "application-root-base",
                        "preferences-root-base",
                        "application-root-candidate",
                        "preferences-root-candidate",
                    )
                ],
                "external_inputs": [
                    "vpxtool",
                    "application-root",
                    "preferences-root",
                ],
                "package_profile_complete": True,
                "candidate_authorized": True,
            }
            raw["effective_scripts"] = [base_identity, head_identity]
            revisions_path = pathlib.Path(temp) / "revisions.json"
            revisions_path.write_text(
                json.dumps({
                    "event_name": "push",
                    "base_sha": SHA_A,
                    "head_sha": SHA_B,
                    "merge_ref_sha": None,
                    "base_repository": "table-owner/table",
                    "head_repository": "table-owner/table",
                    "is_fork": False,
                    "event_ref": "refs/heads/main",
                }),
                encoding="utf-8",
            )
            runner_temp = pathlib.Path(temp) / "runner-temp"
            runner_temp.mkdir()
            environment = {
                "GITHUB_WORKSPACE": str(workspace),
                "INPUT_REPORT_JSON": "reports/review.json",
                "INPUT_REPORT_MARKDOWN": "reports/review.md",
                "REVISIONS_JSON": str(revisions_path),
                "BASE_CHECKOUT": str(base_checkout),
                "HEAD_CHECKOUT": str(head_checkout),
                "PROJECT_PATH": ".",
                "TRUSTED_WORKFLOW_ROOT": str(temp),
                "INPUT_PROFILE_ID": profile["id"],
                "INPUT_PLAYER_BUILD": str(profile["player_build"]),
                "INPUT_PLATFORM": profile["platform"],
                "INPUT_TARGET": "10.9",
                "INPUT_REVIEW_POLICY": "advisory",
                "INPUT_REVIEW_CONTEXT": "deployment",
                "INPUT_DEPLOYMENT_PACKAGE_PATH": "runtime",
                "INPUT_EXPECTED_SCOPE": "",
                "REUSABLE_WORKFLOW_SHA": SHA_D,
                "GITHUB_OUTPUT": str(pathlib.Path(temp) / "outputs.txt"),
                "GITHUB_REPOSITORY": "table-owner/table",
                "GITHUB_RUN_ID": "123",
                "GITHUB_SERVER_URL": "https://github.com",
                "RUNNER_TEMP": str(runner_temp),
                "CANDIDATE_ARTIFACT_POLICY": "allow",
            }
            reviewed_command = {}

            def verified_project(checkout, _revision, project_path):
                self.assertEqual(project_path, ".")
                return pathlib.Path(checkout).resolve()

            def argument(command, flag):
                return command[command.index(flag) + 1]

            def run_review(command, **_kwargs):
                reviewed_command.update(
                    {
                        "base_application": argument(command, "--base-application-root"),
                        "base_preferences": argument(command, "--base-preferences-root"),
                        "candidate_application": argument(command, "--candidate-application-root"),
                        "candidate_preferences": argument(command, "--candidate-preferences-root"),
                    }
                )
                raw_json = pathlib.Path(command[command.index("--json") + 1])
                raw_markdown = pathlib.Path(command[command.index("--markdown") + 1])
                raw_json.write_text(json.dumps(raw), encoding="utf-8")
                raw_markdown.write_text(
                    "PRIVATE RAW REVIEW CONTENT MUST NOT BE PUBLISHED", encoding="utf-8"
                )
                return subprocess.CompletedProcess(command, 0, b"", b"")

            with (
                patch.dict(table_ci.os.environ, environment, clear=True),
                patch.object(table_ci, "load_pins", return_value=trusted_pins()),
                patch.object(
                    table_ci,
                    "configured_tools",
                    return_value=table_ci.VerifiedTools(
                        pathlib.Path(temp) / "engine", HASH_A
                    ),
                ),
                patch.object(table_ci, "verify_checkout", side_effect=verified_project),
                patch.object(table_ci, "select_affected_projects", return_value=["."]),
                patch.object(table_ci.subprocess, "run", side_effect=run_review),
            ):
                table_ci.command_review()

            self.assertEqual(
                reviewed_command["base_application"],
                str(package["base_roots"]["application"]["path"]),
            )
            self.assertEqual(
                reviewed_command["candidate_application"],
                str(package["roots"]["application"]["path"]),
            )
            self.assertEqual(
                reviewed_command["base_preferences"],
                str(package["base_roots"]["preferences"]["path"]),
            )
            self.assertEqual(
                reviewed_command["candidate_preferences"],
                str(package["roots"]["preferences"]["path"]),
            )
            self.assertNotEqual(
                reviewed_command["base_application"],
                reviewed_command["candidate_application"],
            )
            result = json.loads((workspace / "reports" / "review.json").read_text())
            project_report = result["projects"][0]
            deployment_package = project_report["deployment_package"]
            self.assertEqual(deployment_package["schema_version"], 2)
            self.assertEqual(deployment_package["base_sha"], SHA_A)
            self.assertEqual(deployment_package["head_sha"], SHA_B)
            self.assertEqual(
                deployment_package["roots"]["base"]["application"]["inventory_sha256"],
                package["base_roots"]["application"]["inventory_sha256"],
            )
            self.assertEqual(
                deployment_package["roots"]["head"]["application"]["inventory_sha256"],
                package["roots"]["application"]["inventory_sha256"],
            )
            self.assertNotIn(str(package_path), json.dumps(result))
            output_values = pathlib.Path(environment["GITHUB_OUTPUT"]).read_text()
            self.assertIn("candidate_allowed=true", output_values)
            markdown = (workspace / "reports" / "review.md").read_text(encoding="utf-8")
            self.assertIn("base.application", markdown)
            self.assertIn("head.application", markdown)
            self.assertNotIn(
                "PRIVATE RAW REVIEW CONTENT MUST NOT BE PUBLISHED", markdown
            )

    def test_candidate_project_selection_is_exact_and_rejects_missing_duplicate_or_stale(self):
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        profile = {"id": "windows-7328", "player_build": 7328, "platform": "windows"}

        def project(path, output_hash):
            raw = sample_report()
            raw["base"]["project_path"] = path
            raw["candidate"]["project_path"] = path
            raw["candidate"]["output_sha256"] = output_hash
            if path == "fixtures/engineering-lab":
                raw["candidate"]["manifest_sha256"] = HASH_B
            return raw

        lab_bytes = b"generated Lab candidate fixture"
        lab_output_sha256 = hashlib.sha256(lab_bytes).hexdigest()
        root = project(".", HASH_A)
        lab = project("fixtures/engineering-lab", lab_output_sha256)
        generated = project("fixtures/generated-1080", HASH_C)
        self.assertEqual(len({HASH_A, lab_output_sha256, HASH_C}), 3)
        report = table_ci.aggregate_project_reports(
            [root, lab, generated], revisions, trusted_pins(), "10.9", profile,
            "advisory", HASH_A, HASH_A, "fixtures/engineering-lab",
        )
        selected = table_ci.select_candidate_project(
            report, "fixtures/engineering-lab", SHA_B
        )
        self.assertEqual(
            selected["builds"]["candidate"]["project_path"],
            "fixtures/engineering-lab",
        )
        self.assertEqual(
            selected["builds"]["candidate"]["output_sha256"], lab_output_sha256
        )
        self.assertEqual(selected["context"]["id"], "deployment")
        self.assertTrue(selected["context"]["candidate_authorized"])
        self.assertEqual(
            report["workspace"]["candidate_project"]["manifest_sha256"],
            selected["builds"]["candidate"]["manifest_sha256"],
        )
        self.assertEqual(
            report["workspace"]["candidate_project"]["context"],
            selected["context"],
        )
        self.assertTrue(report["workspace"]["candidate_project"]["project_authorized"])
        self.assertTrue(report["workspace"]["candidate_project"]["workspace_authorized"])
        with tempfile.TemporaryDirectory() as temp:
            root_dir = pathlib.Path(temp)
            candidate = root_dir / "generated-lab.vpx"
            candidate.write_bytes(lab_bytes)
            playtest = root_dir / "PLAYTEST.md"
            playtest.write_text("# Generated Lab checklist\n", encoding="utf-8")
            for schema_version in (None, True, 3):
                unsupported = copy.deepcopy(report)
                if schema_version is None:
                    unsupported.pop("schema_version")
                else:
                    unsupported["schema_version"] = schema_version
                output_dir = root_dir / f"unsupported-schema-{schema_version}"
                with self.subTest(schema_version=schema_version):
                    with self.assertRaisesRegex(
                        table_ci.ValidationError, "unsupported schema"
                    ):
                        table_ci.create_candidate_package(
                            output_dir,
                            candidate,
                            unsupported,
                            table_ci.render_summary(report),
                            selected,
                            project_root=root_dir,
                            playtest_path=playtest,
                            run_url="https://github.com/table-owner/table/actions/runs/123",
                            artifact_name=f"vpx-table-candidate-{SHA_B}",
                        )
                    self.assertFalse(output_dir.exists())

            unsupported_project = copy.deepcopy(selected)
            unsupported_project["schema_version"] = 3
            output_dir = root_dir / "unsupported-project-schema"
            with self.assertRaisesRegex(
                table_ci.ValidationError, "project report has an unsupported schema"
            ):
                table_ci.create_candidate_package(
                    output_dir,
                    candidate,
                    report,
                    table_ci.render_summary(report),
                    unsupported_project,
                    project_root=root_dir,
                    playtest_path=playtest,
                    run_url="https://github.com/table-owner/table/actions/runs/123",
                    artifact_name=f"vpx-table-candidate-{SHA_B}",
                )
            self.assertFalse(output_dir.exists())

            for field, value in (
                ("manifest_sha256", HASH_C),
                ("context_id", "source"),
                ("revision", SHA_A),
                ("workspace_authorized", False),
            ):
                with self.subTest(candidate_decision_field=field):
                    mismatched = copy.deepcopy(report)
                    mismatched["workspace"]["candidate_project"][field] = value
                    output_dir = root_dir / f"invalid-{field}"
                    with self.assertRaisesRegex(
                        table_ci.ValidationError,
                        "workspace decision does not authorize",
                    ):
                        table_ci.create_candidate_package(
                            output_dir,
                            candidate,
                            mismatched,
                            table_ci.render_summary(mismatched),
                            selected,
                            project_root=root_dir,
                            playtest_path=playtest,
                            run_url="https://github.com/table-owner/table/actions/runs/123",
                            artifact_name=f"vpx-table-candidate-{SHA_B}",
                        )
                    self.assertFalse(output_dir.exists())

            stale_report = copy.deepcopy(report)
            stale_report["event"]["head_sha"] = SHA_A
            with self.assertRaisesRegex(
                table_ci.ValidationError, "verified head revision"
            ):
                table_ci.create_candidate_package(
                    root_dir / "stale-report",
                    candidate,
                    stale_report,
                    table_ci.render_summary(stale_report),
                    selected,
                    project_root=root_dir,
                    playtest_path=playtest,
                    run_url="https://github.com/table-owner/table/actions/runs/123",
                    artifact_name=f"vpx-table-candidate-{SHA_B}",
                )
            self.assertFalse((root_dir / "stale-report").exists())

            package = table_ci.create_candidate_package(
                root_dir / "candidate-package",
                candidate,
                report,
                table_ci.render_summary(report),
                selected,
                project_root=root_dir,
                playtest_path=playtest,
                run_url="https://github.com/table-owner/table/actions/runs/123",
                artifact_name=f"vpx-table-candidate-{SHA_B}",
            )
            project_report = json.loads(
                (package / "project-review.json").read_text(encoding="utf-8")
            )
            provenance = json.loads(
                (package / "provenance.json").read_text(encoding="utf-8")
            )
            deployment = json.loads(
                (package / "deployment.json").read_text(encoding="utf-8")
            )
            self.assertEqual(project_report["project_path"], "fixtures/engineering-lab")
            self.assertEqual(
                project_report["builds"]["candidate"]["output_sha256"],
                lab_output_sha256,
            )
            self.assertEqual(provenance["project_path"], "fixtures/engineering-lab")
            self.assertEqual(provenance["candidate_output_sha256"], lab_output_sha256)
            self.assertEqual(provenance["manifest_sha256"], HASH_B)
            self.assertEqual(deployment["context"], selected["context"])
            self.assertEqual(
                deployment["candidate_project_decision"],
                report["workspace"]["candidate_project"],
            )
            self.assertEqual(
                (package / "PLAYTEST.md").read_text(encoding="utf-8"),
                "# Generated Lab checklist\n",
            )
            receipts = json.loads(
                (package / "build-receipts.json").read_text(encoding="utf-8")
            )
            self.assertEqual(
                receipts["candidate"]["receipt_sha256"],
                selected["builds"]["candidate"]["receipt_sha256"],
            )
            handoff = (package / "TESTER-HANDOFF.md").read_text(encoding="utf-8")
            self.assertIn("actions/runs/123", handoff)
            self.assertIn("3 days", handoff)
            self.assertIn("SHA256SUMS.txt", handoff)
            self.assertIn("Recovery", handoff)

        with self.assertRaisesRegex(table_ci.ValidationError, "affected"):
            table_ci.select_candidate_project(report, "fixtures/not-affected", SHA_B)
        with self.assertRaisesRegex(table_ci.ValidationError, "normalized"):
            table_ci.select_candidate_project(report, "../engineering-lab", SHA_B)
        for invalid_path in ("C:/outside", "fixtures/../engineering-lab", "fixtures/\nlab"):
            with self.subTest(path=invalid_path):
                with self.assertRaisesRegex(table_ci.ValidationError, "normalized"):
                    table_ci.select_candidate_project(report, invalid_path, SHA_B)
        with self.assertRaisesRegex(table_ci.ValidationError, "duplicate"):
            duplicated = table_ci.aggregate_project_reports(
                [root, lab, project("fixtures/engineering-lab", HASH_C)],
                revisions, trusted_pins(), "10.9", profile, "advisory", HASH_A, HASH_A,
                "fixtures/engineering-lab",
            )
            table_ci.select_candidate_project(
                duplicated, "fixtures/engineering-lab", SHA_B
            )
        stale = project("fixtures/engineering-lab", HASH_B)
        stale["candidate"]["revision"] = SHA_C
        with self.assertRaisesRegex(table_ci.ValidationError, "revision"):
            table_ci.aggregate_project_reports(
                [root, stale], revisions, trusted_pins(), "10.9", profile,
                "advisory", HASH_A, HASH_A, "fixtures/engineering-lab",
            )
        mixed_profile = project("fixtures/engineering-lab", HASH_B)
        mixed_profile["profile"]["player_build"] = 2051
        with self.assertRaisesRegex(table_ci.ValidationError, "profile"):
            table_ci.aggregate_project_reports(
                [root, mixed_profile], revisions, trusted_pins(), "10.9", profile,
                "advisory", HASH_A, HASH_A, "fixtures/engineering-lab",
            )

    def test_empty_rust_root_receipt_path_normalizes_and_selects_root(self):
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        profile = {"id": "windows-7328", "player_build": 7328, "platform": "windows"}
        raw = sample_report()
        raw["base"]["project_path"] = ""
        raw["candidate"]["project_path"] = ""

        report = table_ci.aggregate_project_reports(
            [raw],
            revisions,
            trusted_pins(),
            "10.9",
            profile,
            "advisory",
            HASH_A,
            HASH_A,
            ".",
        )

        self.assertEqual(report["projects"][0]["project_path"], ".")
        self.assertEqual(
            report["projects"][0]["builds"]["candidate"]["project_path"], "."
        )
        selected = table_ci.select_candidate_project(report, ".", SHA_B)
        self.assertEqual(selected["project_path"], ".")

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
            with self.assertRaisesRegex(table_ci.ValidationError, "manifest differs"):
                table_ci._candidate_output(
                    project, expected_sha256, expected_manifest_sha256=HASH_A
                )

    def test_sanitized_report_excludes_untrusted_paths_names_and_raw_script_text(self):
        revisions = table_ci.Revisions(
            "pull_request", SHA_A, SHA_B, SHA_C,
            "table-owner/table", "contributor/table", True, "refs/pull/17/merge",
        )
        raw = sample_report()
        raw["context"]["mandatory_evidence"][0]["detail"] = (
            "C:\\Users\\private\\scripts\\secret.vbs"
        )
        raw["context"]["external_inputs"].append(
            "C:\\Users\\private\\settings"
        )
        raw["context"]["mandatory_evidence"][0]["id"] = (
            "C:\\Users\\private\\evidence"
        )
        result = table_ci.sanitize_report(
            raw,
            revisions,
            trusted_pins(),
            "10.9",
            {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
            "advisory",
            HASH_A,
        )
        serialized = json.dumps(result)
        for secret in (
            "C:\\Users\\personal",
            "C:\\Users\\private",
            "private-object",
            "private-asset",
            "never include",
        ):
            self.assertNotIn(secret, serialized)
        self.assertEqual(result["native_changes"]["settings"][0]["percent_change"], 60.0)
        self.assertEqual(result["compatibility"]["new"], 0)
        self.assertEqual(result["event"]["merge_ref_sha"], SHA_C)
        self.assertEqual(result["context"]["id"], "deployment")
        self.assertEqual(
            result["context"]["mandatory_evidence"][0]["status"],
            "observed",
        )
        candidate_script = result["native_changes"]["effective_scripts"][1]
        self.assertEqual(candidate_script["origin"], "table_name")
        self.assertEqual(candidate_script["root_alias"], "application")
        self.assertEqual(candidate_script["search_step"], "application")

    def test_advisory_sanitizer_rejects_structurally_incomplete_ready_report(self):
        raw = sample_report()
        raw["effective_scripts"][1]["coverage_complete"] = False
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        with self.assertRaisesRegex(table_ci.ValidationError, "incomplete effective-script"):
            table_ci.sanitize_report(
                raw,
                revisions,
                trusted_pins(),
                "10.9",
                {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
                "advisory",
                HASH_A,
            )

    def test_release_context_cannot_authorize_without_approval_evidence(self):
        raw = sample_report()
        raw["context"]["id"] = "release"
        raw["context"]["mandatory_evidence"] = [
            {"id": "release-metadata", "status": "observed", "detail": "present"},
            {"id": "maintainer-approval", "status": "missing", "detail": "not approved"},
        ]
        revisions = table_ci.Revisions(
            "push", SHA_A, SHA_B, None,
            "table-owner/table", "table-owner/table", False, "refs/heads/main",
        )
        with self.assertRaisesRegex(table_ci.ValidationError, "approval evidence"):
            table_ci.sanitize_report(
                raw,
                revisions,
                trusted_pins(),
                "10.9",
                {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
                "advisory",
                HASH_A,
            )

    def test_fork_and_default_policy_block_candidate_upload(self):
        self.assertFalse(table_ci.should_publish_candidate("deny", False, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate("allow", True, "review_ready"))
        self.assertFalse(table_ci.should_publish_candidate("allow", False, "scope_drift"))
        self.assertTrue(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", True, True, "review_ready"
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "review_ready", "deployment", True, True, "incomplete_evidence"
        ))
        self.assertFalse(table_ci.should_publish_candidate(
            "allow", False, "incomplete_evidence", "deployment", True, True, "review_ready"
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
            with self.assertRaisesRegex(
                table_ci.ValidationError, "differs from the selected build receipt"
            ):
                table_ci.create_candidate_package(
                    root / "wrong-digest",
                    candidate,
                    report,
                    markdown,
                    project_root=root,
                    playtest_path=root / "PLAYTEST.md",
                    run_url="https://github.com/table-owner/table/actions/runs/456",
                    artifact_name=f"vpx-table-candidate-{SHA_B}",
                )
            self.assertFalse((root / "wrong-digest").exists())
            report["builds"]["candidate"]["output_sha256"] = hashlib.sha256(
                candidate.read_bytes()
            ).hexdigest()
            playtest = root / "PLAYTEST.md"
            playtest.write_text("# Generated control checklist\n", encoding="utf-8")
            with self.assertRaisesRegex(table_ci.ValidationError, "PLAYTEST.md is missing"):
                table_ci.create_candidate_package(
                    root / "missing-playtest",
                    candidate,
                    report,
                    markdown,
                    project_root=root,
                    playtest_path=root / "missing.md",
                    run_url="https://github.com/table-owner/table/actions/runs/456",
                    artifact_name=f"vpx-table-candidate-{SHA_B}",
                )
            self.assertFalse((root / "missing-playtest").exists())
            package = table_ci.create_candidate_package(
                root / "package",
                candidate,
                report,
                markdown,
                project_root=root,
                playtest_path=playtest,
                run_url="https://github.com/table-owner/table/actions/runs/456",
                artifact_name=f"vpx-table-candidate-{SHA_B}",
            )
            sums = (package / "SHA256SUMS.txt").read_text(encoding="ascii")
            self.assertIn(hashlib.sha256(candidate.read_bytes()).hexdigest(), sums)
            self.assertTrue((package / "candidate.vpx").is_file())
            self.assertTrue((package / "PLAYTEST.md").is_file())
            self.assertTrue((package / "build-receipts.json").is_file())
            self.assertTrue((package / "TESTER-HANDOFF.md").is_file())
            self.assertNotIn("generated.vpx", sums)

    def test_workspace_schema_declares_versioned_project_and_total_evidence(self):
        schema = json.loads(
            (table_ci.ROOT / "schemas" / "table-review-v2.schema.json").read_text(
                encoding="utf-8"
            )
        )
        self.assertEqual(schema["properties"]["schema_version"]["const"], 2)
        workspace = schema["$defs"]["Workspace"]["properties"]
        self.assertIn("candidate_project", workspace)
        self.assertIn("profile_totals", workspace)
        totals = schema["$defs"]["Totals"]["properties"]
        self.assertEqual(
            set(totals),
            {"findings", "modeled_changes", "scope_drift", "unknowns", "truncation"},
        )


if __name__ == "__main__":
    unittest.main()
