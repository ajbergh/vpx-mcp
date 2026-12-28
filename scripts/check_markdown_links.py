#!/usr/bin/env python3
"""Validate repository-local Markdown links, files and GitHub heading anchors."""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]
INLINE_LINK = re.compile(
    r"!?\[[^\]\n]*\]\(\s*(<[^>\n]+>|[^)\s]+)(?:\s+[\"'][^\"'\n]*[\"'])?\s*\)"
)
REFERENCE_DEFINITION = re.compile(
    r"^[ \t]{0,3}\[[^\]\n]+\]:[ \t]*(<[^>\n]+>|\S+)", re.MULTILINE
)
HEADING = re.compile(r"^[ \t]{0,3}(#{1,6})[ \t]+(.*?)[ \t]*#*[ \t]*$", re.MULTILINE)
FENCE = re.compile(r"^[ \t]{0,3}(`{3,}|~{3,})")
HTML_ANCHOR = re.compile(
    r"<a\b[^>]*\b(?:id|name)\s*=\s*[\"']([^\"']+)[\"']", re.IGNORECASE
)
EXTERNAL_SCHEMES = {"http", "https", "mailto", "tel", "data", "javascript"}


def strip_code(text: str) -> str:
    """Blank fenced code blocks and inline code while preserving newlines."""
    kept: list[str] = []
    fence: str | None = None
    for line in text.splitlines(keepends=True):
        match = FENCE.match(line)
        if fence is not None:
            if (
                match
                and match.group(1)[0] == fence[0]
                and len(match.group(1)) >= len(fence)
            ):
                fence = None
            kept.append("\n" if line.endswith("\n") else "")
            continue
        if match:
            fence = match.group(1)
            kept.append("\n" if line.endswith("\n") else "")
            continue
        kept.append(line)
    result = "".join(kept)
    result = re.sub(r"<!--.*?-->", lambda m: re.sub(r"[^\n]", " ", m.group(0)), result, flags=re.DOTALL)
    result = re.sub(r"`+[^`\n]*`+", lambda m: " " * len(m.group(0)), result)
    return result


def heading_slug(text: str) -> str:
    """Approximate GitHub's heading anchor slug for Markdown headings."""
    value = text.strip().lower()
    value = HTML_ANCHOR.sub("", value)
    value = re.sub(r"<[^>]*>", "", value)
    value = re.sub(r"!\[([^\]]*)\]\([^)]*\)", r"\1", value)
    value = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", value)
    value = value.replace("`", "")
    value = re.sub(r"[^\w\- ]", "", value, flags=re.UNICODE)
    return value.replace(" ", "-")


def markdown_anchors(text: str) -> set[str]:
    """Return the heading and explicit HTML anchors GitHub can target."""
    content = strip_code(text)
    anchors: set[str] = set()
    counts: dict[str, int] = {}
    for match in HEADING.finditer(content):
        base = heading_slug(match.group(2))
        index = counts.get(base, 0)
        counts[base] = index + 1
        slug = base if index == 0 else f"{base}-{index}"
        anchors.add(slug)
        for anchor in HTML_ANCHOR.findall(match.group(2)):
            anchors.add(anchor)
    for anchor in HTML_ANCHOR.findall(content):
        anchors.add(anchor)
    return anchors


def markdown_files(root: Path) -> list[Path]:
    try:
        output = subprocess.check_output(
            ["git", "-C", str(root), "ls-files", "-z", "--", "*.md"],
            stderr=subprocess.DEVNULL,
            timeout=30,
        )
    except (OSError, subprocess.SubprocessError):
        return sorted(
            path
            for path in root.rglob("*.md")
            if ".git" not in path.parts and "target" not in path.parts
        )
    return [root / item for item in output.decode("utf-8").split("\0") if item]


def _external(target: str) -> bool:
    if target.startswith("//"):
        return True
    try:
        parsed = urlsplit(target)
    except ValueError:
        return False
    return parsed.scheme.lower() in EXTERNAL_SCHEMES or bool(parsed.netloc)


def _link_targets(text: str) -> list[tuple[int, str]]:
    targets: list[tuple[int, str]] = []
    for match in INLINE_LINK.finditer(text):
        targets.append((text.count("\n", 0, match.start()) + 1, match.group(1)))
    for match in REFERENCE_DEFINITION.finditer(text):
        targets.append((text.count("\n", 0, match.start()) + 1, match.group(1)))
    return targets


def check_repository(root: Path) -> tuple[list[str], int, int]:
    """Return failures, count of local links, and count of anchor checks."""
    root = root.resolve()
    files = markdown_files(root)
    anchor_cache: dict[Path, set[str]] = {}
    failures: list[str] = []
    local_count = 0
    anchor_count = 0
    for source in files:
        source = source.resolve()
        if not source.is_file():
            continue
        text = strip_code(source.read_text(encoding="utf-8"))
        for line, raw_target in _link_targets(text):
            target = raw_target.strip("<>")
            if not target or _external(target):
                continue
            path_part, _, fragment = target.partition("#")
            path_part = unquote(path_part.split("?", 1)[0])
            relative = f"{source.relative_to(root).as_posix()}:{line}"
            if path_part.startswith("/"):
                destination = root / path_part.lstrip("/")
            elif path_part:
                destination = source.parent / path_part
            else:
                destination = source
            destination = destination.resolve()
            try:
                destination.relative_to(root)
            except ValueError:
                failures.append(
                    f"{relative}: {target} escapes the repository root"
                )
                continue
            if not destination.exists():
                failures.append(f"{relative}: {target} targets a missing path")
                continue
            local_count += 1
            if not fragment or destination.suffix.lower() != ".md":
                continue
            anchor_count += 1
            if destination not in anchor_cache:
                anchor_cache[destination] = markdown_anchors(
                    destination.read_text(encoding="utf-8")
                )
            wanted = unquote(fragment)
            if wanted not in anchor_cache[destination]:
                failures.append(
                    f"{relative}: {target} has no GitHub anchor "
                    f"'{wanted}' in {destination.relative_to(root).as_posix()}"
                )
    return failures, local_count, anchor_count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    root = args.root.resolve()
    failures, local_count, anchor_count = check_repository(root)
    if failures:
        for failure in failures:
            print(f"MARKDOWN_LINK_ERROR: {failure}", file=sys.stderr)
        print(
            f"Markdown link check failed: {len(failures)} issue(s) across "
            f"{local_count} local links",
            file=sys.stderr,
        )
        return 1
    files = markdown_files(root)
    print(
        f"Markdown link check passed: {len(files)} files, {local_count} local "
        f"links, {anchor_count} anchors validated."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
