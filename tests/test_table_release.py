"""Tests for reusable table release workflow, manifest, gating, and dry-run packaging."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile

from scripts import vpx_table_ci as table_ci
from scripts import vpx_table_release as table_release


ROOT = Path(__file__).resolve().parents[1]
SHA_A = "a" * 40
SHA_B = "b" * 40
SHA_C = "c" * 40
HASH_A = "a" * 64
HASH_B = "b" * 64
HASH_C = "c" * 64
HASH_D = "d" * 64
HASH_E = "e" * 64


def write_project_fixture(root: Path, commit_sha: str, output_sha: str = HASH_D, tree_sha: str = HASH_E):
    proj = root / "table-repo"
    (proj / "src" / "table").mkdir(parents=True)
    (proj / "release").mkdir(parents=True)
    (proj / "vpx-project.toml").write_text(
        """[project]
name = "Generated Demo"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Generated Demo.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
""",
        encoding="utf-8",
    )
    (proj / "src" / "table" / "script.vbs").write_text("Option Explicit\r\n", encoding="utf-8")
    (proj / "CREDITS.md").write_text("# Credits\nGenerated fixture only.\n", encoding="utf-8")
    (proj / "secret.rom").write_bytes(b"NOPE")
    release_meta = {
        "schema_version": 1,
        "version": "1.0.0",
        "credits": [
            {"name": "Fixture Author", "role": "Author", "attribution": "Generated test fixture"}
        ],
        "rights": {
            "license": "MIT",
            "redistribution_authorized": True,
            "third_party_cleared": True,
            "roms_excluded": True,
            "authorization_reference": "Generated fixture under repository MIT license",
        },
        "dependencies": [
            {
                "name": "VPX 10.9",
                "kind": "player",
                "version_or_constraint": ">=10.9.0-7328",
                "optional": False,
                "note": "Explicit desktop target",
            }
        ],
        "manual_evidence": [
            {
                "tester_role": "Secondary tester",
                "environment": "Windows desktop",
                "player_build": 7328,
                "platform": "windows",
                "reviewed_commit_sha": commit_sha,
                "reviewed_output_sha256": output_sha,
                "reviewed_extracted_tree_sha256": tree_sha,
                "result": "pass",
                "notes": "Verified static build and checksums",
            }
        ],
        "known_limitations": [
            "Generated blank fixture only; no gameplay content."
        ],
        "allowlisted_docs": ["CREDITS.md"],
    }
    (proj / "release" / "table-release.json").write_text(
        json.dumps(release_meta, indent=2), encoding="utf-8"
    )
    return proj, release_meta


class TableReleaseTests(unittest.TestCase):
    def test_receipt_must_name_the_verified_backend(self):
        tools = table_ci.VerifiedTools(Path("vpx-mcp.exe"), HASH_A)
        evidence = {"toolchain": {
            "vpxtool_version": "0.40.6",
            "vpx_mcp": {"sha256": HASH_A},
            "vpxtool": {"sha256": HASH_B},
        }}
        with self.assertRaisesRegex(table_release.ReleaseError, "differs from the verified"):
            table_release.verify_build_toolchain(evidence, tools, "0.40.6")
        evidence["toolchain"]["vpxtool"]["sha256"] = HASH_A
        table_release.verify_build_toolchain(evidence, tools, "0.40.6")

    def setUp(self):
        self.workflow_ref = f"ajbergh/vpx-mcp/.github/workflows/vpx-table-release.yml@{SHA_C}"

    def test_release_context_refuses_pr_branch_mismatch_and_requires_immutable_pin(self):
        ctx = table_release.resolve_release_context(
            "workflow_dispatch", {}, SHA_A, "refs/heads/main", "owner/table",
            self.workflow_ref, SHA_C, "1.0.0", "main", SHA_A, False,
        )
        self.assertFalse(ctx.publish_requested)
        self.assertEqual(ctx.tag, "v1.0.0")

        with self.assertRaisesRegex(table_release.ReleaseError, "pull_request"):
            table_release.resolve_release_context(
                "pull_request", {"pull_request": {}}, SHA_A, "refs/pull/1/merge",
                "owner/table", self.workflow_ref, SHA_C, "1.0.0", "main", "", False,
            )
        with self.assertRaisesRegex(table_release.ReleaseError, "pinned"):
            table_release.resolve_release_context(
                "workflow_dispatch", {}, SHA_A, "refs/heads/main", "owner/table",
                "ajbergh/vpx-mcp/.github/workflows/vpx-table-release.yml@main",
                SHA_C, "1.0.0", "main", "", False,
            )
        with self.assertRaisesRegex(table_release.ReleaseError, "approved-revision"):
            table_release.resolve_release_context(
                "workflow_dispatch", {}, SHA_A, "refs/heads/main", "owner/table",
                self.workflow_ref, SHA_C, "1.0.0", "main", SHA_B, False,
            )

    def test_refuses_unmerged_commit_dirty_checkout_and_reused_tag(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp) / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True)
            subprocess.run(["git", "-C", str(repo), "config", "user.email", "ci@example.invalid"], check=True)
            subprocess.run(["git", "-C", str(repo), "config", "user.name", "CI"], check=True)
            (repo / "README.md").write_text("base\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(repo), "add", "."], check=True)
            subprocess.run(["git", "-C", str(repo), "commit", "-q", "-m", "base"], check=True)
            main_sha = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip()

            # Create an unmerged branch commit.
            subprocess.run(["git", "-C", str(repo), "checkout", "-q", "-b", "feature/unmerged"], check=True)
            (repo / "README.md").write_text("unmerged\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(repo), "commit", "-qam", "unmerged"], check=True)
            unmerged_sha = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip()

            with self.assertRaisesRegex(table_release.ReleaseError, "unmerged"):
                table_release.verify_merged_and_unused_tag(
                    repo, unmerged_sha, "main", "v1.0.0", check_remote=False
                )

            subprocess.run(["git", "-C", str(repo), "checkout", "-q", "main"], check=True)
            table_release.verify_merged_and_unused_tag(
                repo, main_sha, "main", "v1.0.0", remote_tags=set(), existing_releases=set(), check_remote=False
            )
            with self.assertRaisesRegex(table_release.ReleaseError, "reused tag"):
                table_release.verify_merged_and_unused_tag(
                    repo, main_sha, "main", "v1.0.0", remote_tags={"v1.0.0"}, check_remote=False
                )
            with self.assertRaisesRegex(table_release.ReleaseError, "reused release"):
                table_release.verify_merged_and_unused_tag(
                    repo, main_sha, "main", "v1.0.0", remote_tags=set(), existing_releases={"v1.0.0"}, check_remote=False
                )

            # Dirty checkout is refused.
            (repo / "untracked.txt").write_text("dirty\n", encoding="utf-8")
            with self.assertRaisesRegex(table_release.ReleaseError, "dirty"):
                table_release.verify_merged_and_unused_tag(
                    repo, main_sha, "main", "v1.0.0", remote_tags=set(), check_remote=False
                )

    def test_refuses_missing_rights_unauthorized_files_and_stale_signoff(self):
        with tempfile.TemporaryDirectory() as temp:
            proj, meta = write_project_fixture(Path(temp), SHA_A)
            # Missing rights
            bad_rights = json.loads(json.dumps(meta))
            bad_rights["rights"]["redistribution_authorized"] = False
            (proj / "release" / "table-release.json").write_text(json.dumps(bad_rights), encoding="utf-8")
            with self.assertRaisesRegex(table_release.ReleaseError, "missing rights"):
                table_release.load_release_metadata(proj, "release/table-release.json", "1.0.0", "10.9", SHA_A)

            # Unauthorized file (ROM) in allowlisted_docs
            bad_doc = json.loads(json.dumps(meta))
            bad_doc["allowlisted_docs"] = ["secret.rom"]
            (proj / "release" / "table-release.json").write_text(json.dumps(bad_doc), encoding="utf-8")
            with self.assertRaisesRegex(table_release.ReleaseError, "unauthorized"):
                table_release.load_release_metadata(proj, "release/table-release.json", "1.0.0", "10.9", SHA_A)

            # Stale sign-off (wrong commit SHA)
            stale_commit = json.loads(json.dumps(meta))
            stale_commit["manual_evidence"][0]["reviewed_commit_sha"] = SHA_B
            (proj / "release" / "table-release.json").write_text(json.dumps(stale_commit), encoding="utf-8")
            with self.assertRaisesRegex(table_release.ReleaseError, "stale sign-off"):
                table_release.load_release_metadata(proj, "release/table-release.json", "1.0.0", "10.9", SHA_A)

            # Unexpected field in release metadata is refused
            extra_field = json.loads(json.dumps(meta))
            extra_field["unexpected_tamper"] = True
            (proj / "release" / "table-release.json").write_text(json.dumps(extra_field), encoding="utf-8")
            with self.assertRaisesRegex(table_release.ReleaseError, "unexpected fields"):
                table_release.load_release_metadata(proj, "release/table-release.json", "1.0.0", "10.9", SHA_A)

            # Valid metadata loaded, then stale sign-off output SHA checked against rebuilt artifact
            (proj / "release" / "table-release.json").write_text(json.dumps(meta), encoding="utf-8")
            loaded, _, _ = table_release.load_release_metadata(proj, "release/table-release.json", "1.0.0", "10.9", SHA_A)
            with self.assertRaisesRegex(table_release.ReleaseError, "stale sign-off"):
                table_release.verify_manual_signoff_against_artifact(
                    loaded["manual_evidence"], HASH_C, HASH_E, True, False
                )

    def test_approval_refuses_tampering_and_handles_changed_rebuild_hash_via_equivalence(self):
        dry = table_release.evaluate_publication_approval(
            "deny", "", False, "1.0.0", SHA_A, HASH_A, HASH_B, HASH_C, HASH_D, HASH_E
        )
        self.assertEqual(dry["mode"], "dry_run")
        self.assertFalse(dry["authorized"])

        approval = {
            "schema_version": 1,
            "release_version": "1.0.0",
            "commit_sha": SHA_A,
            "source_sha256": HASH_A,
            "manifest_sha256": HASH_B,
            "embedded_script_sha256": HASH_C,
            "output_sha256": HASH_D,
            "approved_by": "maintainer",
        }
        # Policy deny blocks publication even with approval JSON
        with self.assertRaisesRegex(table_release.ReleaseError, "VPX_TABLE_RELEASE_POLICY"):
            table_release.evaluate_publication_approval(
                "deny", json.dumps(approval), True, "1.0.0", SHA_A, HASH_A, HASH_B, HASH_C, HASH_D, HASH_E
            )

        # Exact hash match authorizes
        exact = table_release.evaluate_publication_approval(
            "allow", json.dumps(approval), True, "1.0.0", SHA_A, HASH_A, HASH_B, HASH_C, HASH_D, HASH_E
        )
        self.assertTrue(exact["authorized"])
        self.assertFalse(exact["equivalence_used"])

        # Changed rebuild hash without proven equivalence is refused
        changed_output = "f" * 64
        with self.assertRaisesRegex(table_release.ReleaseError, "changed rebuild hash"):
            table_release.evaluate_publication_approval(
                "allow", json.dumps(approval), True, "1.0.0", SHA_A, HASH_A, HASH_B, HASH_C, changed_output, HASH_E
            )

        # Changed rebuild hash WITH explicit proven equivalence on matching extracted_tree_sha256 is allowed
        equiv_approval = {
            **approval,
            "allow_proven_equivalence": True,
            "approved_extracted_tree_sha256": HASH_E,
        }
        equiv = table_release.evaluate_publication_approval(
            "allow", json.dumps(equiv_approval), True, "1.0.0", SHA_A, HASH_A, HASH_B, HASH_C, changed_output, HASH_E
        )
        self.assertTrue(equiv["authorized"])
        self.assertTrue(equiv["equivalence_used"])

    def test_release_publication_requires_complete_effective_script_evidence(self):
        table_release.require_effective_script_coverage(
            {"coverage_complete": False},
            publish_requested=False,
        )
        with self.assertRaisesRegex(table_release.ReleaseError, "effective-script coverage"):
            table_release.require_effective_script_coverage(
                {"coverage_complete": False},
                publish_requested=True,
            )

    def test_release_publication_requires_every_compatibility_check(self):
        incomplete = {
            "complete": False,
            "profiles": [{
                "snapshot": {"checks": [{"status": "incomplete"}]},
                "scripts": {"coverage_complete": True},
            }],
        }
        table_release.require_complete_release_compatibility(
            incomplete, publish_requested=False
        )
        with self.assertRaisesRegex(table_release.ReleaseError, "static compatibility"):
            table_release.require_complete_release_compatibility(
                incomplete, publish_requested=True
            )
        complete = {
            "complete": True,
            "profiles": [{
                "snapshot": {"checks": [{"status": "complete"}]},
                "scripts": {"coverage_complete": True},
            }],
        }
        table_release.require_complete_release_compatibility(
            complete, publish_requested=True
        )

    def test_dry_run_package_allowlist_checksums_and_extraction_verification(self):
        with tempfile.TemporaryDirectory() as temp:
            tmp = Path(temp)
            proj, _ = write_project_fixture(tmp, SHA_A)
            loaded, meta_sha, docs = table_release.load_release_metadata(
                proj, "release/table-release.json", "1.0.0", "10.9", SHA_A
            )
            candidate = tmp / "candidate.vpx"
            candidate.write_bytes(b"generated-vpx-bytes")
            cand_sha = table_ci.file_digest(candidate)
            prov = tmp / "provenance.json"
            prov.write_text(json.dumps({"schema_version": 2, "producer": "vpx-mcp"}), encoding="utf-8")
            prov_sha = table_ci.file_digest(prov)

            manifest = {
                "schema_version": 1,
                "release_version": "1.0.0",
                "tag": "v1.0.0",
                "commit": {"sha": SHA_A, "default_branch": "main", "merged_on_default_branch": True},
                "project": {"name": "Generated Demo", "version": "1.0.0", "target": "10.9", "path": "."},
                "inputs": {
                    "manifest_sha256": HASH_A,
                    "source_sha256": HASH_B,
                    "source_file_count": 2,
                    "source_total_bytes": 32,
                    "embedded_script_sha256": HASH_C,
                    "release_metadata_sha256": meta_sha,
                },
                "output": {
                    "filename": "candidate.vpx",
                    "sha256": cand_sha,
                    "bytes": candidate.stat().st_size,
                    "extracted_tree_sha256": HASH_E,
                    "build_receipt_sha256": prov_sha,
                },
                "toolchain": {
                    "engine_repository": "ajbergh/vpx-mcp",
                    "engine_revision": SHA_A,
                    "engine_sha256": HASH_A,
                    "vpxtool_version": "0.40.6",
                    "vpxtool_revision": SHA_B,
                    "vpxtool_sha256": HASH_A,
                    "rust_toolchain": "1.100.1",
                },
                "rules": {"catalog_sha256": HASH_B, "ruleset": "vpx-script-locator-v1"},
                "effective_script": {
                    "profile": {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
                    "embedded_sha256": HASH_C,
                    "selected_sha256": HASH_C,
                    "selected_bytes": 12,
                    "origin": "embedded",
                    "root_alias": None,
                    "search_step": None,
                    "search_policy_sha256": HASH_A,
                    "inventory_sha256": HASH_B,
                    "coverage_complete": True,
                    "deployment_manifest_sha256": HASH_D,
                    "root_evidence": [
                        {
                            "role": "application", "alias": "application", "status": "observed",
                            "inventory_sha256": HASH_A, "script_count": 1, "total_bytes": 12,
                        },
                        {
                            "role": "preferences", "alias": "preferences", "status": "observed",
                            "inventory_sha256": HASH_B, "script_count": 1, "total_bytes": 12,
                        },
                    ],
                    "deployment_roots": {
                        "application": {
                            "status": "observed", "inventory_sha256": HASH_A,
                            "script_count": 1, "total_bytes": 12,
                        },
                        "preferences": {
                            "status": "observed", "inventory_sha256": HASH_B,
                            "script_count": 1, "total_bytes": 12,
                        },
                    },
                },
                "credits": loaded["credits"],
                "rights": loaded["rights"],
                "dependencies": loaded["dependencies"],
                "compatibility": {
                    "counts": {"new": 0, "existing": 0, "resolved": 0, "unassessed": 0},
                    "rules_catalog_sha256": HASH_B,
                    "checks_with_gaps": 0,
                    "complete": True,
                },
                "manual_evidence": loaded["manual_evidence"],
                "known_limitations": loaded["known_limitations"],
                "approval": {"mode": "dry_run", "authorized": False, "equivalence_used": False, "approved_by": None},
                "packaged_files": [],
            }

            dist_dir = tmp / "dist"
            archive, checksum = table_release.package_and_verify_release(
                dist_dir,
                "generated-demo",
                candidate,
                prov,
                {"schema_version": 1, "counts": manifest["compatibility"]["counts"]},
                {"schema_version": 1, "commit_sha": SHA_A},
                manifest,
                docs,
                Path("nonexistent-vpxtool"),
            )
            self.assertTrue(archive.is_file() and checksum.is_file())
            with zipfile.ZipFile(archive, "r") as zf:
                names = set(zf.namelist())
            self.assertEqual(
                names,
                {
                    "candidate.vpx",
                    "compatibility.json",
                    "deployment.json",
                    "provenance.json",
                    "release-manifest.json",
                    "RELEASE_NOTES.md",
                    "CREDITS.md",
                    "SHA256SUMS.txt",
                },
            )
            self.assertNotIn("secret.rom", names)

            # Verify release-manifest.json matches schemas/table-release-v1.schema.json required fields.
            schema = json.loads((ROOT / "schemas" / "table-release-v1.schema.json").read_text(encoding="utf-8"))
            self.assertEqual(set(schema["required"]), set(manifest.keys()))

    def test_workflow_pins_actions_by_sha_and_keeps_engine_release_separate(self):
        table_rel = (ROOT / ".github" / "workflows" / "vpx-table-release.yml").read_text(encoding="utf-8")
        engine_rel = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        self.assertNotEqual(table_rel, engine_rel)
        self.assertIn("default: false", table_rel)
        self.assertIn("contents: read", table_rel)
        for line in table_rel.splitlines():
            if "uses:" in line:
                self.assertRegex(line, r"@[0-9a-f]{40}\b")


if __name__ == "__main__":
    unittest.main()
