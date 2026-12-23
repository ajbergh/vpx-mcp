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


class TableBundleTests(unittest.TestCase):
    def synthetic_checkout(self, temp):
        checkout = Path(temp)
        shutil.copy2(ROOT / "Cargo.lock", checkout / "Cargo.lock")
        scripts = checkout / "scripts"
        scripts.mkdir()
        for name in ("vpx-table-ci-pins.json", "vpxtool-pin.json"):
            shutil.copy2(ROOT / "scripts" / name, scripts / name)
        (checkout / "data").mkdir()
        for name in ("compatibility-rules-v2.json", "compatibility-detectors-v1.json"):
            shutil.copy2(ROOT / "data" / name, checkout / "data" / name)
        for section in (
            ".github/workflows/vpx-table-ci.yml",
            ".github/workflows/vpx-table-release.yml",
        ):
            destination = checkout / section
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / section, destination)
        for name in (
            "schemas/build-receipt-v2.schema.json",
            "schemas/table-review-v1.schema.json",
            "schemas/table-release-v1.schema.json",
        ):
            destination = checkout / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, destination)
        subprocess.run(["git", "init", "-q", str(checkout)], check=True)
        subprocess.run(["git", "-C", str(checkout), "config", "user.email", "bundle@example.invalid"], check=True)
        subprocess.run(["git", "-C", str(checkout), "config", "user.name", "Bundle fixture"], check=True)
        subprocess.run(["git", "-C", str(checkout), "add", "."], check=True)
        subprocess.run(["git", "-C", str(checkout), "commit", "-q", "-m", "bundle fixture"], check=True)
        revision = subprocess.check_output(
            ["git", "-C", str(checkout), "rev-parse", "HEAD"], text=True
        ).strip()
        catalog = hashlib.sha256(
            (checkout / "data" / "compatibility-rules-v2.json").read_bytes()
            + (checkout / "data" / "compatibility-detectors-v1.json").read_bytes()
        ).hexdigest()
        lock = bundle.normalized_lock_sha256(checkout / "Cargo.lock")
        ci_pin_path = scripts / "vpx-table-ci-pins.json"
        ci_pin = json.loads(ci_pin_path.read_text(encoding="utf-8"))
        ci_pin["engine"]["revision"] = revision
        ci_pin["engine"]["cargo_lock_sha256"] = lock
        ci_pin["catalog_sha256"] = catalog
        ci_pin_path.write_text(json.dumps(ci_pin, indent=2) + "\n", encoding="utf-8")
        return checkout, revision

    def test_promoted_bundle_matches_main_checkout_and_catalog(self):
        loaded = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        with tempfile.TemporaryDirectory() as temp:
            checkout, revision = self.synthetic_checkout(temp)
            loaded["bundle_revision"] = revision
            loaded["engine"]["revision"] = revision
            loaded["validation_workflow"]["revision"] = revision
            loaded["release_workflow"]["revision"] = revision
            loaded["engine"]["cargo_lock_sha256"] = bundle.normalized_lock_sha256(checkout / "Cargo.lock")
            loaded["catalog_sha256"] = bundle.sha256(checkout / "data" / "compatibility-rules-v2.json")
            catalog = hashlib.sha256(
                (checkout / "data" / "compatibility-rules-v2.json").read_bytes()
                + (checkout / "data" / "compatibility-detectors-v1.json").read_bytes()
            ).hexdigest()
            loaded["catalog_sha256"] = catalog
            with mock.patch.object(bundle, "git_clean", lambda _checkout: None), mock.patch.object(
                bundle, "git_head", lambda _checkout: revision
            ):
                result = bundle.verify_bundle(checkout, loaded)
            self.assertEqual(result["engine_revision"], revision)
            self.assertEqual(result["cargo_lock_sha256"], loaded["engine"]["cargo_lock_sha256"])
            self.assertEqual(result["catalog_sha256"], loaded["catalog_sha256"])

    def test_digest_mismatch_mixed_revision_and_rollback_fail_closed(self):
        loaded = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        with tempfile.TemporaryDirectory() as temp:
            checkout, revision = self.synthetic_checkout(temp)
            altered = copy.deepcopy(loaded)
            altered["bundle_revision"] = revision
            altered["engine"]["revision"] = revision
            altered["validation_workflow"]["revision"] = revision
            altered["release_workflow"]["revision"] = revision
            altered["engine"]["cargo_lock_sha256"] = SHA256
            altered["catalog_sha256"] = hashlib.sha256(
                (checkout / "data" / "compatibility-rules-v2.json").read_bytes()
                + (checkout / "data" / "compatibility-detectors-v1.json").read_bytes()
            ).hexdigest()
            with self.assertRaisesRegex(bundle.BundleError, "Cargo.lock"):
                with mock.patch.object(bundle, "git_clean", lambda _checkout: None), mock.patch.object(
                    bundle, "git_head", lambda _checkout: revision
                ):
                    bundle.verify_bundle(checkout, altered)

        mixed = copy.deepcopy(loaded)
        mixed["release_workflow"]["revision"] = SHA40
        with self.assertRaisesRegex(bundle.BundleError, "mixed"):
            bundle.validate_bundle(mixed)

        rollback = bundle.rollback_plan(loaded)
        self.assertFalse(rollback["publication"] != "none")
        self.assertEqual(rollback["rollback_bundle_version"], loaded["previous"]["bundle_version"])
        self.assertIn("validation_workflow_revision", rollback)
        self.assertIn("catalog_sha256", rollback)
        self.assertIn("vpxtool", rollback)
        self.assertIn("schemas", rollback)

        incomplete_rollback = copy.deepcopy(loaded)
        del incomplete_rollback["previous"]["bundle_version"]
        with self.assertRaisesRegex(bundle.BundleError, "previous bundle_version"):
            bundle.validate_bundle(incomplete_rollback)


if __name__ == "__main__":
    unittest.main()
