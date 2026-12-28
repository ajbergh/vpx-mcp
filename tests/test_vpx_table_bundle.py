import copy
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

from scripts import promote_table_bundle as bundle


ROOT = Path(__file__).resolve().parents[1]
SHA40 = "a" * 40
SHA256 = "b" * 64


def git(checkout: Path, *args: str) -> str:
    return subprocess.check_output(
        ["git", "-C", str(checkout), *args], text=True
    ).strip()


class TableBundleTests(unittest.TestCase):
    def synthetic_checkout(self, temp: str) -> tuple[Path, dict]:
        checkout = Path(temp) / "engine"
        checkout.mkdir()
        shutil.copy2(ROOT / "Cargo.lock", checkout / "Cargo.lock")
        (checkout / "scripts").mkdir()
        for name in bundle.REQUIRED_RUNTIME_FILES:
            shutil.copy2(ROOT / name, checkout / name)
        for name in ("data", ".github", "schemas"):
            shutil.copytree(ROOT / name, checkout / name)
        shutil.copytree(ROOT / "vendor" / "vpxtool", checkout / "vendor" / "vpxtool")

        git(checkout, "init", "-q")
        git(checkout, "config", "user.email", "bundle@example.invalid")
        git(checkout, "config", "user.name", "Bundle fixture")
        git(checkout, "add", ".")
        git(checkout, "commit", "-q", "-m", "synthetic merged engine")
        engine_revision = git(checkout, "rev-parse", "HEAD")
        lock_sha = bundle.normalized_lock_sha256(checkout / "Cargo.lock")
        catalog = hashlib.sha256(
            (checkout / "data" / "compatibility-rules-v2.json").read_bytes()
            + (checkout / "data" / "compatibility-detectors-v1.json").read_bytes()
        ).hexdigest()

        ci_pin_path = checkout / "scripts" / "vpx-table-ci-pins.json"
        ci_pin = json.loads(ci_pin_path.read_text(encoding="utf-8"))
        ci_pin["engine"]["revision"] = engine_revision
        ci_pin["engine"]["cargo_lock_sha256"] = lock_sha
        ci_pin["catalog_sha256"] = catalog
        ci_pin_path.write_text(json.dumps(ci_pin, indent=2) + "\n", encoding="utf-8")
        git(checkout, "add", "scripts/vpx-table-ci-pins.json")
        git(checkout, "commit", "-q", "-m", "synthetic workflow bundle")
        workflow_revision = git(checkout, "rev-parse", "HEAD")
        git(checkout, "update-ref", "refs/remotes/origin/main", engine_revision)

        candidate = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        candidate["bundle_revision"] = workflow_revision
        candidate["engine"]["revision"] = engine_revision
        candidate["engine"]["cargo_lock_sha256"] = lock_sha
        candidate["validation_workflow"]["revision"] = workflow_revision
        candidate["release_workflow"]["revision"] = workflow_revision
        candidate["catalog_sha256"] = catalog
        candidate["runtime_files"]["scripts/vpx-table-ci-pins.json"] = (
            bundle.normalized_source_sha256(ci_pin_path.read_bytes())
        )
        for relative in bundle.REQUIRED_RUNTIME_FILES:
            candidate["runtime_files"][relative] = bundle.normalized_source_sha256(
                (checkout / relative).read_bytes()
            )
        return checkout, candidate

    def synthetic_consumer(self, temp: str, repository: str) -> Path:
        checkout = Path(temp) / repository.rsplit("/", 1)[-1]
        checkout.mkdir()
        scripts = checkout / "scripts"
        scripts.mkdir()
        workflows = checkout / ".github" / "workflows"
        workflows.mkdir(parents=True)
        (workflows / "validate.yml").write_text(
            "jobs:\n  review:\n    uses: "
            "ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml@"
            "073859e67bf619c2ba9a3d359eea96dd53aca4b8\n",
            encoding="utf-8",
        )
        (workflows / "release.yml").write_text(
            "jobs:\n  release:\n    uses: "
            "ajbergh/vpx-mcp/.github/workflows/vpx-table-release.yml@"
            "073859e67bf619c2ba9a3d359eea96dd53aca4b8\n",
            encoding="utf-8",
        )
        (scripts / "trusted-pipeline.json").write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "workflow_repository": "ajbergh/vpx-mcp",
                    "workflow_revision": "073859e67bf619c2ba9a3d359eea96dd53aca4b8",
                    "release_workflow_revision": "073859e67bf619c2ba9a3d359eea96dd53aca4b8",
                    "target": "10.9",
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
        git(checkout, "init", "-q")
        git(checkout, "config", "user.email", "consumer@example.invalid")
        git(checkout, "config", "user.name", "Consumer fixture")
        git(checkout, "remote", "add", "origin", f"https://github.com/{repository}.git")
        git(checkout, "add", ".")
        git(checkout, "commit", "-q", "-m", "consumer baseline")
        git(
            checkout,
            "update-ref",
            "refs/remotes/origin/main",
            git(checkout, "rev-parse", "HEAD"),
        )
        return checkout

    def prepare_consumer(
        self,
        checkout: Path,
        consumer: str,
        candidate: dict,
        workflow_checkout: Path,
        binary: Path,
        write: bool = False,
    ) -> dict:
        with mock.patch.object(
            bundle,
            "verify_embedded_binary",
            return_value={"verified": True},
        ) as verify_binary:
            plan = bundle.prepare_consumer_pr(
                checkout,
                consumer,
                candidate,
                write,
                bundle_checkout=workflow_checkout,
                binary=binary,
            )
        verify_binary.assert_called_once_with(
            binary, candidate, workflow_checkout.resolve(strict=True)
        )
        return plan

    def test_promoted_bundle_checks_merged_engine_and_tracked_workflow_content(self):
        with tempfile.TemporaryDirectory() as temp:
            checkout, candidate = self.synthetic_checkout(temp)
            result = bundle.verify_bundle(checkout, candidate)
            self.assertEqual(result["engine_revision"], candidate["engine"]["revision"])
            self.assertEqual(
                result["cargo_lock_sha256"],
                candidate["engine"]["cargo_lock_sha256"],
            )
            self.assertEqual(result["vpxtool_backend"], "embedded")
            self.assertEqual(len(result["vpxtool_source_sha256"]), 64)

            binary = Path(temp) / "vpx-mcp.exe"
            binary.write_bytes(b"synthetic executable")
            with mock.patch.object(
                bundle.vpxtool_provenance, "verify_embedded", return_value={"verified": True}
            ) as verify:
                self.assertEqual(
                    bundle.verify_embedded_binary(binary, candidate, checkout),
                    {"verified": True},
                )
                verify.assert_called_once()

            wrong_lock = copy.deepcopy(candidate)
            wrong_lock["engine"]["cargo_lock_sha256"] = SHA256
            with self.assertRaisesRegex(bundle.BundleError, "Cargo.lock"):
                bundle.verify_bundle(checkout, wrong_lock)

            wrong_schema = copy.deepcopy(candidate)
            wrong_schema["schemas"]["table_review_workspace"] = "schemas/not-tracked.json"
            with self.assertRaisesRegex(bundle.BundleError, "absent"):
                bundle.verify_bundle(checkout, wrong_schema)

            wrong_runtime = copy.deepcopy(candidate)
            wrong_runtime["runtime_files"]["scripts/vpx_table_ci.py"] = SHA256
            with self.assertRaisesRegex(bundle.BundleError, "runtime file digest"):
                bundle.verify_bundle(checkout, wrong_runtime)

            wrong_engine = copy.deepcopy(candidate)
            wrong_engine["engine"]["revision"] = wrong_engine["bundle_revision"]
            with self.assertRaisesRegex(bundle.BundleError, "not merged into origin/main"):
                bundle.verify_bundle(checkout, wrong_engine)

            (checkout / "untracked.txt").write_text("dirty", encoding="utf-8")
            with self.assertRaisesRegex(bundle.BundleError, "dirty"):
                bundle.verify_bundle(checkout, candidate)

    def test_rollback_chain_crosses_embedded_to_external_backend(self):
        candidate = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        self.assertEqual(candidate["bundle_version"], "9")
        self.assertEqual(
            candidate["bundle_revision"],
            "f8bdc3018cd18118e3d0783f62a0b22a1d67c5f9",
        )
        self.assertEqual(
            candidate["engine"]["revision"],
            "7b249ac29f19bceaa6b837e3fab4f1b8d9f0a2d8",
        )
        self.assertEqual(candidate["previous"]["bundle_version"], "8")
        self.assertEqual(
            candidate["previous"]["bundle_revision"],
            "073859e67bf619c2ba9a3d359eea96dd53aca4b8",
        )
        current = bundle.rollback_plan(candidate)
        legacy = bundle.rollback_plan(candidate, "2")
        self.assertEqual(current["rollback_bundle_version"], "8")
        self.assertEqual(current["vpxtool_backend"], "embedded")
        self.assertEqual(legacy["rollback_bundle_version"], "2")
        self.assertEqual(legacy["vpxtool_backend"], "external")
        self.assertIn("windows_x64_archive_sha256", legacy["vpxtool"])
        self.assertEqual(legacy["publication"], "none")
        with self.assertRaisesRegex(bundle.BundleError, "not in the rollback chain"):
            bundle.rollback_plan(candidate, "1")

        incomplete = copy.deepcopy(candidate)
        del incomplete["previous"]["previous"]["previous"]["previous"]["previous"]["previous"]["vpxtool"][
            "windows_x64_archive_sha256"
        ]
        with self.assertRaisesRegex(bundle.BundleError, "archive digest"):
            bundle.validate_bundle(incomplete)

    def test_consumer_pr_plan_is_exact_reviewable_and_never_approves(self):
        for consumer in ("template", "example"):
            with tempfile.TemporaryDirectory() as temp:
                workflow_checkout, candidate = self.synthetic_checkout(temp)
                git(
                    workflow_checkout,
                    "update-ref",
                    "refs/remotes/origin/main",
                    candidate["bundle_revision"],
                )
                binary = Path(temp) / "vpx-mcp.exe"
                binary.write_bytes(b"synthetic engine binary")
                checkout = self.synthetic_consumer(temp, bundle.CONSUMERS[consumer])
                before = json.loads(
                    (checkout / "scripts" / "trusted-pipeline.json").read_text(
                        encoding="utf-8"
                    )
                )
                plan = self.prepare_consumer(
                    checkout, consumer, candidate, workflow_checkout, binary
                )
                self.assertTrue(plan["changed"])
                self.assertEqual(plan["before"], before)
                self.assertEqual(
                    plan["after"]["workflow_revision"],
                    candidate["validation_workflow"]["revision"],
                )
                self.assertEqual(
                    plan["after"]["release_workflow_revision"],
                    candidate["release_workflow"]["revision"],
                )
                self.assertEqual(
                    plan["callers_before"],
                    {
                        "validation_workflow": "073859e67bf619c2ba9a3d359eea96dd53aca4b8",
                        "release_workflow": "073859e67bf619c2ba9a3d359eea96dd53aca4b8",
                    },
                )
                self.assertEqual(
                    plan["callers_after"],
                    {
                        "validation_workflow": candidate["validation_workflow"]["revision"],
                        "release_workflow": candidate["release_workflow"]["revision"],
                    },
                )
                self.assertEqual(
                    {change["path"] for change in plan["file_changes"]},
                    {
                        "scripts/trusted-pipeline.json",
                        ".github/workflows/validate.yml",
                        ".github/workflows/release.yml",
                    },
                )
                self.assertEqual(plan["after"]["target"], "10.9")
                self.assertFalse(plan["automatic_approval"])
                self.assertFalse(plan["automatic_merge"])
                self.assertFalse(plan["automatic_publication"])
                self.assertIn("Cargo.lock", plan["pull_request"]["body"])
                self.assertEqual(before["workflow_revision"], "073859e67bf619c2ba9a3d359eea96dd53aca4b8")

                applied = self.prepare_consumer(
                    checkout, consumer, candidate, workflow_checkout, binary, write=True
                )
                self.assertTrue(applied["changed"])
                self.assertTrue((checkout / "scripts" / "trusted-pipeline.json").is_file())
                self.assertIn(
                    candidate["validation_workflow"]["revision"],
                    (checkout / ".github" / "workflows" / "validate.yml").read_text(
                        encoding="utf-8"
                    ),
                )
                self.assertIn(
                    candidate["release_workflow"]["revision"],
                    (checkout / ".github" / "workflows" / "release.yml").read_text(
                        encoding="utf-8"
                    ),
                )
                git(
                    checkout,
                    "add",
                    "scripts/trusted-pipeline.json",
                    ".github/workflows/validate.yml",
                    ".github/workflows/release.yml",
                )
                git(checkout, "commit", "-q", "-m", "pin candidate workflow")
                git(
                    checkout,
                    "update-ref",
                    "refs/remotes/origin/main",
                    git(checkout, "rev-parse", "HEAD"),
                )
                self.assertFalse(
                    self.prepare_consumer(
                        checkout, consumer, candidate, workflow_checkout, binary
                    )["changed"]
                )

    def test_consumer_plan_rejects_unknown_origin_and_stale_pins(self):
        with tempfile.TemporaryDirectory() as temp:
            workflow_checkout, candidate = self.synthetic_checkout(temp)
            git(
                workflow_checkout,
                "update-ref",
                "refs/remotes/origin/main",
                candidate["bundle_revision"],
            )
            binary = Path(temp) / "vpx-mcp.exe"
            binary.write_bytes(b"synthetic engine binary")
            checkout = self.synthetic_consumer(
                temp, bundle.CONSUMERS["template"]
            )
            with self.assertRaisesRegex(bundle.BundleError, "origin"):
                self.prepare_consumer(
                    checkout, "example", candidate, workflow_checkout, binary
                )

        with tempfile.TemporaryDirectory() as temp:
            workflow_checkout, candidate = self.synthetic_checkout(temp)
            git(
                workflow_checkout,
                "update-ref",
                "refs/remotes/origin/main",
                candidate["bundle_revision"],
            )
            binary = Path(temp) / "vpx-mcp.exe"
            binary.write_bytes(b"synthetic engine binary")
            checkout = self.synthetic_consumer(
                temp, bundle.CONSUMERS["template"]
            )
            pin_path = checkout / "scripts" / "trusted-pipeline.json"
            pins = json.loads(pin_path.read_text(encoding="utf-8"))
            pins["workflow_revision"] = SHA40
            pin_path.write_text(json.dumps(pins, indent=2) + "\n", encoding="utf-8")
            validate_path = checkout / ".github" / "workflows" / "validate.yml"
            validate_path.write_text(
                validate_path.read_text(encoding="utf-8").replace(
                    "073859e67bf619c2ba9a3d359eea96dd53aca4b8", SHA40
                ),
                encoding="utf-8",
            )
            git(
                checkout,
                "add",
                "scripts/trusted-pipeline.json",
                ".github/workflows/validate.yml",
            )
            git(checkout, "commit", "-q", "-m", "stale pin fixture")
            git(
                checkout,
                "update-ref",
                "refs/remotes/origin/main",
                git(checkout, "rev-parse", "HEAD"),
            )
            with self.assertRaisesRegex(bundle.BundleError, "rollback workflow"):
                self.prepare_consumer(
                    checkout, "template", candidate, workflow_checkout, binary
                )

        with tempfile.TemporaryDirectory() as temp:
            workflow_checkout, candidate = self.synthetic_checkout(temp)
            git(
                workflow_checkout,
                "update-ref",
                "refs/remotes/origin/main",
                candidate["bundle_revision"],
            )
            binary = Path(temp) / "vpx-mcp.exe"
            binary.write_bytes(b"synthetic engine binary")
            checkout = self.synthetic_consumer(
                temp, bundle.CONSUMERS["template"]
            )
            (checkout / "local-change.txt").write_text("not main", encoding="utf-8")
            git(checkout, "add", "local-change.txt")
            git(checkout, "commit", "-q", "-m", "diverged consumer checkout")
            with self.assertRaisesRegex(
                bundle.BundleError, "not at the current origin/main"
            ):
                self.prepare_consumer(
                    checkout, "template", candidate, workflow_checkout, binary
                )

    def test_consumer_plan_requires_verified_bundle_before_writing(self):
        with tempfile.TemporaryDirectory() as temp:
            workflow_checkout, candidate = self.synthetic_checkout(temp)
            binary = Path(temp) / "vpx-mcp.exe"
            binary.write_bytes(b"synthetic engine binary")
            checkout = self.synthetic_consumer(
                temp, bundle.CONSUMERS["template"]
            )
            pin_path = checkout / "scripts" / "trusted-pipeline.json"
            before = pin_path.read_bytes()
            with self.assertRaisesRegex(
                bundle.BundleError, "workflow bundle revision is not merged"
            ):
                self.prepare_consumer(
                    checkout,
                    "template",
                    candidate,
                    workflow_checkout,
                    binary,
                    write=True,
                )
            self.assertEqual(pin_path.read_bytes(), before)
            git(
                workflow_checkout,
                "update-ref",
                "refs/remotes/origin/main",
                candidate["bundle_revision"],
            )
            invalid = copy.deepcopy(candidate)
            invalid["runtime_files"]["scripts/vpx_table_ci.py"] = SHA256
            with self.assertRaisesRegex(bundle.BundleError, "runtime file digest"):
                self.prepare_consumer(
                    checkout,
                    "template",
                    invalid,
                    workflow_checkout,
                    binary,
                    write=True,
                )
            self.assertEqual(pin_path.read_bytes(), before)

    def test_consumer_origin_matching_is_exact(self):
        for remote in (
            "https://github.com/ajbergh/vpx-table-template.git",
            "git@github.com:ajbergh/vpx-table-template.git",
            "ssh://git@github.com/ajbergh/vpx-table-template.git",
        ):
            with self.subTest(remote=remote):
                self.assertTrue(
                    bundle.remote_matches_repository(
                        remote, "ajbergh/vpx-table-template"
                    )
                )
        for remote in (
            "https://github.com.evil/ajbergh/vpx-table-template.git",
            "https://github.com/other/vpx-table-template.git",
            "https://github.com/ajbergh/vpx-table-template.git.evil",
            "https://user:token@github.com/ajbergh/vpx-table-template.git",
            "git@github.com:ajbergh/vpx-table-template.git.evil",
        ):
            with self.subTest(remote=remote):
                self.assertFalse(
                    bundle.remote_matches_repository(
                        remote, "ajbergh/vpx-table-template"
                    )
                )

    def test_consumer_plan_rejects_mixed_or_duplicate_workflow_callers_before_writing(self):
        for duplicate in (False, True):
            with tempfile.TemporaryDirectory() as temp:
                workflow_checkout, candidate = self.synthetic_checkout(temp)
                git(
                    workflow_checkout,
                    "update-ref",
                    "refs/remotes/origin/main",
                    candidate["bundle_revision"],
                )
                binary = Path(temp) / "vpx-mcp.exe"
                binary.write_bytes(b"synthetic engine binary")
                checkout = self.synthetic_consumer(
                    temp, bundle.CONSUMERS["template"]
                )
                caller_path = checkout / ".github" / "workflows" / "validate.yml"
                caller = caller_path.read_bytes()
                if duplicate:
                    caller_path.write_bytes(caller + caller)
                else:
                    caller_path.write_bytes(caller.replace(b"073859e6", b"aaaaaaaa"))
                git(checkout, "add", ".github/workflows/validate.yml")
                git(checkout, "commit", "-q", "-m", "invalid caller fixture")
                git(
                    checkout,
                    "update-ref",
                    "refs/remotes/origin/main",
                    git(checkout, "rev-parse", "HEAD"),
                )
                before = {
                    relative: (checkout / relative).read_bytes()
                    for relative in (
                        "scripts/trusted-pipeline.json",
                        ".github/workflows/validate.yml",
                        ".github/workflows/release.yml",
                    )
                }
                expected = "exactly one immutable workflow pin" if duplicate else "differ"
                with self.assertRaisesRegex(bundle.BundleError, expected):
                    self.prepare_consumer(
                        checkout,
                        "template",
                        candidate,
                        workflow_checkout,
                        binary,
                        write=True,
                    )
                for relative, content in before.items():
                    self.assertEqual((checkout / relative).read_bytes(), content)


if __name__ == "__main__":
    unittest.main()
