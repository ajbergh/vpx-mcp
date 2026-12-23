"""Verify the VPXTool source identity compiled into a vpx-mcp executable."""

import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import subprocess
import tarfile

VENDOR_PATH = Path("vendor/vpxtool")
BUILD_FILES = ("Cargo.toml", "UPSTREAM.json", "build.rs")


def source_identity(root: Path) -> dict:
    vendor = root / VENDOR_PATH
    files = [vendor / name for name in BUILD_FILES]
    files.extend(path for path in (vendor / "src").rglob("*") if path.is_file())
    return _identity({path.relative_to(vendor).as_posix(): path.read_bytes() for path in files})


def _identity(files: dict[str, bytes]) -> dict:
    identity = json.loads(files["UPSTREAM.json"])
    if not isinstance(identity, dict) or not all(
        isinstance(identity.get(key), str)
        for key in ("version", "upstream_repository", "upstream_revision")
    ):
        raise ValueError("embedded VPXTool has invalid upstream metadata")
    # Match build.rs on checkouts that convert text files to CRLF.
    digest = hashlib.sha256()
    for name, data in sorted(files.items()):
        contents = data.replace(b"\r\n", b"\n")
        digest.update(name.encode("utf-8") + b"\0")
        digest.update(hashlib.sha256(contents).digest())
    return {**identity, "source_sha256": digest.hexdigest()}


def pinned_source_identity(root: Path, revision: str) -> dict | None:
    """Compare the checkout's vendored build inputs with the pinned Git tree."""
    git = ["git", "-C", str(root)]
    vendor = PurePosixPath(VENDOR_PATH.as_posix())
    try:
        entry = subprocess.check_output(
            [*git, "ls-tree", "-z", revision, "--", str(vendor)],
            stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=30,
        )
        if not entry:
            if (root / VENDOR_PATH).exists():
                raise ValueError("vendored VPXTool is absent from the pinned engine revision")
            return None
        raw = subprocess.check_output(
            [*git, "archive", "--format=tar", revision, "--", str(vendor)],
            stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=30,
        )
        with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as archive:
            files = {}
            for entry in archive:
                if not entry.isfile():
                    continue
                path = PurePosixPath(entry.name).relative_to(vendor).as_posix()
                if path in BUILD_FILES or path.startswith("src/"):
                    with archive.extractfile(entry) as stream:
                        files[path] = stream.read()
        expected = _identity(files)
        if source_identity(root) != expected:
            raise ValueError("vendored VPXTool differs from the pinned Git tree")
        return expected
    except (KeyError, OSError, subprocess.SubprocessError, tarfile.TarError, ValueError) as error:
        raise ValueError(f"unable to verify pinned VPXTool source: {error}") from error


def verify_embedded(binary: Path, expected: dict, upstream_pin: dict) -> dict:
    try:
        raw = subprocess.check_output(
            [str(binary.resolve()), "--embedded-vpxtool-provenance"],
            stdin=subprocess.DEVNULL,
            timeout=30,
        )
        actual = json.loads(raw)
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        raise ValueError(f"unable to verify embedded VPXTool provenance: {error}") from error
    if (
        expected["version"] != upstream_pin["version"]
        or expected["upstream_revision"] != upstream_pin["revision"]
        or actual != expected
    ):
        raise ValueError("embedded VPXTool provenance differs from the trusted source")
    return expected
