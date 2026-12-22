#!/usr/bin/env python3
"""Verify and produce a reviewed immutable table-tool bundle promotion plan."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
BUNDLE_PATH = ROOT / "scripts" / "vpx-table-bundle.json"
SHA40 = re.compile(r"^[0-9a-f]{40}$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")


class BundleError(ValueError):
    pass


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def normalized_lock_sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def require_sha(value: object, pattern: re.Pattern[str], name: str) -> str:
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise BundleError(f"{name} is missing or malformed")
    return value


def git_head(checkout: Path) -> str:
    result = subprocess.run(
        ["git", "-C", str(checkout), "rev-parse", "--verify", "HEAD"],
        capture_output=True,
        text=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if result.returncode != 0:
        raise BundleError("unable to resolve bundle checkout HEAD")
    return require_sha(result.stdout.strip(), SHA40, "checkout HEAD")


def git_clean(checkout: Path) -> None:
    status = subprocess.run(
        ["git", "-C", str(checkout), "status", "--porcelain", "--untracked-files=all"],
        capture_output=True,
        text=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if status.returncode != 0:
        raise BundleError("unable to verify bundle checkout cleanliness")
    if status.stdout.strip():
        raise BundleError("bundle checkout is dirty")


def git_file_matches(checkout: Path, relative: str) -> bool:
    posix = Path(relative)
    if posix.is_absolute() or any(part in {"", ".", ".."} for part in posix.parts):
        raise BundleError("bundle checkout path is not normalized")
    result = subprocess.run(
        ["git", "-C", str(checkout), "show", f"HEAD:{relative.replace('\\', '/')}"],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if result.returncode != 0:
        raise BundleError(f"bundle file is absent from the pinned commit: {relative}")
    path = checkout / posix
    if path.is_symlink() or not path.is_file():
        raise BundleError(f"bundle file is missing or is a link: {relative}")
    working = path.read_bytes().replace(b"\r\n", b"\n")
    pinned = result.stdout.replace(b"\r\n", b"\n")
    return hashlib.sha256(working).hexdigest() == hashlib.sha256(pinned).hexdigest()


def validate_bundle(bundle: dict) -> dict:
    if not isinstance(bundle, dict) or bundle.get("schema_version") != 1:
        raise BundleError("bundle schema_version must be 1")
    for key in ("bundle_id", "bundle_version"):
        if not isinstance(bundle.get(key), str) or not bundle[key].strip():
            raise BundleError(f"{key} is missing")
    require_sha(bundle.get("bundle_revision"), SHA40, "bundle revision")
    engine = bundle.get("engine")
    ci = bundle.get("validation_workflow")
    release = bundle.get("release_workflow")
    vpxtool = bundle.get("vpxtool")
    schemas = bundle.get("schemas")
    previous = bundle.get("previous")
    if not all(isinstance(value, dict) for value in (engine, ci, release, vpxtool, schemas, previous)):
        raise BundleError("bundle sections are malformed")
    require_sha(engine.get("revision"), SHA40, "engine revision")
    require_sha(engine.get("cargo_lock_sha256"), SHA256, "Cargo.lock digest")
    require_sha(bundle.get("catalog_sha256"), SHA256, "catalog digest")
    require_sha(ci.get("revision"), SHA40, "validation workflow revision")
    require_sha(release.get("revision"), SHA40, "release workflow revision")
    require_sha(vpxtool.get("revision"), SHA40, "VPXTool revision")
    require_sha(vpxtool.get("windows_x64_executable_sha256"), SHA256, "VPXTool executable digest")
    require_sha(vpxtool.get("windows_x64_archive_sha256"), SHA256, "VPXTool archive digest")
    if engine["repository"] != "ajbergh/vpx-mcp":
        raise BundleError("engine repository must be ajbergh/vpx-mcp")
    if ci["repository"] != engine["repository"] or release["repository"] != engine["repository"]:
        raise BundleError("bundle workflow repositories must match the engine repository")
    if ci["revision"] != bundle["bundle_revision"] or release["revision"] != bundle["bundle_revision"]:
        raise BundleError("mixed validation/release bundle revisions are forbidden")
    if ci["revision"] == previous.get("validation_workflow_revision"):
        raise BundleError("bundle validation workflow is not promoted beyond the rollback revision")
    if release["revision"] == previous.get("release_workflow_revision"):
        raise BundleError("bundle release workflow is not promoted beyond the rollback revision")
    for key in ("bundle_id", "bundle_version"):
        if not isinstance(previous.get(key), str) or not previous[key].strip():
            raise BundleError(f"previous {key} is missing")
    require_sha(previous.get("bundle_revision"), SHA40, "previous bundle revision")
    require_sha(
        previous.get("validation_workflow_revision"),
        SHA40,
        "previous validation workflow revision",
    )
    require_sha(
        previous.get("release_workflow_revision"),
        SHA40,
        "previous release workflow revision",
    )
    previous_engine = previous.get("engine")
    if not isinstance(previous_engine, dict):
        raise BundleError("previous engine identity is missing")
    require_sha(previous_engine.get("revision"), SHA40, "previous engine revision")
    require_sha(previous_engine.get("cargo_lock_sha256"), SHA256, "previous lockfile digest")
    require_sha(previous.get("catalog_sha256"), SHA256, "previous catalog digest")
    if not isinstance(previous.get("schemas"), dict) or not isinstance(previous.get("vpxtool"), dict):
        raise BundleError("previous schemas or VPXTool identity is missing")
    return bundle


def load_bundle(path: Path = BUNDLE_PATH) -> dict:
    try:
        bundle = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise BundleError(f"bundle is unavailable or malformed: {error}") from error
    return validate_bundle(bundle)


def verify_bundle(checkout: Path, bundle: dict) -> dict:
    checkout = checkout.resolve(strict=True)
    engine = bundle["engine"]
    git_clean(checkout)
    head = git_head(checkout)
    if head != bundle["bundle_revision"]:
        raise BundleError("checkout HEAD differs from the immutable bundle revision")
    actual_lock = normalized_lock_sha256(checkout / "Cargo.lock")
    if actual_lock != engine["cargo_lock_sha256"]:
        raise BundleError("Cargo.lock digest differs from the bundle")

    catalog_payload = b"".join(
        (checkout / "data" / name).read_bytes()
        for name in ("compatibility-rules-v2.json", "compatibility-detectors-v1.json")
    )
    actual_catalog = hashlib.sha256(catalog_payload).hexdigest()
    if actual_catalog != bundle["catalog_sha256"]:
        raise BundleError("compatibility catalog digest differs from the bundle")

    for section_name in ("validation_workflow", "release_workflow"):
        section = bundle[section_name]
        workflow = checkout / section["path"]
        if not workflow.is_file() or workflow.is_symlink():
            raise BundleError(f"{section_name} is missing or is a link")
        if section["revision"] != head:
            raise BundleError(f"{section_name} is mixed with checkout revision")
        if not git_file_matches(checkout, section["path"]):
            raise BundleError(f"{section_name} working-tree content differs from pinned commit")

    for name in ("build_receipt", "table_review", "table_release"):
        schema = checkout / bundle["schemas"][name]
        if not schema.is_file() or schema.is_symlink():
            raise BundleError(f"required schema {name} is missing or is a link")
        if not git_file_matches(checkout, bundle["schemas"][name]):
            raise BundleError(f"required schema {name} differs from pinned commit")

    trusted_ci = json.loads((checkout / "scripts" / "vpx-table-ci-pins.json").read_text(encoding="utf-8"))
    trusted_vpxtool = json.loads((checkout / "scripts" / "vpxtool-pin.json").read_text(encoding="utf-8"))
    if trusted_ci["engine"]["repository"] != engine["repository"]:
        raise BundleError("trusted engine repository differs from bundle")
    if trusted_ci["engine"]["revision"] != engine["revision"]:
        raise BundleError("trusted engine revision differs from bundle")
    if trusted_ci["engine"]["cargo_lock_sha256"] != engine["cargo_lock_sha256"]:
        raise BundleError("trusted lockfile pin differs from bundle")
    if trusted_ci["engine"]["rust_toolchain"] != engine["rust_toolchain"]:
        raise BundleError("trusted Rust toolchain differs from bundle")
    if trusted_ci["catalog_sha256"] != bundle["catalog_sha256"]:
        raise BundleError("trusted catalog pin differs from bundle")
    vpxtool = bundle["vpxtool"]
    trusted_vpx = trusted_ci["vpxtool"]
    if (
        trusted_vpx["version"] != vpxtool["version"]
        or trusted_vpx["revision"] != vpxtool["revision"]
        or trusted_vpx["windows_x64_executable_sha256"] != vpxtool["windows_x64_executable_sha256"]
        or trusted_vpx["windows_x64_archive_sha256"] != vpxtool["windows_x64_archive_sha256"]
        or trusted_vpxtool["version"] != vpxtool["version"]
        or trusted_vpxtool["revision"] != vpxtool["revision"]
        or trusted_vpxtool["windows_x64_executable_sha256"] != vpxtool["windows_x64_executable_sha256"]
    ):
        raise BundleError("VPXTool identity differs from trusted pin files")

    return {
        "bundle_id": bundle["bundle_id"],
        "bundle_version": bundle["bundle_version"],
        "bundle_revision": bundle["bundle_revision"],
        "engine_revision": bundle["engine"]["revision"],
        "catalog_sha256": actual_catalog,
        "cargo_lock_sha256": actual_lock,
        "vpxtool": bundle["vpxtool"],
    }


def rollback_plan(bundle: dict) -> dict:
    previous = bundle["previous"]
    return {
        "rollback_bundle_id": previous["bundle_id"],
        "rollback_bundle_version": previous["bundle_version"],
        "bundle_revision": previous["bundle_revision"],
        "engine": previous["engine"],
        "validation_workflow_revision": previous["validation_workflow_revision"],
        "release_workflow_revision": previous["release_workflow_revision"],
        "catalog_sha256": previous["catalog_sha256"],
        "schemas": previous["schemas"],
        "vpxtool": previous["vpxtool"],
        "publication": "none",
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subcommands = parser.add_subparsers(dest="command", required=True)
    verify = subcommands.add_parser("verify")
    verify.add_argument("--checkout", required=True)
    verify.add_argument("--bundle", default=str(BUNDLE_PATH))
    promote = subcommands.add_parser("promote")
    promote.add_argument("--checkout", required=True)
    promote.add_argument("--bundle", default=str(BUNDLE_PATH))
    rollback = subcommands.add_parser("rollback")
    rollback.add_argument("--bundle", default=str(BUNDLE_PATH)
    )
    args = parser.parse_args()
    try:
        bundle = load_bundle(Path(args.bundle))
        if args.command == "rollback":
            print(json.dumps(rollback_plan(bundle), indent=2))
            return 0
        receipt = verify_bundle(Path(args.checkout), bundle)
        if args.command == "promote":
            receipt["promotion"] = {
                "mode": "reviewed-update-pr",
                "automatic_approval": False,
                "automatic_publication": False,
            }
            receipt["rollback"] = rollback_plan(bundle)
        print(json.dumps(receipt, indent=2))
        return 0
    except (BundleError, OSError, KeyError, TypeError) as error:
        print(f"VPX_TABLE_BUNDLE_ERROR: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
