#!/usr/bin/env python3
"""Classify pull request file changes for the documentation-only merge policy.

A change is documentation-only when every changed path is under ``docs/`` or
has a Markdown ``.md`` extension. Renames count both the previous and the new
path so moving code into docs is not treated as documentation-only.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def is_doc_path(path: str) -> bool:
    normalized = path.replace("\\", "/")
    while normalized.startswith("./"):
        normalized = normalized[2:]
    if not normalized or normalized.startswith("/"):
        return False
    return normalized.startswith("docs/") or normalized.lower().endswith(".md")


def classify_files(files: list[dict]) -> bool:
    """Return True only when a non-empty change list is all documentation."""
    if not files:
        return False
    for entry in files:
        filename = entry.get("filename")
        if not isinstance(filename, str) or not is_doc_path(filename):
            return False
        previous = entry.get("previous_filename")
        if isinstance(previous, str) and previous and not is_doc_path(previous):
            return False
    return True


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--json",
        required=True,
        help="JSON array of pull request file objects, or - for stdin",
    )
    args = parser.parse_args(argv)
    if args.json == "-":
        raw = sys.stdin.read()
    else:
        raw = Path(args.json).read_text(encoding="utf-8")
    try:
        files = json.loads(raw)
    except json.JSONDecodeError as error:
        print(f"invalid file list JSON: {error}", file=sys.stderr)
        return 2
    if not isinstance(files, list):
        print("file list JSON must be an array", file=sys.stderr)
        return 2
    print("doc_only" if classify_files(files) else "not_doc_only")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
