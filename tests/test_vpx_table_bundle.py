import copy
import json
from pathlib import Path
import tempfile
import unittest

from scripts import promote_table_bundle as bundle


ROOT = Path(__file__).resolve().parents[1]
SHA40 = "a" * 40
SHA256 = "b" * 64


class TableBundleTests(unittest.TestCase):
    def test_promoted_bundle_matches_main_checkout_and_catalog(self):
        loaded = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        with tempfile.TemporaryDirectory() as temp:
            checkout = Path(temp)
            result = bundle.verify_bundle(ROOT, loaded)
            self.assertEqual(result["engine_revision"], "a1e36d9a12bc4d2f1444ef88740daeef891dc1e4")
            self.assertEqual(result["cargo_lock_sha256"], loaded["engine"]["cargo_lock_sha256"])
            self.assertEqual(result["catalog_sha256"], loaded["catalog_sha256"])

    def test_digest_mismatch_mixed_revision_and_rollback_fail_closed(self):
        loaded = bundle.load_bundle(ROOT / "scripts" / "vpx-table-bundle.json")
        altered = copy.deepcopy(loaded)
        altered["engine"]["cargo_lock_sha256"] = SHA256
        with self.assertRaisesRegex(bundle.BundleError, "Cargo.lock"):
            bundle.verify_bundle(ROOT, altered)

        mixed = copy.deepcopy(loaded)
        mixed["release_workflow"]["revision"] = SHA40
        with self.assertRaisesRegex(bundle.BundleError, "mixed"):
            bundle.validate_bundle(mixed)

        rollback = bundle.rollback_plan(loaded)
        self.assertFalse(rollback["publication"] != "none")
        self.assertIn("validation_workflow_revision", rollback)


if __name__ == "__main__":
    unittest.main()
