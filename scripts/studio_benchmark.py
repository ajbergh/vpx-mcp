#!/usr/bin/env python3
"""Plan and report MA-10 worker-count trials from sanitized external records.

This tool never launches workers or creates measurements. Missing, synthetic,
failed, or gate-incomplete rows stay pending and cannot produce speedup claims.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import statistics
import sys
from pathlib import Path
from typing import Any


WORKER_COUNTS = (1, 2, 4)
TRIALS = (1, 2, 3)
SPEEDUP_THRESHOLD = 1.5
GATES = (
    "identity_ownership",
    "layout_registration",
    "geometry_clearance",
    "inserts_texture",
    "gi",
    "ramp_change_invalidation",
    "candidate_evidence",
)
FIXTURE = "fixtures/studio/practice/machine.json"
RAMP_CHANGE = {
    "device": "PracticeRamp",
    "point": 0,
    "from": [290.0, 1430.0],
    "to": [310.0, 1430.0],
}
EVIDENCE_CLASS = "externally_measured_real_worker"
FAILURE_CODES = {"gate_failed", "worker_error", "integration_error", "timeout", "cancelled"}


class InputError(ValueError):
    """Raised when external measurement input is malformed or unsafe to use."""


def trial_schedule() -> list[dict[str, int]]:
    """Return three paired trials with worker configuration order rotated."""
    orders = (WORKER_COUNTS, WORKER_COUNTS[1:] + WORKER_COUNTS[:1], WORKER_COUNTS[2:] + WORKER_COUNTS[:2])
    return [
        {"trial": trial, "order": list(order)}
        for trial, order in zip(TRIALS, orders)
    ]


def plan() -> dict[str, Any]:
    return {
        "schema_version": 1,
        "kind": "ma10_benchmark_plan",
        "fixture": FIXTURE,
        "ramp_change": RAMP_CHANGE,
        "paired_trials": 3,
        "worker_counts": list(WORKER_COUNTS),
        "schedule": trial_schedule(),
        "gates": list(GATES),
        "speedup_threshold": {"minimum_median": SPEEDUP_THRESHOLD, "baseline_workers": 1},
        "measurement_fields": [
            "trial", "workers", "evidence_class", "started_at", "ended_at",
            "outcome", "fixture_sha256", "candidate_sha256", "wall_seconds",
            "accepted_candidate_wall_seconds", "integration_seconds",
            "task_queue_seconds", "render_queue_seconds", "player_queue_seconds",
            "tokens", "retries", "integration_errors", "manual_correction_minutes",
            "failure_code", "gates",
        ],
        "instructions": [
            "Start each paired trial from an equivalent clean frozen fixture and apply the listed ramp change.",
            "Run the same frozen gates and controls for every worker count; preserve render and player queue times separately.",
            "Record failed runs as rows with outcome=failed; do not omit retries or integration errors.",
            "Use null for unavailable token counts. Do not include paths, logs, prompts, credentials, or personal data.",
            "Only real worker evidence with all gates passing in all three paired trials can produce a speedup comparison.",
        ],
    }


ROW_FIELDS = {
    "trial", "workers", "evidence_class", "started_at", "ended_at", "outcome",
    "fixture_sha256", "candidate_sha256", "wall_seconds", "accepted_candidate_wall_seconds",
    "integration_seconds", "task_queue_seconds", "render_queue_seconds", "player_queue_seconds",
    "tokens", "retries", "integration_errors", "manual_correction_minutes", "failure_code", "gates",
}


def _number(value: Any, field: str, *, nullable: bool = False, integer: bool = False) -> None:
    if nullable and value is None:
        return
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise InputError(f"{field} must be {'an integer' if integer else 'a number'}" + (" or null" if nullable else ""))
    if integer and not isinstance(value, int):
        raise InputError(f"{field} must be an integer")
    if not math.isfinite(value) or value < 0:
        raise InputError(f"{field} must be finite and nonnegative")


def _timestamp(value: Any, field: str) -> dt.datetime:
    if not isinstance(value, str):
        raise InputError(f"{field} must be an ISO-8601 timestamp with timezone")
    try:
        parsed = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise InputError(f"{field} must be an ISO-8601 timestamp with timezone") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise InputError(f"{field} must include a timezone")
    return parsed


def validate_document(document: Any) -> list[dict[str, Any]]:
    if not isinstance(document, dict) or set(document) != {"schema_version", "measurements"}:
        raise InputError("document must contain only schema_version and measurements")
    if document["schema_version"] != 1:
        raise InputError("unsupported schema_version")
    rows = document["measurements"]
    if not isinstance(rows, list):
        raise InputError("measurements must be an array")
    seen: set[tuple[int, int]] = set()
    fixture_digests: set[str] = set()
    for index, row in enumerate(rows):
        label = f"measurements[{index}]"
        if not isinstance(row, dict) or set(row) != ROW_FIELDS:
            raise InputError(f"{label} must contain exactly the declared measurement fields")
        if row["evidence_class"] != EVIDENCE_CLASS:
            raise InputError(f"{label}.evidence_class must identify externally measured real-worker evidence")
        trial, workers = row["trial"], row["workers"]
        if isinstance(trial, bool) or trial not in TRIALS or not isinstance(trial, int):
            raise InputError(f"{label}.trial must be 1, 2, or 3")
        if isinstance(workers, bool) or workers not in WORKER_COUNTS or not isinstance(workers, int):
            raise InputError(f"{label}.workers must be 1, 2, or 4")
        key = (trial, workers)
        if key in seen:
            raise InputError(f"duplicate paired trial {trial} for {workers} workers")
        seen.add(key)
        started = _timestamp(row["started_at"], f"{label}.started_at")
        ended = _timestamp(row["ended_at"], f"{label}.ended_at")
        if ended < started:
            raise InputError(f"{label}.ended_at precedes started_at")
        if row["outcome"] not in ("accepted", "failed"):
            raise InputError(f"{label}.outcome must be accepted or failed")
        digest = row["fixture_sha256"]
        if not isinstance(digest, str) or len(digest) != 64 or any(ch not in "0123456789abcdef" for ch in digest):
            raise InputError(f"{label}.fixture_sha256 must be a lowercase SHA-256")
        fixture_digests.add(digest)
        candidate = row["candidate_sha256"]
        if candidate is not None and (
            not isinstance(candidate, str) or len(candidate) != 64
            or any(ch not in "0123456789abcdef" for ch in candidate)
        ):
            raise InputError(f"{label}.candidate_sha256 must be a lowercase SHA-256 or null")
        for field in (
            "wall_seconds", "accepted_candidate_wall_seconds", "integration_seconds",
            "task_queue_seconds", "render_queue_seconds", "player_queue_seconds",
            "manual_correction_minutes",
        ):
            _number(row[field], f"{label}.{field}", nullable=field == "accepted_candidate_wall_seconds")
            if row[field] is not None and field in {"wall_seconds", "accepted_candidate_wall_seconds"} and row[field] <= 0:
                raise InputError(f"{label}.{field} must be positive when present")
        for field in ("tokens", "retries", "integration_errors"):
            _number(row[field], f"{label}.{field}", nullable=field == "tokens", integer=True)
        if row["accepted_candidate_wall_seconds"] is not None and candidate is None:
            raise InputError(f"{label} cannot record accepted-candidate time without a candidate digest")
        if row["outcome"] == "accepted":
            if candidate is None or row["accepted_candidate_wall_seconds"] is None:
                raise InputError(f"{label} accepted outcome needs candidate digest and accepted-candidate wall time")
            if row["failure_code"] is not None:
                raise InputError(f"{label} accepted outcome cannot have a failure_code")
        elif not isinstance(row["failure_code"], str) or row["failure_code"] not in FAILURE_CODES:
            raise InputError(f"{label} failed outcome needs an allowed failure_code")
        gates = row["gates"]
        if not isinstance(gates, dict) or set(gates) != set(GATES):
            raise InputError(f"{label}.gates must contain exactly the frozen gate names")
        if any(value not in ("pass", "fail", "pending") for value in gates.values()):
            raise InputError(f"{label}.gates values must be pass, fail, or pending")
        if row["outcome"] == "accepted" and any(value != "pass" for value in gates.values()):
            raise InputError(f"{label} accepted outcome requires every frozen gate to pass")
    if len(fixture_digests) > 1:
        raise InputError("all rows must refer to the same frozen fixture digest")
    return rows


def _median(values: list[float]) -> float | None:
    return statistics.median(values) if values else None


def build_report(document: Any) -> dict[str, Any]:
    rows = validate_document(document)
    configs: dict[str, Any] = {}
    for workers in WORKER_COUNTS:
        selected = [row for row in rows if row["workers"] == workers]
        by_trial = {row["trial"]: row for row in selected}
        accepted = [row for row in selected if row["outcome"] == "accepted"]
        failed = [row for row in selected if row["outcome"] == "failed"]
        pending_gates = [
            gate for gate in GATES
            if any(row["gates"][gate] != "pass" for row in selected)
            or len(accepted) != len(TRIALS)
        ]
        complete = len(accepted) == len(TRIALS) and len(selected) == len(TRIALS)
        configs[str(workers)] = {
            "workers": workers,
            "status": "complete" if complete else "pending",
            "scheduled_trials": len(TRIALS),
            "recorded_trials": len(selected),
            "accepted_trials": len(accepted),
            "failed_trials": len(failed),
            "pending_trials": len(TRIALS) - len(selected),
            "retry_total": sum(row["retries"] for row in selected),
            "integration_error_total": sum(row["integration_errors"] for row in selected),
            "manual_correction_minutes_total": sum(row["manual_correction_minutes"] for row in selected),
            "token_total": sum(row["tokens"] for row in selected if row["tokens"] is not None)
            if all(row["tokens"] is not None for row in selected) and selected else None,
            "token_status": "available" if selected and all(row["tokens"] is not None for row in selected) else "unavailable_or_pending",
            "median_accepted_candidate_wall_seconds": _median(
                [row["accepted_candidate_wall_seconds"] for row in accepted]
            ) if complete else None,
            "task_queue_seconds_total": sum(row["task_queue_seconds"] for row in selected),
            "integration_seconds_total": sum(row["integration_seconds"] for row in selected),
            "render_queue_seconds_total": sum(row["render_queue_seconds"] for row in selected),
            "player_queue_seconds_total": sum(row["player_queue_seconds"] for row in selected),
            "pending_gates": pending_gates,
            "trial_outcomes": {str(trial): by_trial[trial]["outcome"] if trial in by_trial else "pending" for trial in TRIALS},
        }

    baseline = {row["trial"]: row for row in rows if row["workers"] == 1 and row["outcome"] == "accepted"}
    comparisons: dict[str, Any] = {}
    for workers in WORKER_COUNTS[1:]:
        target = {row["trial"]: row for row in rows if row["workers"] == workers and row["outcome"] == "accepted"}
        eligible = (
            len(baseline) == len(TRIALS)
            and len(target) == len(TRIALS)
            and configs["1"]["status"] == "complete"
            and configs[str(workers)]["status"] == "complete"
        )
        paired_speedups = [
            baseline[trial]["accepted_candidate_wall_seconds"]
            / target[trial]["accepted_candidate_wall_seconds"]
            for trial in TRIALS
        ] if eligible else []
        speedup = _median(paired_speedups)
        comparisons[str(workers)] = {
            "baseline_workers": 1,
            "workers": workers,
            "paired_median_speedup": speedup,
            "threshold": SPEEDUP_THRESHOLD,
            "threshold_status": "pass" if speedup is not None and speedup >= SPEEDUP_THRESHOLD else (
                "fail" if speedup is not None else "pending"
            ),
            "pending_reason": None if speedup is not None else "requires three accepted paired trials with every frozen gate passing",
        }
    return {
        "schema_version": 1,
        "kind": "ma10_benchmark_report",
        "fixture": FIXTURE,
        "ramp_change": RAMP_CHANGE,
        "gates": list(GATES),
        "measurement_basis": "validated externally supplied real-worker rows only; no worker was run by this tool",
        "schedule": trial_schedule(),
        "configurations": configs,
        "comparisons_to_single_worker": comparisons,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    subparsers.add_parser("plan", help="print the rotating 1/2/4 worker trial plan")
    report_parser = subparsers.add_parser("report", help="validate measurement JSON and report gates/speedups")
    report_parser.add_argument("measurements", type=Path)
    args = parser.parse_args(argv)
    try:
        if args.command == "plan":
            result = plan()
        else:
            document = json.loads(args.measurements.read_text(encoding="utf-8"))
            result = build_report(document)
        print(json.dumps(result, indent=2, sort_keys=True))
        return 0
    except (InputError, OSError, json.JSONDecodeError) as exc:
        print(f"studio_benchmark: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
