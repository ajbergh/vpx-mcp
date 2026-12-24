#!/usr/bin/env python3
"""Verify and produce a reviewed immutable table-tool bundle promotion plan."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from pathlib import PurePosixPath
import re
import subprocess
import sys
from urllib.parse import urlsplit

try:
    from scripts import vpxtool_provenance
except ModuleNotFoundError:
    import vpxtool_provenance


ROOT = Path(__file__).resolve().parents[1]
BUNDLE_PATH = ROOT / "scripts" / "vpx-table-bundle.json"
SHA40 = re.compile(r"^[0-9a-f]{40}$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
CONSUMERS = {
    "template": "ajbergh/vpx-table-template",
    "example": "ajbergh/vpx-example-table",
}
CATALOG_FILES = (
    "data/compatibility-rules-v2.json",
    "data/compatibility-detectors-v1.json",
)
REQUIRED_SCHEMAS = {"build_receipt", "table_review", "table_release"}
REQUIRED_RUNTIME_FILES = {
    "scripts/vpx_table_ci.py",
    "scripts/vpx_table_release.py",
    "scripts/vpxtool_provenance.py",
    "scripts/vpx-table-ci-pins.json",
    "scripts/vpxtool-pin.json",
}
CONSUMER_CALLER_FILES = {
    "validation_workflow": ".github/workflows/validate.yml",
    "release_workflow": ".github/workflows/release.yml",
}


class BundleError(ValueError):
    pass


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def normalized_lock_sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def normalized_source_sha256(content: bytes) -> str:
    return hashlib.sha256(content.replace(b"\r\n", b"\n")).hexdigest()


def normalized_repo_path(value: object, name: str) -> str:
    if (
        not isinstance(value, str)
        or not value
        or "\x00" in value
        or "\\" in value
        or value.startswith("/")
        or any(part in {"", ".", ".."} for part in value.split("/"))
    ):
        raise BundleError(f"{name} is not a normalized repository path")
    return value


def require_sha(value: object, pattern: re.Pattern[str], name: str) -> str:
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise BundleError(f"{name} is missing or malformed")
    return value


def git_bytes(checkout: Path, revision: str, relative: str) -> bytes:
    relative = normalized_repo_path(relative, "tracked file path")
    revision = require_sha(revision, SHA40, "tracked-file revision")
    result = subprocess.run(
        ["git", "-C", str(checkout), "show", f"{revision}:{relative}"],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if result.returncode != 0:
        raise BundleError(f"tracked file is absent at {revision[:12]}: {relative}")
    return result.stdout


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


def git_is_ancestor(checkout: Path, older: str, newer: str) -> bool:
    result = subprocess.run(
        ["git", "-C", str(checkout), "merge-base", "--is-ancestor", older, newer],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if result.returncode not in {0, 1}:
        raise BundleError("unable to verify engine/workflow ancestry")
    return result.returncode == 0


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


def remote_matches_repository(remote_url: str, repository: str) -> bool:
    scp_url = re.fullmatch(r"git@github\.com:([^?#]+)", remote_url)
    if scp_url:
        path = scp_url.group(1)
    else:
        try:
            parsed = urlsplit(remote_url)
            port = parsed.port
        except ValueError:
            return False
        scheme = parsed.scheme.casefold()
        allowed_port = {"https": None, "ssh": 22}.get(scheme)
        if (
            scheme not in {"https", "ssh"}
            or parsed.hostname != "github.com"
            or parsed.password is not None
            or parsed.query
            or parsed.fragment
            or port not in {None, allowed_port}
            or (scheme == "https" and parsed.username is not None)
            or (scheme == "ssh" and parsed.username not in {None, "git"})
        ):
            return False
        path = parsed.path.removeprefix("/")
    if path.endswith("/"):
        return False
    if path.endswith(".git"):
        path = path[:-4]
    return (
        path.count("/") == 1
        and all(path.split("/"))
        and path.casefold() == repository.casefold()
    )


def git_file_matches(checkout: Path, relative: str) -> bool:
    relative = normalized_repo_path(relative, "bundle checkout path")
    pinned = git_bytes(checkout, git_head(checkout), relative)
    path = checkout.joinpath(*PurePosixPath(relative).parts)
    if path.is_symlink() or not path.is_file():
        raise BundleError(f"bundle file is missing or is a link: {relative}")
    working = path.read_bytes().replace(b"\r\n", b"\n")
    return hashlib.sha256(working).hexdigest() == hashlib.sha256(
        pinned.replace(b"\r\n", b"\n")
    ).hexdigest()


def vpxtool_backend(bundle: dict, name: str = "bundle") -> str:
    backend = bundle.get("vpxtool_backend")
    vpxtool = bundle.get("vpxtool")
    if not isinstance(vpxtool, dict):
        raise BundleError(f"{name} VPXTool identity is malformed")
    external_fields = {
        "windows_x64_executable_sha256",
        "windows_x64_archive_sha256",
    }
    if backend is None:
        backend = "external" if external_fields.intersection(vpxtool) else "embedded"
    if backend not in {"embedded", "external"}:
        raise BundleError(f"{name} VPXTool backend is unsupported")
    if backend == "external":
        require_sha(
            vpxtool.get("windows_x64_executable_sha256"),
            SHA256,
            f"{name} external VPXTool executable digest",
        )
        require_sha(
            vpxtool.get("windows_x64_archive_sha256"),
            SHA256,
            f"{name} external VPXTool archive digest",
        )
    elif external_fields.intersection(vpxtool):
        raise BundleError(f"{name} embedded VPXTool must not pin external binaries")
    return backend


def validate_schema_map(schemas: object, name: str) -> dict:
    if not isinstance(schemas, dict) or not REQUIRED_SCHEMAS.issubset(schemas):
        raise BundleError(f"{name} schema identities are missing")
    if any(
        not isinstance(key, str)
        or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", key)
        for key in schemas
    ):
        raise BundleError(f"{name} schema identities are malformed")
    for key, value in schemas.items():
        schemas[key] = normalized_repo_path(value, f"{name} {key} schema path")
    return schemas


def validate_rollback_record(record: object, name: str) -> dict:
    if not isinstance(record, dict):
        raise BundleError(f"{name} rollback record is malformed")
    for key in ("bundle_id", "bundle_version"):
        if not isinstance(record.get(key), str) or not record[key].strip():
            raise BundleError(f"{name} {key} is missing")
    if not record["bundle_version"].isdigit():
        raise BundleError(f"{name} bundle_version is malformed")
    require_sha(record.get("bundle_revision"), SHA40, f"{name} bundle revision")
    for key in ("validation_workflow_revision", "release_workflow_revision"):
        require_sha(record.get(key), SHA40, f"{name} {key}")
    if (
        record["validation_workflow_revision"] != record["bundle_revision"]
        or record["release_workflow_revision"] != record["bundle_revision"]
    ):
        raise BundleError(f"{name} workflow revisions differ from its bundle revision")
    engine = record.get("engine")
    if not isinstance(engine, dict):
        raise BundleError(f"{name} engine identity is missing")
    require_sha(engine.get("revision"), SHA40, f"{name} engine revision")
    require_sha(engine.get("cargo_lock_sha256"), SHA256, f"{name} lockfile digest")
    if not isinstance(engine.get("rust_toolchain"), str) or not engine["rust_toolchain"].strip():
        raise BundleError(f"{name} Rust toolchain pin is missing")
    require_sha(record.get("catalog_sha256"), SHA256, f"{name} catalog digest")
    record["schemas"] = validate_schema_map(record.get("schemas"), name)
    vpxtool = record.get("vpxtool")
    if not isinstance(vpxtool, dict):
        raise BundleError(f"{name} VPXTool identity is missing")
    require_sha(vpxtool.get("revision"), SHA40, f"{name} VPXTool revision")
    if not isinstance(vpxtool.get("version"), str):
        raise BundleError(f"{name} VPXTool version is missing")
    vpxtool_backend(record, name)
    older = record.get("previous")
    if older is not None:
        validate_rollback_record(older, f"{name} previous")
        if int(older["bundle_version"]) >= int(record["bundle_version"]):
            raise BundleError(f"{name} rollback chain is not strictly descending")
    return record


def validate_bundle(bundle: dict) -> dict:
    if not isinstance(bundle, dict) or bundle.get("schema_version") != 2:
        raise BundleError("bundle schema_version must be 2")
    for key in ("bundle_id", "bundle_version"):
        if not isinstance(bundle.get(key), str) or not bundle[key].strip():
            raise BundleError(f"{key} is missing")
    require_sha(bundle.get("bundle_revision"), SHA40, "bundle revision")
    engine = bundle.get("engine")
    ci = bundle.get("validation_workflow")
    release = bundle.get("release_workflow")
    vpxtool = bundle.get("vpxtool")
    schemas = bundle.get("schemas")
    runtime_files = bundle.get("runtime_files")
    previous = bundle.get("previous")
    if not all(
        isinstance(value, dict)
        for value in (engine, ci, release, vpxtool, schemas, runtime_files, previous)
    ):
        raise BundleError("bundle sections are malformed")
    require_sha(engine.get("revision"), SHA40, "engine revision")
    require_sha(engine.get("cargo_lock_sha256"), SHA256, "Cargo.lock digest")
    require_sha(bundle.get("catalog_sha256"), SHA256, "catalog digest")
    require_sha(ci.get("revision"), SHA40, "validation workflow revision")
    require_sha(release.get("revision"), SHA40, "release workflow revision")
    require_sha(vpxtool.get("revision"), SHA40, "VPXTool revision")
    if not isinstance(engine.get("rust_toolchain"), str) or not engine["rust_toolchain"].strip():
        raise BundleError("Rust toolchain pin is missing")
    if not isinstance(vpxtool.get("version"), str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", vpxtool["version"]):
        raise BundleError("VPXTool version is missing or malformed")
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
    bundle["schemas"] = validate_schema_map(bundle.get("schemas"), "bundle")
    if int(bundle["bundle_version"]) >= 4 and "table_review_workspace" not in bundle["schemas"]:
        raise BundleError("bundle v4 or newer must pin the workspace review schema")
    if set(runtime_files) != REQUIRED_RUNTIME_FILES:
        raise BundleError("bundle runtime file identities are incomplete or unsupported")
    for relative, digest in runtime_files.items():
        normalized_repo_path(relative, "runtime file path")
        require_sha(digest, SHA256, f"runtime file digest for {relative}")
    vpxtool_backend(bundle)
    if not bundle["bundle_version"].isdigit():
        raise BundleError("bundle_version is malformed")
    validate_rollback_record(previous, "previous")
    if bundle["bundle_id"] != previous["bundle_id"] or int(
        bundle["bundle_version"]
    ) <= int(previous["bundle_version"]):
        raise BundleError("bundle identity/version must advance its rollback reference")
    return bundle


def load_bundle(path: Path = BUNDLE_PATH) -> dict:
    try:
        bundle = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise BundleError(f"bundle is unavailable or malformed: {error}") from error
    return validate_bundle(bundle)


def verify_bundle(
    checkout: Path, bundle: dict, *, require_merged_workflow: bool = False
) -> dict:
    checkout = checkout.resolve(strict=True)
    engine = bundle["engine"]
    git_clean(checkout)
    head = git_head(checkout)
    if head != bundle["bundle_revision"]:
        raise BundleError("checkout HEAD differs from the immutable bundle revision")
    engine_revision = engine["revision"]
    if not git_is_ancestor(checkout, engine_revision, head):
        raise BundleError("engine revision is not an ancestor of the workflow bundle")
    if not git_is_ancestor(checkout, engine_revision, "origin/main"):
        raise BundleError("engine revision is not merged into origin/main")
    if require_merged_workflow and not git_is_ancestor(
        checkout, head, "origin/main"
    ):
        raise BundleError("workflow bundle revision is not merged into origin/main")
    engine_lock = git_bytes(checkout, engine_revision, "Cargo.lock")
    actual_lock = hashlib.sha256(engine_lock.replace(b"\r\n", b"\n")).hexdigest()
    if actual_lock != engine["cargo_lock_sha256"]:
        raise BundleError("engine Cargo.lock digest differs from the bundle")

    catalog_payload = b"".join(
        git_bytes(checkout, engine_revision, relative) for relative in CATALOG_FILES
    )
    actual_catalog = hashlib.sha256(catalog_payload).hexdigest()
    if actual_catalog != bundle["catalog_sha256"]:
        raise BundleError("engine compatibility catalog digest differs from the bundle")

    for section_name in ("validation_workflow", "release_workflow"):
        section = bundle[section_name]
        section["path"] = normalized_repo_path(
            section.get("path"), f"{section_name} path"
        )
        if section["revision"] != head:
            raise BundleError(f"{section_name} is mixed with checkout revision")
        if not git_file_matches(checkout, section["path"]):
            raise BundleError(f"{section_name} working-tree content differs from pinned commit")

    for relative, expected in bundle["runtime_files"].items():
        actual = normalized_source_sha256(git_bytes(checkout, head, relative))
        if actual != expected:
            raise BundleError(f"runtime file digest differs from bundle: {relative}")
        if not git_file_matches(checkout, relative):
            raise BundleError(f"runtime file working-tree content differs from pinned commit: {relative}")

    for name, relative in bundle["schemas"].items():
        if not git_file_matches(checkout, relative):
            raise BundleError(f"required schema {name} differs from pinned commit")

    for relative in CATALOG_FILES:
        if not git_file_matches(checkout, relative):
            raise BundleError(
                f"compatibility catalog is not tracked at workflow revision: {relative}"
            )

    try:
        trusted_ci = json.loads(
            git_bytes(checkout, head, "scripts/vpx-table-ci-pins.json")
        )
        trusted_vpxtool = json.loads(
            git_bytes(checkout, engine_revision, "scripts/vpxtool-pin.json")
        )
        workflow_vpxtool = json.loads(
            git_bytes(checkout, head, "scripts/vpxtool-pin.json")
        )
        embedded_source = vpxtool_provenance.pinned_source_identity(
            checkout, engine_revision
        )
    except (json.JSONDecodeError, ValueError) as error:
        raise BundleError(f"trusted engine or VPXTool provenance is invalid: {error}") from error
    if embedded_source is None:
        raise BundleError("bundle engine does not contain an embedded VPXTool backend")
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
    pins = (trusted_ci["vpxtool"], trusted_vpxtool, workflow_vpxtool)
    if any(
        pin.get("version") != vpxtool["version"]
        or pin.get("revision") != vpxtool["revision"]
        for pin in pins
    ):
        raise BundleError("VPXTool identity differs from trusted pin files")
    if (
        embedded_source["version"] != vpxtool["version"]
        or embedded_source["upstream_revision"] != vpxtool["revision"]
        or vpxtool_backend(bundle) != "embedded"
    ):
        raise BundleError("bundle VPXTool backend differs from embedded engine provenance")

    return {
        "bundle_id": bundle["bundle_id"],
        "bundle_version": bundle["bundle_version"],
        "bundle_revision": bundle["bundle_revision"],
        "engine_revision": bundle["engine"]["revision"],
        "catalog_sha256": actual_catalog,
        "cargo_lock_sha256": actual_lock,
        "vpxtool_source_sha256": embedded_source["source_sha256"],
        "vpxtool_backend": "embedded",
        "vpxtool": bundle["vpxtool"],
    }


def verify_embedded_binary(binary: Path, bundle: dict, checkout: Path) -> dict:
    embedded_source = vpxtool_provenance.pinned_source_identity(
        checkout, bundle["engine"]["revision"]
    )
    if embedded_source is None or vpxtool_backend(bundle) != "embedded":
        raise BundleError("promotion requires a source-verified embedded VPXTool")
    try:
        return vpxtool_provenance.verify_embedded(
            binary, embedded_source, bundle["vpxtool"]
        )
    except (OSError, ValueError) as error:
        raise BundleError(
            f"engine binary does not match the embedded backend: {error}"
        ) from error


def read_consumer_caller(
    checkout: Path,
    relative: str,
    workflow_repository: str,
    workflow_path: str,
) -> tuple[bytes, re.Match[bytes]]:
    if not git_file_matches(checkout, relative):
        raise BundleError(f"consumer caller is not tracked and unchanged: {relative}")
    path = checkout.joinpath(*PurePosixPath(relative).parts)
    try:
        content = path.read_bytes()
    except OSError as error:
        raise BundleError(f"consumer caller is unavailable: {relative}: {error}") from error
    reference = f"{workflow_repository}/{workflow_path}@".encode("ascii")
    pattern = re.compile(
        rb"(?m)^([ \t]*uses:[ \t]*"
        + re.escape(reference)
        + rb")([0-9a-f]{40})([ \t]*\r?)$"
    )
    matches = list(pattern.finditer(content))
    if len(matches) != 1:
        raise BundleError(
            f"consumer caller must contain exactly one immutable workflow pin: {relative}"
        )
    return content, matches[0]


def prepare_consumer_pr(
    checkout: Path,
    consumer: str,
    bundle: dict,
    write: bool = False,
    *,
    bundle_checkout: Path,
    binary: Path,
) -> dict:
    repository = CONSUMERS.get(consumer)
    if repository is None:
        raise BundleError("consumer must be template or example")
    bundle_checkout = bundle_checkout.resolve(strict=True)
    verify_bundle(bundle_checkout, bundle, require_merged_workflow=True)
    verify_embedded_binary(binary, bundle, bundle_checkout)
    checkout = checkout.resolve(strict=True)
    git_clean(checkout)
    head = git_head(checkout)
    main = subprocess.run(
        ["git", "-C", str(checkout), "rev-parse", "--verify", "refs/remotes/origin/main"],
        capture_output=True,
        text=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if main.returncode != 0 or git_head(checkout) != main.stdout.strip():
        raise BundleError("consumer checkout is not at the current origin/main")
    remote = subprocess.run(
        ["git", "-C", str(checkout), "remote", "get-url", "origin"],
        capture_output=True,
        text=True,
        stdin=subprocess.DEVNULL,
        timeout=30,
        check=False,
    )
    if remote.returncode != 0 or not remote_matches_repository(
        remote.stdout.strip(), repository
    ):
        raise BundleError(f"consumer checkout origin is not {repository}")
    relative = "scripts/trusted-pipeline.json"
    if not git_file_matches(checkout, relative):
        raise BundleError("consumer trusted-pipeline.json is not tracked and unchanged")
    path = checkout.joinpath(*PurePosixPath(relative).parts)
    try:
        current = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise BundleError(f"consumer trusted pipeline is malformed: {error}") from error
    schema_version = current.get("schema_version") if isinstance(current, dict) else None
    if (
        not isinstance(current, dict)
        or isinstance(schema_version, bool)
        or not isinstance(schema_version, int)
        or schema_version != 1
    ):
        raise BundleError("consumer trusted-pipeline schema is unsupported")
    if current.get("workflow_repository") != bundle["validation_workflow"]["repository"]:
        raise BundleError("consumer workflow repository differs from the bundle")
    callers = {}
    caller_contents = {}
    caller_matches = {}
    for workflow_key, caller_path in CONSUMER_CALLER_FILES.items():
        content, match = read_consumer_caller(
            checkout,
            caller_path,
            bundle[workflow_key]["repository"],
            bundle[workflow_key]["path"],
        )
        callers[workflow_key] = match.group(2).decode("ascii")
        caller_contents[workflow_key] = content
        caller_matches[workflow_key] = match
    current_revisions = {
        "validation_workflow": current.get("workflow_revision"),
        "release_workflow": current.get("release_workflow_revision"),
    }
    if callers != current_revisions:
        raise BundleError("consumer caller references differ from trusted-pipeline pins")
    target_revisions = {
        key: bundle[key]["revision"] for key in CONSUMER_CALLER_FILES
    }
    if current_revisions == target_revisions:
        return {
            "consumer": repository,
            "base_revision": head,
            "pin_path": relative,
            "before": current,
            "after": current,
            "callers": callers,
            "file_changes": [],
            "changed": False,
            "automatic_approval": False,
            "automatic_merge": False,
            "automatic_publication": False,
        }
    if (
        current.get("workflow_revision")
        != bundle["previous"]["validation_workflow_revision"]
        or current.get("release_workflow_revision")
        != bundle["previous"]["release_workflow_revision"]
    ):
        raise BundleError("consumer pins do not match the bundle's rollback workflow")
    updated = dict(current)
    updated["workflow_revision"] = bundle["validation_workflow"]["revision"]
    updated["release_workflow_revision"] = bundle["release_workflow"]["revision"]
    pin_bytes = (json.dumps(updated, indent=2) + "\n").encode("utf-8")
    file_updates = {relative: pin_bytes}
    file_changes = [{
        "path": relative,
        "before_sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        "after_sha256": hashlib.sha256(pin_bytes).hexdigest(),
    }]
    updated_callers = {}
    for workflow_key, caller_path in CONSUMER_CALLER_FILES.items():
        content = caller_contents[workflow_key]
        match = caller_matches[workflow_key]
        revision_start, revision_end = match.span(2)
        after = (
            content[:revision_start]
            + target_revisions[workflow_key].encode("ascii")
            + content[revision_end:]
        )
        file_updates[caller_path] = after
        file_changes.append({
            "path": caller_path,
            "before_sha256": hashlib.sha256(content).hexdigest(),
            "after_sha256": hashlib.sha256(after).hexdigest(),
        })
        updated_callers[workflow_key] = target_revisions[workflow_key]
        if callers[workflow_key] != bundle["previous"][
            f"{workflow_key}_revision"
        ]:
            raise BundleError("consumer workflow callers do not match the rollback pins")
    body = (
        f"Promote `{bundle['bundle_id']}` bundle v{bundle['bundle_version']} for "
        f"`{repository}`.\n\n"
        f"- Validation workflow: `{bundle['validation_workflow']['revision']}`\n"
        f"- Release workflow: `{bundle['release_workflow']['revision']}`\n"
        "- Updated both reusable workflow caller references and trusted pins.\n"
        f"- Engine: `{bundle['engine']['revision']}`; Cargo.lock SHA-256: "
        f"`{bundle['engine']['cargo_lock_sha256']}`\n"
        f"- VPXTool backend: `{vpxtool_backend(bundle)}` "
        f"({bundle['vpxtool']['version']}, `{bundle['vpxtool']['revision']}`)\n"
        f"- Catalog SHA-256: `{bundle['catalog_sha256']}`\n"
        "- Automatic approval, merge, and publication: **disabled**.\n"
        "- Verify the generated starter bootstrap and populated-consumer path before promoting the next repository.\n"
    )
    plan = {
        "consumer": repository,
        "base_revision": head,
        "pin_path": relative,
        "before": current,
        "after": updated,
        "callers_before": callers,
        "callers_after": updated_callers,
        "file_changes": file_changes,
        "changed": current != updated,
        "pull_request": {
            "title": f"Promote reviewed VPX tooling bundle v{bundle['bundle_version']}",
            "body": body,
            "base": "main",
            "draft": False,
        },
        "automatic_approval": False,
        "automatic_merge": False,
        "automatic_publication": False,
    }
    if write and plan["changed"]:
        for relative_path, content in file_updates.items():
            checkout.joinpath(*PurePosixPath(relative_path).parts).write_bytes(content)
    return plan


def rollback_plan(bundle: dict, to_version: str | None = None) -> dict:
    previous = bundle["previous"]
    while to_version is not None and previous["bundle_version"] != to_version:
        previous = previous.get("previous")
        if previous is None:
            raise BundleError(f"bundle v{to_version} is not in the rollback chain")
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
        "vpxtool_backend": vpxtool_backend(previous, "rollback"),
        "publication": "none",
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subcommands = parser.add_subparsers(dest="command", required=True)
    verify = subcommands.add_parser("verify")
    verify.add_argument("--checkout", required=True)
    verify.add_argument("--bundle", default=str(BUNDLE_PATH))
    verify.add_argument("--binary")
    promote = subcommands.add_parser("promote")
    promote.add_argument("--checkout", required=True)
    promote.add_argument("--bundle", default=str(BUNDLE_PATH))
    promote.add_argument("--binary", required=True)
    pin_update = subcommands.add_parser("prepare-consumer-pr")
    pin_update.add_argument("--checkout", required=True)
    pin_update.add_argument("--consumer", choices=tuple(CONSUMERS), required=True)
    pin_update.add_argument("--bundle", default=str(BUNDLE_PATH))
    pin_update.add_argument("--bundle-checkout", required=True)
    pin_update.add_argument("--binary", required=True)
    pin_update.add_argument("--write", action="store_true")
    rollback = subcommands.add_parser("rollback")
    rollback.add_argument("--bundle", default=str(BUNDLE_PATH)
    )
    rollback.add_argument("--to-version")
    args = parser.parse_args()
    try:
        bundle = load_bundle(Path(args.bundle))
        if args.command == "rollback":
            print(json.dumps(rollback_plan(bundle, args.to_version), indent=2))
            return 0
        if args.command == "prepare-consumer-pr":
            plan = prepare_consumer_pr(
                Path(args.checkout),
                args.consumer,
                bundle,
                args.write,
                bundle_checkout=Path(args.bundle_checkout),
                binary=Path(args.binary),
            )
            print(json.dumps(plan, indent=2))
            return 0
        receipt = verify_bundle(
            Path(args.checkout),
            bundle,
            require_merged_workflow=args.command == "promote",
        )
        if args.binary:
            receipt["vpxtool_binary"] = verify_embedded_binary(
                Path(args.binary), bundle, Path(args.checkout).resolve(strict=True)
            )
        if args.command == "promote":
            if not args.binary:
                raise BundleError("promotion requires --binary for backend verification")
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
