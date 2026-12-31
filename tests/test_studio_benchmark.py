import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import studio_benchmark as benchmark


def row(trial, workers, wall, *, outcome="accepted"):
    return {
        "trial": trial,
        "workers": workers,
        "evidence_class": benchmark.EVIDENCE_CLASS,
        "started_at": f"2026-12-{trial:02d}T10:00:00Z",
        "ended_at": f"2026-12-{trial:02d}T11:00:00Z",
        "outcome": outcome,
        "fixture_sha256": "b" * 64,
        "candidate_sha256": "a" * 64 if outcome == "accepted" else None,
        "wall_seconds": wall,
        "accepted_candidate_wall_seconds": wall if outcome == "accepted" else None,
        "integration_seconds": 4.0,
        "task_queue_seconds": 5.0,
        "render_queue_seconds": 6.0,
        "player_queue_seconds": 7.0,
        "tokens": 1000,
        "retries": 0,
        "integration_errors": 0,
        "manual_correction_minutes": 0.0,
        "failure_code": None if outcome == "accepted" else "worker_error",
        "gates": {gate: "pass" for gate in benchmark.GATES},
    }


class StudioBenchmarkTests(unittest.TestCase):
    def test_schedule_rotates_order_and_pairs_three_trials(self):
        schedule = benchmark.trial_schedule()
        self.assertEqual([item["trial"] for item in schedule], [1, 2, 3])
        self.assertEqual([item["order"] for item in schedule], [[1, 2, 4], [2, 4, 1], [4, 1, 2]])

    def test_three_paired_gate_complete_trials_compute_median_speedups(self):
        rows = []
        for trial in benchmark.TRIALS:
            rows.extend((row(trial, 1, 100), row(trial, 2, 60), row(trial, 4, 50)))
        report = benchmark.build_report({"schema_version": 1, "measurements": rows})
        self.assertEqual(report["configurations"]["1"]["status"], "complete")
        self.assertAlmostEqual(report["comparisons_to_single_worker"]["2"]["paired_median_speedup"], 100 / 60)
        self.assertEqual(report["comparisons_to_single_worker"]["2"]["threshold_status"], "pass")
        self.assertEqual(report["comparisons_to_single_worker"]["4"]["threshold_status"], "pass")

    def test_failed_trial_is_counted_and_blocks_speedup(self):
        rows = []
        for trial in benchmark.TRIALS:
            rows.extend((row(trial, 1, 100), row(trial, 2, 60), row(trial, 4, 50)))
        failed = row(2, 2, 80, outcome="failed")
        failed["retries"] = 2
        failed["integration_errors"] = 1
        failed["render_queue_seconds"] = 25.0
        failed["player_queue_seconds"] = 35.0
        rows[4] = failed
        report = benchmark.build_report({"schema_version": 1, "measurements": rows})
        config = report["configurations"]["2"]
        self.assertEqual(config["failed_trials"], 1)
        self.assertEqual(config["retry_total"], 2)
        self.assertEqual(config["integration_error_total"], 1)
        self.assertEqual(config["render_queue_seconds_total"], 37.0)
        self.assertEqual(config["player_queue_seconds_total"], 49.0)
        self.assertIsNone(config["median_accepted_candidate_wall_seconds"])
        self.assertEqual(report["comparisons_to_single_worker"]["2"]["threshold_status"], "pending")

    def test_missing_and_synthetic_rows_cannot_claim_speedup(self):
        report = benchmark.build_report({"schema_version": 1, "measurements": [row(1, 1, 100)]})
        self.assertEqual(report["configurations"]["1"]["status"], "pending")
        self.assertIsNone(report["comparisons_to_single_worker"]["2"]["paired_median_speedup"])
        synthetic = row(1, 1, 100)
        synthetic["evidence_class"] = "synthetic"
        with self.assertRaises(benchmark.InputError):
            benchmark.build_report({"schema_version": 1, "measurements": [synthetic]})

    def test_duplicate_pairs_unknown_fields_and_changed_fixture_are_rejected(self):
        with self.assertRaises(benchmark.InputError):
            benchmark.validate_document({"schema_version": 1, "measurements": [row(1, 1, 10), row(1, 1, 11)]})
        with self.assertRaises(benchmark.InputError):
            benchmark.validate_document({"schema_version": 1, "measurements": [{**row(1, 1, 10), "private_path": "x"}]})
        changed = [row(1, 1, 10), row(2, 1, 10)]
        changed[1]["fixture_sha256"] = "c" * 64
        with self.assertRaises(benchmark.InputError):
            benchmark.validate_document({"schema_version": 1, "measurements": changed})


if __name__ == "__main__":
    unittest.main()
