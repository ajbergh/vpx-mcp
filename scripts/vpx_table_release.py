"""Trusted automation for reusable table release dry-run validation and gated publication."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

try:
    from scripts import vpx_table_ci as table_ci
except ImportError:  # Direct invocation from scripts/
    import vpx_table_ci as table_ci


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW_REF_PREFIX = "ajbergh/vpx-mcp/.github/workflows/vpx-table-release.yml"
SEMVER_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9][A-Za-z0-9.-]*)?$")
BRANCH_RE = re.compile(r"^[A-Za-z0-9_.-]+$")
ALLOWLISTED_PROJECT_DOCS = {
    "CREDITS.md",
    "DISTRIBUTION.md",
    "CHANGELOG.md",
    "LICENSE",
    "PLAYTEST.md",
}
FORBIDDEN_EXTENSIONS = {
    ".rom", ".nv", ".nvram", ".exe", ".dll", ".bat", ".cmd", ".ps1", ".vbs", ".sh", ".py",
}
MAX_RELEASE_INPUT_BYTES = 256 * 1024
MAX_ALLOWLISTED_DOC_BYTES = 512 * 1024


class ReleaseError(ValueError):
    pass


@dataclass(frozen=True)
class ReleaseContext:
    event_name: str
    commit_sha: str
    default_branch: str
    release_version: str
    tag: str
    repository: str
    publish_requested: bool
    workflow_sha: str


def _nonempty_str(value: object, name: str, max_len: int = 512) -> str:
    if (
        not isinstance(value, str)
        or not value.strip()
        or len(value) > max_len
        or any(ord(ch) < 32 and ch not in "\n\r\t" for ch in value)
    ):
        raise ReleaseError(f"{name} must be a non-empty bounded string")
    return value.strip()


def _safe_relative_file(value: str, name: str) -> PurePosixPath:
    win = PureWindowsPath(value)
    if not value or "\x00" in value or "\\" in value or win.is_absolute() or win.drive:
        raise ReleaseError(f"{name} must be a relative forward-slash path")
    posix = PurePosixPath(value)
    if posix.is_absolute() or not posix.parts or any(p in {"", ".", "..", ".git"} for p in posix.parts):
        raise ReleaseError(f"{name} escapes the project directory or targets Git metadata")
    return posix


def _run_git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        text=True,
        timeout=30,
        check=False,
    )


def resolve_release_context(
    event_name: str,
    event: dict,
    github_sha: str,
    github_ref: str,
    github_repository: str,
    workflow_ref: str,
    workflow_sha: str,
    release_version: str,
    default_branch: str,
    approved_revision: str,
    publish_requested: bool,
) -> ReleaseContext:
    if not isinstance(event, dict):
        raise ReleaseError("GitHub event payload must be an object")
    try:
        table_ci._sha(workflow_sha, "reusable workflow SHA")
        table_ci._sha(github_sha, "run SHA")
        table_ci._repository(github_repository, "repository")
    except table_ci.ValidationError as error:
        raise ReleaseError(str(error)) from error

    match = re.fullmatch(re.escape(WORKFLOW_REF_PREFIX) + r"@([0-9a-f]{40})", workflow_ref)
    if not match or match.group(1) != workflow_sha:
        raise ReleaseError(
            "Reusable table release workflow must be pinned by canonical repository and full 40-char SHA"
        )

    if not SEMVER_RE.fullmatch(release_version):
        raise ReleaseError("release-version must be a valid semantic version (X.Y.Z[-prerelease])")
    if not BRANCH_RE.fullmatch(default_branch):
        raise ReleaseError("default branch name is invalid")
    tag = f"v{release_version}"

    if event_name == "pull_request" or "pull_request" in event:
        raise ReleaseError("pull_request events are unmerged and cannot build or publish a table release")
    if event_name not in {"push", "workflow_dispatch"}:
        raise ReleaseError(f"unsupported release event '{event_name}'; use tag push or workflow_dispatch")

    if event_name == "push":
        if github_ref != f"refs/tags/{tag}":
            raise ReleaseError(
                f"tag push ref '{github_ref}' must match requested tag 'refs/tags/{tag}'"
            )
    else:
        allowed_refs = {f"refs/heads/{default_branch}", f"refs/tags/{tag}"}
        if github_ref not in allowed_refs:
            raise ReleaseError(
                f"workflow_dispatch ref '{github_ref}' must be the protected default branch or tag '{tag}'"
            )

    supplied = approved_revision.strip()
    if supplied:
        try:
            table_ci._sha(supplied, "approved-revision")
        except table_ci.ValidationError as error:
            raise ReleaseError(str(error)) from error
        if supplied != github_sha:
            raise ReleaseError("approved-revision does not match the checked-out run SHA")

    return ReleaseContext(
        event_name=event_name,
        commit_sha=github_sha,
        default_branch=default_branch,
        release_version=release_version,
        tag=tag,
        repository=github_repository,
        publish_requested=bool(publish_requested),
        workflow_sha=workflow_sha,
    )


def verify_merged_and_unused_tag(
    checkout: Path,
    commit_sha: str,
    default_branch: str,
    tag: str,
    event_name: str = "workflow_dispatch",
    remote_tags: dict[str, str] | set[str] | None = None,
    existing_releases: set[str] | None = None,
    check_remote: bool = True,
) -> None:
    try:
        table_ci._sha(commit_sha, "commit SHA")
    except table_ci.ValidationError as error:
        raise ReleaseError(str(error)) from error

    head_res = _run_git(checkout, "rev-parse", "--verify", "HEAD")
    if head_res.returncode != 0 or head_res.stdout.strip() != commit_sha:
        raise ReleaseError("checked-out revision does not match expected release commit")

    status_res = _run_git(checkout, "status", "--porcelain", "--untracked-files=all")
    if status_res.returncode != 0 or status_res.stdout.strip():
        raise ReleaseError("release checkout is dirty; refusing unverified workspace")

    # Verify commit is merged on the protected default branch.
    base_ref = f"refs/remotes/origin/{default_branch}"
    check_base = _run_git(checkout, "rev-parse", "--verify", base_ref)
    if check_base.returncode != 0:
        base_ref = f"refs/heads/{default_branch}"
        if _run_git(checkout, "rev-parse", "--verify", base_ref).returncode != 0:
            raise ReleaseError(f"default branch '{default_branch}' is unavailable to verify merge ancestry")

    anc = _run_git(checkout, "merge-base", "--is-ancestor", commit_sha, base_ref)
    if anc.returncode != 0:
        raise ReleaseError(
            f"unmerged input refused: commit {commit_sha} is not merged into {default_branch}"
        )

    # Refuse reused tags and existing releases.
    if remote_tags is not None:
        if isinstance(remote_tags, set):
            if tag in remote_tags:
                raise ReleaseError(f"reused tag refused: tag '{tag}' already exists")
        elif tag in remote_tags:
            if event_name != "push" or remote_tags[tag] != commit_sha:
                raise ReleaseError(f"reused tag refused: tag '{tag}' already exists")
    elif check_remote:
        ls_tags = _run_git(checkout, "ls-remote", "--tags", "origin", f"refs/tags/{tag}")
        if ls_tags.returncode != 0:
            raise ReleaseError("unable to query remote tags to verify tag uniqueness")
        lines = [line.strip() for line in ls_tags.stdout.splitlines() if line.strip()]
        if lines:
            target_sha = lines[0].split()[0]
            if event_name != "push" or target_sha != commit_sha:
                raise ReleaseError(f"reused tag refused: remote tag '{tag}' already exists")

    if existing_releases is not None and tag in existing_releases:
        raise ReleaseError(f"reused release refused: GitHub release '{tag}' already exists")


def _is_link(path: Path) -> bool:
    return path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction())


def require_effective_script_coverage(
    scripts: object, publish_requested: bool
) -> None:
    complete = isinstance(scripts, dict) and scripts.get("coverage_complete") is True
    if publish_requested and not complete:
        raise ReleaseError(
            "publication requires complete effective-script coverage"
        )


def require_complete_release_compatibility(
    report: object, publish_requested: bool
) -> None:
    complete = isinstance(report, dict) and report.get("complete") is True
    profiles = report.get("profiles") if isinstance(report, dict) else None
    if not isinstance(profiles, list) or not profiles:
        complete = False
    else:
        for profile in profiles:
            snapshot = profile.get("snapshot") if isinstance(profile, dict) else None
            checks = snapshot.get("checks") if isinstance(snapshot, dict) else None
            scripts = profile.get("scripts") if isinstance(profile, dict) else None
            if (
                not isinstance(checks, list)
                or not checks
                or any(
                    not isinstance(check, dict)
                    or check.get("status") != "complete"
                    for check in checks
                )
                or not isinstance(scripts, dict)
                or scripts.get("coverage_complete") is not True
            ):
                complete = False
    if publish_requested and not complete:
        raise ReleaseError(
            "publication requires complete static compatibility evidence"
        )


def _require_exact_keys(obj: dict, required: set[str], optional: set[str], label: str) -> None:
    missing = required - set(obj)
    extra = set(obj) - (required | optional)
    if missing:
        raise ReleaseError(f"{label} is missing required fields: {sorted(missing)}")
    if extra:
        raise ReleaseError(f"{label} contains unexpected fields: {sorted(extra)}")


def load_release_metadata(
    project_root: Path,
    manifest_rel_path: str,
    release_version: str,
    target: str,
    commit_sha: str,
) -> tuple[dict, str, list[Path]]:
    posix = _safe_relative_file(manifest_rel_path, "release-manifest")
    manifest_path = project_root / Path(*posix.parts)
    if _is_link(manifest_path) or not manifest_path.is_file():
        raise ReleaseError("release metadata manifest is missing or is a link")
    if manifest_path.stat().st_size > MAX_RELEASE_INPUT_BYTES:
        raise ReleaseError("release metadata manifest exceeds 256 KiB limit")
    raw_bytes = manifest_path.read_bytes()
    metadata_sha256 = hashlib.sha256(raw_bytes).hexdigest()
    try:
        data = json.loads(raw_bytes.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ReleaseError(f"release metadata manifest is malformed JSON: {error}") from error

    if not isinstance(data, dict) or data.get("schema_version") != 1:
        raise ReleaseError("release metadata manifest must use schema_version 1")
    _require_exact_keys(
        data,
        {"schema_version", "version", "credits", "rights", "known_limitations"},
        {"dependencies", "manual_evidence", "allowlisted_docs"},
        "release metadata",
    )
    if data.get("version") != release_version:
        raise ReleaseError("release metadata version differs from requested release-version")

    proj_toml_path = project_root / "vpx-project.toml"
    if _is_link(proj_toml_path) or not proj_toml_path.is_file():
        raise ReleaseError("vpx-project.toml is missing or invalid")
    proj_toml = tomllib.loads(proj_toml_path.read_text(encoding="utf-8"))
    if proj_toml.get("toolchain", {}).get("vpx_target") != target:
        raise ReleaseError("project manifest target differs from requested release target")
    if proj_toml.get("project", {}).get("version") != release_version:
        raise ReleaseError("vpx-project.toml project.version differs from requested release-version")

    # Validate rights (fail closed on missing or incomplete rights).
    rights = data.get("rights")
    if not isinstance(rights, dict):
        raise ReleaseError("missing rights block in release metadata")
    _require_exact_keys(
        rights,
        {
            "license",
            "redistribution_authorized",
            "third_party_cleared",
            "roms_excluded",
            "authorization_reference",
        },
        set(),
        "rights",
    )
    license_name = _nonempty_str(rights.get("license"), "rights.license", 128)
    auth_ref = _nonempty_str(rights.get("authorization_reference"), "rights.authorization_reference", 256)
    if (
        rights.get("redistribution_authorized") is not True
        or rights.get("third_party_cleared") is not True
        or rights.get("roms_excluded") is not True
    ):
        raise ReleaseError(
            "missing rights: redistribution_authorized, third_party_cleared, and roms_excluded must all be true"
        )
    validated_rights = {
        "license": license_name,
        "redistribution_authorized": True,
        "third_party_cleared": True,
        "roms_excluded": True,
        "authorization_reference": auth_ref,
    }

    # Credits
    raw_credits = data.get("credits")
    if not isinstance(raw_credits, list) or not raw_credits:
        raise ReleaseError("release metadata must include at least one credit entry")
    credits_list = []
    for idx, entry in enumerate(raw_credits):
        if not isinstance(entry, dict):
            raise ReleaseError(f"credits[{idx}] must be an object")
        _require_exact_keys(entry, {"name", "role", "attribution"}, set(), f"credits[{idx}]")
        credits_list.append({
            "name": _nonempty_str(entry.get("name"), f"credits[{idx}].name", 128),
            "role": _nonempty_str(entry.get("role"), f"credits[{idx}].role", 128),
            "attribution": _nonempty_str(entry.get("attribution"), f"credits[{idx}].attribution", 256),
        })

    # Dependencies
    raw_deps = data.get("dependencies", [])
    if not isinstance(raw_deps, list):
        raise ReleaseError("dependencies must be an array")
    dependencies = []
    for idx, dep in enumerate(raw_deps):
        if not isinstance(dep, dict) or not isinstance(dep.get("optional"), bool):
            raise ReleaseError(f"dependencies[{idx}] is malformed")
        _require_exact_keys(
            dep,
            {"name", "kind", "version_or_constraint", "optional", "note"},
            set(),
            f"dependencies[{idx}]",
        )
        dependencies.append({
            "name": _nonempty_str(dep.get("name"), f"dependencies[{idx}].name", 128),
            "kind": _nonempty_str(dep.get("kind"), f"dependencies[{idx}].kind", 64),
            "version_or_constraint": _nonempty_str(
                dep.get("version_or_constraint"), f"dependencies[{idx}].version_or_constraint", 128
            ),
            "optional": dep["optional"],
            "note": _nonempty_str(dep.get("note"), f"dependencies[{idx}].note", 256),
        })

    # Manual evidence (check commit SHA up front for stale sign-offs).
    raw_manual = data.get("manual_evidence", [])
    if not isinstance(raw_manual, list):
        raise ReleaseError("manual_evidence must be an array")
    manual_evidence = []
    for idx, item in enumerate(raw_manual):
        if not isinstance(item, dict):
            raise ReleaseError(f"manual_evidence[{idx}] must be an object")
        _require_exact_keys(
            item,
            {
                "tester_role",
                "environment",
                "player_build",
                "platform",
                "reviewed_commit_sha",
                "reviewed_output_sha256",
                "result",
                "notes",
            },
            {"reviewed_extracted_tree_sha256"},
            f"manual_evidence[{idx}]",
        )
        reviewed_commit = item.get("reviewed_commit_sha")
        if reviewed_commit != commit_sha:
            raise ReleaseError(
                f"stale sign-off: manual_evidence[{idx}] targets commit {reviewed_commit}, expected {commit_sha}"
            )
        reviewed_output = item.get("reviewed_output_sha256")
        try:
            table_ci._sha(reviewed_output, f"manual_evidence[{idx}].reviewed_output_sha256", table_ci.SHA256_RE)
        except table_ci.ValidationError as error:
            raise ReleaseError(str(error)) from error
        ext_tree = item.get("reviewed_extracted_tree_sha256")
        if ext_tree is not None:
            try:
                table_ci._sha(ext_tree, f"manual_evidence[{idx}].reviewed_extracted_tree_sha256", table_ci.SHA256_RE)
            except table_ci.ValidationError as error:
                raise ReleaseError(str(error)) from error
        pb = item.get("player_build")
        if not isinstance(pb, int) or isinstance(pb, bool) or pb <= 0:
            raise ReleaseError(f"manual_evidence[{idx}].player_build must be a positive integer")
        platform = item.get("platform")
        if platform not in {"windows", "linux", "macos"}:
            raise ReleaseError(f"manual_evidence[{idx}].platform is invalid")
        result = item.get("result")
        if result not in {"pass", "partial", "fail"}:
            raise ReleaseError(f"manual_evidence[{idx}].result must be pass, partial, or fail")
        manual_evidence.append({
            "tester_role": _nonempty_str(item.get("tester_role"), f"manual_evidence[{idx}].tester_role", 64),
            "environment": _nonempty_str(item.get("environment"), f"manual_evidence[{idx}].environment", 128),
            "player_build": pb,
            "platform": platform,
            "reviewed_commit_sha": reviewed_commit,
            "reviewed_output_sha256": reviewed_output,
            "reviewed_extracted_tree_sha256": ext_tree,
            "result": result,
            "notes": _nonempty_str(item.get("notes"), f"manual_evidence[{idx}].notes", 512),
        })

    # Known limitations
    raw_limits = data.get("known_limitations")
    if not isinstance(raw_limits, list) or not raw_limits:
        raise ReleaseError("release metadata must declare known_limitations")
    known_limitations = [
        _nonempty_str(item, f"known_limitations[{idx}]", 512)
        for idx, item in enumerate(raw_limits)
    ]

    # Allowlisted extra docs (strictly validated; reject any non-allowlisted or forbidden file)
    raw_docs = data.get("allowlisted_docs", [])
    if not isinstance(raw_docs, list):
        raise ReleaseError("allowlisted_docs must be an array")
    doc_paths: list[Path] = []
    seen_names: set[str] = set()
    proj_resolved = project_root.resolve(strict=True)
    for rel in raw_docs:
        if not isinstance(rel, str):
            raise ReleaseError("allowlisted_docs entries must be strings")
        doc_posix = _safe_relative_file(rel, "allowlisted_docs entry")
        if doc_posix.name not in ALLOWLISTED_PROJECT_DOCS:
            raise ReleaseError(
                f"unauthorized file in allowlisted_docs: '{rel}' is outside {sorted(ALLOWLISTED_PROJECT_DOCS)}"
            )
        if doc_posix.suffix.casefold() in FORBIDDEN_EXTENSIONS:
            raise ReleaseError(f"forbidden file extension in allowlisted_docs: '{rel}'")
        if doc_posix.name in seen_names:
            raise ReleaseError(f"duplicate allowlisted doc '{doc_posix.name}'")
        seen_names.add(doc_posix.name)
        candidate = (proj_resolved / Path(*doc_posix.parts))
        if _is_link(candidate) or not candidate.is_file():
            raise ReleaseError(f"allowlisted doc is missing or is a link: '{rel}'")
        resolved = candidate.resolve(strict=True)
        resolved.relative_to(proj_resolved)
        if resolved.stat().st_size > MAX_ALLOWLISTED_DOC_BYTES:
            raise ReleaseError(f"allowlisted doc exceeds 512 KiB limit: '{rel}'")
        doc_paths.append(resolved)

    normalized = {
        "schema_version": 1,
        "version": release_version,
        "credits": credits_list,
        "rights": validated_rights,
        "dependencies": dependencies,
        "manual_evidence": manual_evidence,
        "known_limitations": known_limitations,
    }
    return normalized, metadata_sha256, doc_paths


def verify_manual_signoff_against_artifact(
    manual_evidence: list[dict],
    output_sha256: str,
    extracted_tree_sha256: str,
    publish_requested: bool,
    equivalence_allowed: bool,
) -> None:
    if publish_requested and not any(item["result"] == "pass" for item in manual_evidence):
        raise ReleaseError("publication requires at least one passing manual_evidence sign-off")

    for idx, item in enumerate(manual_evidence):
        if item["reviewed_output_sha256"] == output_sha256:
            continue
        if (
            equivalence_allowed
            and item["reviewed_extracted_tree_sha256"] is not None
            and item["reviewed_extracted_tree_sha256"] == extracted_tree_sha256
        ):
            continue
        raise ReleaseError(
            f"stale sign-off: manual_evidence[{idx}] reviewed artifact {item['reviewed_output_sha256']} "
            f"differs from rebuilt artifact {output_sha256} without proven equivalence"
        )


def evaluate_publication_approval(
    policy_var: str,
    approval_json: str,
    publish_requested: bool,
    release_version: str,
    commit_sha: str,
    source_sha256: str,
    manifest_sha256: str,
    embedded_script_sha256: str,
    output_sha256: str,
    extracted_tree_sha256: str,
) -> dict:
    if not publish_requested:
        return {
            "mode": "dry_run",
            "authorized": False,
            "equivalence_used": False,
            "approved_by": None,
        }

    if policy_var != "allow":
        raise ReleaseError(
            "publication refused: external repository variable VPX_TABLE_RELEASE_POLICY must be 'allow'"
        )
    if not approval_json.strip():
        raise ReleaseError(
            "publication refused: external repository variable VPX_TABLE_RELEASE_APPROVAL is missing"
        )
    try:
        approval = json.loads(approval_json)
    except json.JSONDecodeError as error:
        raise ReleaseError(f"VPX_TABLE_RELEASE_APPROVAL is malformed JSON: {error}") from error
    if not isinstance(approval, dict) or approval.get("schema_version") != 1:
        raise ReleaseError("VPX_TABLE_RELEASE_APPROVAL must be schema_version 1")

    expected_keys = {
        "schema_version",
        "release_version",
        "commit_sha",
        "source_sha256",
        "manifest_sha256",
        "embedded_script_sha256",
        "output_sha256",
        "approved_by",
    }
    optional_keys = {"allow_proven_equivalence", "approved_extracted_tree_sha256"}
    if not expected_keys.issubset(approval) or not set(approval).issubset(expected_keys | optional_keys):
        raise ReleaseError("VPX_TABLE_RELEASE_APPROVAL has missing or unexpected fields")

    if approval["release_version"] != release_version:
        raise ReleaseError("approval release_version does not match requested release")
    if approval["commit_sha"] != commit_sha:
        raise ReleaseError("approval commit_sha does not match release commit")
    if approval["source_sha256"] != source_sha256:
        raise ReleaseError("approval source_sha256 does not match rebuilt source inventory")
    if approval["manifest_sha256"] != manifest_sha256:
        raise ReleaseError("approval manifest_sha256 does not match project manifest")
    if approval["embedded_script_sha256"] != embedded_script_sha256:
        raise ReleaseError("approval embedded_script_sha256 does not match built script")
    approved_by = _nonempty_str(approval.get("approved_by"), "approval.approved_by", 128)

    if approval["output_sha256"] == output_sha256:
        return {
            "mode": "publish",
            "authorized": True,
            "equivalence_used": False,
            "approved_by": approved_by,
        }

    # Changed rebuild hash: allow only with explicit proven equivalence over extracted tree + all inputs.
    if (
        approval.get("allow_proven_equivalence") is True
        and approval.get("approved_extracted_tree_sha256") == extracted_tree_sha256
    ):
        return {
            "mode": "publish",
            "authorized": True,
            "equivalence_used": True,
            "approved_by": approved_by,
        }

    raise ReleaseError(
        f"changed rebuild hash refused: built output {output_sha256} differs from approved "
        f"{approval['output_sha256']} and no valid proven equivalence was authorized"
    )


def hash_extracted_tree(extracted_dir: Path) -> str:
    rows = []
    root = extracted_dir.resolve(strict=True)
    for item in sorted(root.rglob("*")):
        if item.is_symlink():
            raise ReleaseError("extracted VPX tree contains a symbolic link")
        rel = item.relative_to(root).as_posix()
        if item.is_dir():
            rows.append([rel, True, 0, ""])
        elif item.is_file():
            rows.append([rel, False, item.stat().st_size, table_ci.file_digest(item)])
    encoded = json.dumps(rows, separators=(",", ":"), ensure_ascii=True).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


def verify_build_toolchain(evidence: dict, tools: table_ci.VerifiedTools, version: str) -> None:
    try:
        toolchain = evidence["toolchain"]
        engine_sha256 = toolchain["vpx_mcp"]["sha256"]
        vpxtool_sha256 = toolchain["vpxtool"]["sha256"]
        vpxtool_version = toolchain["vpxtool_version"]
    except (KeyError, TypeError) as error:
        raise ReleaseError("build receipt is missing toolchain identity") from error
    if (engine_sha256, vpxtool_sha256, vpxtool_version) != (
        tools.engine_sha256, tools.vpxtool_sha256, version
    ):
        raise ReleaseError("build receipt toolchain differs from the verified release toolchain")


def render_release_notes(manifest: dict) -> str:
    lines = [
        f"# {manifest['project']['name']} {manifest['tag']}",
        "",
        "Static validation does not execute table scripts or certify gameplay unless separate manual playtest evidence is listed below.",
        "",
        "## Release identity",
        f"- Version: `{manifest['release_version']}` (tag `{manifest['tag']}`)",
        f"- Commit: `{manifest['commit']['sha']}` (merged on `{manifest['commit']['default_branch']}`)",
        f"- Target: `{manifest['project']['target']}`",
        f"- Candidate VPX SHA-256: `{manifest['output']['sha256']}`",
        f"- Extracted Tree SHA-256: `{manifest['output']['extracted_tree_sha256']}`",
        f"- Source SHA-256: `{manifest['inputs']['source_sha256']}`",
        f"- Build Receipt SHA-256: `{manifest['output']['build_receipt_sha256']}`",
        f"- Engine Revision / SHA-256: `{manifest['toolchain']['engine_revision']}` / `{manifest['toolchain']['engine_sha256']}`",
        f"- VPXTool: `{manifest['toolchain']['vpxtool_version']}` (`{manifest['toolchain']['vpxtool_sha256']}`)",
        f"- Rules Catalog SHA-256: `{manifest['rules']['catalog_sha256']}`",
        f"- Effective Script Selected SHA-256: `{manifest['effective_script']['selected_sha256'] or 'none (incomplete coverage)'}`",
        "",
        "## Rights and credits",
        f"- License: `{manifest['rights']['license']}` (`{manifest['rights']['authorization_reference']}`)",
    ]
    for credit in manifest["credits"]:
        lines.append(f"- {credit['name']} ({credit['role']}): {credit['attribution']}")
    lines.extend(["", "## Dependencies"])
    if manifest["dependencies"]:
        for dep in manifest["dependencies"]:
            opt = "optional" if dep["optional"] else "required"
            lines.append(f"- `{dep['name']}` ({dep['kind']}, {opt}, `{dep['version_or_constraint']}`): {dep['note']}")
    else:
        lines.append("- None declared.")
    counts = manifest["compatibility"]["counts"]
    lines.extend([
        "",
        "## Compatibility and manual evidence",
        f"- Compatibility findings: new={counts['new']}, existing={counts['existing']}, resolved={counts['resolved']}, unassessed={counts['unassessed']} (complete={manifest['compatibility']['complete']})",
    ])
    if manifest["manual_evidence"]:
        for m in manifest["manual_evidence"]:
            lines.append(
                f"- Manual check ({m['tester_role']}, build {m['player_build']} / {m['platform']}): **{m['result']}** — {m['notes']}"
            )
    else:
        lines.append("- No manual playtest sign-offs recorded (dry-run static package only).")
    lines.extend(["", "## Known limitations"])
    for lim in manifest["known_limitations"]:
        lines.append(f"- {lim}")
    lines.extend([
        "",
        "## Recovery and rollback",
        "- Never reuse or force-overwrite a published tag or release.",
        "- Verify `SHA256SUMS.txt` after extracting the release archive.",
        "- To roll back a defective release, revert the offending commit on the default branch, run full validation, and publish a new patch version tag rather than mutating the existing release.",
    ])
    return "\n".join(lines) + "\n"


def package_and_verify_release(
    dist_dir: Path,
    archive_slug: str,
    candidate_vpx: Path,
    provenance_json: Path,
    compatibility_report: dict,
    deployment_report: dict,
    manifest: dict,
    allowlisted_docs: list[Path],
    engine: Path,
) -> tuple[Path, Path]:
    if dist_dir.exists():
        raise ReleaseError(f"release output directory already exists: {dist_dir}")
    if not candidate_vpx.is_file() or candidate_vpx.is_symlink():
        raise ReleaseError("verified candidate VPX is missing or is a symlink")
    if not provenance_json.is_file() or provenance_json.is_symlink():
        raise ReleaseError("canonical provenance.json is missing")

    with tempfile.TemporaryDirectory(prefix="vpx-release-stage-") as temp:
        temp_path = Path(temp)
        stage = temp_path / "package"
        stage.mkdir()

        shutil.copyfile(candidate_vpx, stage / "candidate.vpx")
        shutil.copyfile(provenance_json, stage / "provenance.json")
        (stage / "compatibility.json").write_text(
            json.dumps(compatibility_report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        (stage / "deployment.json").write_text(
            json.dumps(deployment_report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        for doc in allowlisted_docs:
            shutil.copyfile(doc, stage / doc.name)

        manifest_copy = json.loads(json.dumps(manifest))
        # Render release notes first (excluded from packaged_files list until hashed).
        notes_text = render_release_notes(manifest_copy)
        (stage / "RELEASE_NOTES.md").write_text(notes_text, encoding="utf-8")

        # Populate packaged_files before writing release-manifest.json and SHA256SUMS.txt.
        pre_files = sorted(p for p in stage.iterdir() if p.is_file())
        manifest_copy["packaged_files"] = [
            {"name": p.name, "bytes": p.stat().st_size, "sha256": table_ci.file_digest(p)}
            for p in pre_files
        ]
        (stage / "release-manifest.json").write_text(
            json.dumps(manifest_copy, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )

        all_files = sorted(p for p in stage.iterdir() if p.is_file())
        sums = "".join(f"{table_ci.file_digest(p)}  {p.name}\n" for p in all_files)
        (stage / "SHA256SUMS.txt").write_text(sums, encoding="ascii")

        dist_dir.mkdir(parents=True)
        archive_name = f"{archive_slug}-{manifest['tag']}-{manifest['project']['target']}.zip"
        archive_path = dist_dir / archive_name
        with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for item in sorted(stage.iterdir()):
                if item.is_file():
                    info = zipfile.ZipInfo(item.name, date_time=(2026, 1, 1, 0, 0, 0))
                    info.compress_type = zipfile.ZIP_DEFLATED
                    zf.writestr(info, item.read_bytes())

        archive_sha = table_ci.file_digest(archive_path)
        checksum_path = dist_dir / f"{archive_name}.sha256"
        checksum_path.write_text(f"{archive_sha}  {archive_name}\n", encoding="ascii")

        # Extract and independently verify the packaged release archive!
        verify_dir = temp_path / "extracted-verify"
        verify_dir.mkdir()
        with zipfile.ZipFile(archive_path, "r") as zf:
            for member in zf.infolist():
                if member.is_dir() or "/" in member.filename or "\\" in member.filename or member.filename in {"", ".", ".."}:
                    raise ReleaseError(f"unsafe archive member '{member.filename}'")
            zf.extractall(verify_dir)

        expected_names = {p.name for p in all_files} | {"SHA256SUMS.txt"}
        actual_names = {p.name for p in verify_dir.iterdir() if p.is_file()}
        if actual_names != expected_names:
            raise ReleaseError(
                f"extracted package files differ from allowlist: {sorted(actual_names ^ expected_names)}"
            )

        sums_lines = (verify_dir / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines()
        if len(sums_lines) != len(all_files):
            raise ReleaseError("extracted SHA256SUMS.txt entry count mismatch")
        for line in sums_lines:
            digest_hex, fname = line.split("  ", 1)
            target_file = verify_dir / fname
            if not target_file.is_file() or table_ci.file_digest(target_file) != digest_hex:
                raise ReleaseError(f"extracted package checksum mismatch for {fname}")

        extracted_manifest = json.loads((verify_dir / "release-manifest.json").read_text(encoding="utf-8"))
        if extracted_manifest["output"]["sha256"] != manifest["output"]["sha256"]:
            raise ReleaseError("extracted release-manifest output digest mismatch")

        if engine.is_file():
            verify_res = subprocess.run(
                [str(engine), "--internal-vpxtool", "verify", "--json", str(verify_dir / "candidate.vpx")],
                capture_output=True,
                stdin=subprocess.DEVNULL,
                text=True,
                timeout=120,
                check=False,
            )
            if verify_res.returncode != 0:
                raise ReleaseError(f"extracted candidate.vpx failed VPXTool verify: {verify_res.stderr}")
            parsed_verify = json.loads(verify_res.stdout)
            if not parsed_verify or not parsed_verify[0].get("valid") or parsed_verify[0].get("sha256") != manifest["output"]["sha256"]:
                raise ReleaseError("extracted candidate.vpx VPXTool verify digest mismatch")

        # Update manifest with verified packaged_files and write standalone copy next to dist for CI summary.
        manifest["packaged_files"] = manifest_copy["packaged_files"]
        return archive_path, checksum_path


def _slugify(name: str) -> str:
    slug = re.sub(r"[^A-Za-z0-9._-]+", "-", name.strip()).strip("-").lower()
    return slug or "vpx-table"


def command_resolve() -> None:
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    ctx = resolve_release_context(
        event_name=os.environ["GITHUB_EVENT_NAME"],
        event=event,
        github_sha=os.environ["GITHUB_SHA"],
        github_ref=os.environ["GITHUB_REF"],
        github_repository=os.environ["GITHUB_REPOSITORY"],
        workflow_ref=os.environ["REUSABLE_WORKFLOW_REF"],
        workflow_sha=os.environ["REUSABLE_WORKFLOW_SHA"],
        release_version=os.environ["INPUT_RELEASE_VERSION"],
        default_branch=os.environ.get("DEFAULT_BRANCH", "main"),
        approved_revision=os.environ.get("INPUT_APPROVED_REVISION", ""),
        publish_requested=os.environ.get("INPUT_PUBLISH", "false").lower() == "true",
    )
    ctx_path = Path(os.environ["RUNNER_TEMP"]) / "vpx-table-release-context.json"
    ctx_path.write_text(json.dumps(ctx.__dict__, indent=2) + "\n", encoding="utf-8")
    table_ci.write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
        "commit_sha": ctx.commit_sha,
        "release_version": ctx.release_version,
        "tag": ctx.tag,
        "default_branch": ctx.default_branch,
        "publish_requested": ctx.publish_requested,
        "context_path": ctx_path,
    })


def command_build_and_package() -> None:
    ctx = json.loads(Path(os.environ["RELEASE_CONTEXT_JSON"]).read_text(encoding="utf-8"))
    checkout = Path(os.environ["TABLE_CHECKOUT"])
    project_rel = os.environ["PROJECT_PATH"]
    target = os.environ["INPUT_TARGET"]
    profile = {
        "id": os.environ["INPUT_PROFILE_ID"],
        "player_build": int(os.environ["INPUT_PLAYER_BUILD"]),
        "platform": os.environ["INPUT_PLATFORM"],
    }
    release_manifest_rel = os.environ["INPUT_RELEASE_MANIFEST"]

    verify_merged_and_unused_tag(
        checkout,
        ctx["commit_sha"],
        ctx["default_branch"],
        ctx["tag"],
        event_name=ctx["event_name"],
        check_remote=True,
    )
    project_root = table_ci.verify_checkout(checkout, ctx["commit_sha"], project_rel)
    if (project_root / "build").exists():
        raise ReleaseError("clean release build requires no pre-existing build directory")
    package_path = os.environ.get("INPUT_DEPLOYMENT_PACKAGE_PATH", "").strip()
    if not package_path:
        raise ReleaseError("release requires a revision-bound deployment package")
    deployment_package = table_ci.load_deployment_package(
        project_root,
        package_path,
        profile,
        project_rel,
        ctx["commit_sha"],
    )

    pins = table_ci.load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    tools = table_ci.configured_tools(pins)

    metadata, metadata_sha256, allowlisted_docs = load_release_metadata(
        project_root,
        release_manifest_rel,
        ctx["release_version"],
        target,
        ctx["commit_sha"],
    )

    with tempfile.TemporaryDirectory(prefix="vpx-release-build-") as temp:
        tmp = Path(temp)
        build_json = tmp / "build.json"
        build_md = tmp / "build.md"
        build_command = [
            str(tools.engine), "--table-review", "build",
            "--project", str(project_root),
            "--checkout", str(checkout),
            "--revision", ctx["commit_sha"],
            "--target", target,
            "--json", str(build_json),
            "--markdown", str(build_md),
        ]
        build_res = subprocess.run(
            build_command,
            capture_output=True,
            stdin=subprocess.DEVNULL,
            timeout=600,
            check=False,
        )
        if build_res.returncode != 0:
            raise ReleaseError(f"clean table-review build failed: {build_res.stderr.decode('utf-8', errors='replace')}")
        build_report = json.loads(build_json.read_text(encoding="utf-8"))
        check = build_report["check"]
        if check["status"] != "passed" or check["build_state"] != "verified":
            raise ReleaseError(f"table build did not verify cleanly: status={check['status']}, state={check['build_state']}")

        provenance_path = project_root / "build" / "provenance.json"
        provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
        evidence = provenance["evidence"]
        verify_build_toolchain(evidence, tools, pins["vpxtool"]["version"])
        candidate_vpx = project_root / evidence["output_path"]
        output_sha256 = evidence["output"]["sha256"]
        receipt_sha256 = table_ci.file_digest(provenance_path)

        extracted_dir = tmp / "extracted-candidate"
        ext_res = subprocess.run(
            [str(tools.engine), "--internal-vpxtool", "extract", "-o", str(extracted_dir), str(candidate_vpx)],
            capture_output=True,
            stdin=subprocess.DEVNULL,
            text=True,
            timeout=180,
            check=False,
        )
        if ext_res.returncode != 0:
            raise ReleaseError(f"VPXTool extract failed on built candidate: {ext_res.stderr}")
        extracted_tree_sha256 = hash_extracted_tree(extracted_dir)

        compat_req = json.dumps({
            "schema_version": 1,
            "path": candidate_vpx.name,
            "profiles": [{
                **profile,
                "application_root": "application",
                "preferences_root": "preferences",
            }],
            "detectors": [],
            "limit": 40,
        })
        compat_env = {k: v for k, v in os.environ.items() if not k.startswith("VPX")}
        compat_env["VPX_TABLES_ROOT"] = str(candidate_vpx.parent)
        compat_env.update(table_ci.community_index_environment(tmp))
        compat_env["VPX_SCRIPT_ROOTS"] = json.dumps({
            "application": str(deployment_package["roots"]["application"]["path"]),
            "preferences": str(deployment_package["roots"]["preferences"]["path"]),
        })
        compat_res = subprocess.run(
            [str(tools.engine), "--analyze-compatibility"],
            input=compat_req.encode("utf-8"),
            capture_output=True,
            env=compat_env,
            timeout=120,
            check=False,
        )
        if compat_res.returncode not in {0, 3}:
            raise ReleaseError(f"compatibility analysis failed: {compat_res.stderr.decode('utf-8', errors='replace')}")
        compat_raw = json.loads(compat_res.stdout)
        prof_analysis = compat_raw["profiles"][0]
        require_complete_release_compatibility(
            compat_raw, ctx["publish_requested"]
        )
        checks = prof_analysis["snapshot"]["checks"]
        gaps = sum(1 for c in checks if c["status"] != "complete")
        scripts_info = prof_analysis["scripts"]
        try:
            table_ci.verify_deployment_package_unchanged(deployment_package)
        except table_ci.ValidationError as error:
            raise ReleaseError(
                f"release deployment package changed during review: {error}"
            ) from error
        require_effective_script_coverage(
            scripts_info, ctx["publish_requested"]
        )
        selected = scripts_info.get("selected")
        selected_identity = selected.get("identity") if isinstance(selected, dict) else None
        selected_location = (
            selected.get("location")
            if isinstance(selected, dict) and isinstance(selected.get("location"), dict)
            else None
        )
        root_evidence = scripts_info.get("root_evidence")
        if not isinstance(root_evidence, list) or len(root_evidence) != 2 or not all(
            isinstance(root, dict) for root in root_evidence
        ):
            raise ReleaseError("release effective-script root evidence is incomplete")
        if ctx["publish_requested"]:
            if not isinstance(selected_identity, dict) or not isinstance(selected_location, dict):
                raise ReleaseError(
                    "publication requires a selected, package-bound effective script"
                )
            effective_script = {
                "origin": selected.get("origin"),
                "root_alias": selected_location.get("root_alias"),
                "search_step": selected_location.get("search_step"),
                "relative_file": selected_location.get("relative_file"),
                "selected_sha256": selected_identity.get("sha256"),
                "selected_bytes": selected_identity.get("bytes"),
                "coverage_complete": scripts_info["coverage_complete"],
                "root_evidence": root_evidence,
            }
            try:
                table_ci.verify_deployment_script_evidence(
                    {
                        "profile": profile,
                        "effective_scripts": [effective_script, effective_script],
                    },
                    deployment_package,
                    deployment_package,
                    profile,
                    sides=("candidate",),
                )
            except table_ci.ValidationError as error:
                raise ReleaseError(
                    f"publication requires package-bound effective-script evidence: {error}"
                ) from error

        approval = evaluate_publication_approval(
            os.environ.get("RELEASE_POLICY_VAR", "deny"),
            os.environ.get("RELEASE_APPROVAL_JSON", ""),
            ctx["publish_requested"],
            ctx["release_version"],
            ctx["commit_sha"],
            evidence["source"]["sha256"],
            evidence["manifest_sha256"],
            evidence["embedded_script_sha256"],
            output_sha256,
            extracted_tree_sha256,
        )
        verify_manual_signoff_against_artifact(
            metadata["manual_evidence"],
            output_sha256,
            extracted_tree_sha256,
            ctx["publish_requested"],
            approval["equivalence_used"],
        )

        release_manifest = {
            "schema_version": 1,
            "release_version": ctx["release_version"],
            "tag": ctx["tag"],
            "commit": {
                "sha": ctx["commit_sha"],
                "default_branch": ctx["default_branch"],
                "merged_on_default_branch": True,
            },
            "project": {
                "name": evidence["project_name"],
                "version": evidence["project_version"],
                "target": target,
                "path": project_rel,
            },
            "inputs": {
                "manifest_sha256": evidence["manifest_sha256"],
                "source_sha256": evidence["source"]["sha256"],
                "source_file_count": evidence["source"]["file_count"],
                "source_total_bytes": evidence["source"]["total_bytes"],
                "embedded_script_sha256": evidence["embedded_script_sha256"],
                "release_metadata_sha256": metadata_sha256,
            },
            "output": {
                "filename": candidate_vpx.name,
                "sha256": output_sha256,
                "bytes": evidence["output"]["bytes"],
                "extracted_tree_sha256": extracted_tree_sha256,
                "build_receipt_sha256": receipt_sha256,
            },
            "toolchain": {
                "engine_repository": pins["engine"]["repository"],
                "engine_revision": pins["engine"]["revision"],
                "engine_sha256": tools.engine_sha256,
                "vpxtool_version": pins["vpxtool"]["version"],
                "vpxtool_revision": pins["vpxtool"]["revision"],
                "vpxtool_sha256": tools.vpxtool_sha256,
                "rust_toolchain": pins["engine"]["rust_toolchain"],
            },
            "rules": {
                "catalog_sha256": pins["catalog_sha256"],
                "ruleset": scripts_info["ruleset"],
            },
            "effective_script": {
                "profile": profile,
                "embedded_sha256": scripts_info.get("embedded", {}).get("sha256") if scripts_info.get("embedded") else None,
                "selected_sha256": selected_identity.get("sha256") if selected_identity else None,
                "selected_bytes": selected_identity.get("bytes") if selected_identity else None,
                "origin": selected["origin"] if selected else None,
                "root_alias": selected_location.get("root_alias") if selected_location else None,
                "search_step": selected_location.get("search_step") if selected_location else None,
                "search_policy_sha256": scripts_info["search_policy_sha256"],
                "inventory_sha256": scripts_info["inventory_sha256"],
                "coverage_complete": scripts_info["coverage_complete"],
                "deployment_manifest_sha256": deployment_package["manifest_sha256"],
                "root_evidence": [
                    {
                        key: root[key]
                        for key in (
                            "role",
                            "alias",
                            "status",
                            "inventory_sha256",
                            "script_count",
                            "total_bytes",
                        )
                    }
                    for root in root_evidence
                ],
                "deployment_roots": {
                    role: {
                        key: root[key]
                        for key in (
                            "status",
                            "inventory_sha256",
                            "script_count",
                            "total_bytes",
                        )
                    }
                    for role, root in deployment_package["roots"].items()
                },
            },
            "credits": metadata["credits"],
            "rights": metadata["rights"],
            "dependencies": metadata["dependencies"],
            "compatibility": {
                "counts": {
                    "new": 0,
                    "existing": len(prof_analysis["snapshot"]["findings"]),
                    "resolved": 0,
                    "unassessed": 0,
                },
                "rules_catalog_sha256": pins["catalog_sha256"],
                "checks_with_gaps": gaps,
                "complete": compat_raw["complete"],
            },
            "manual_evidence": metadata["manual_evidence"],
            "known_limitations": metadata["known_limitations"],
            "approval": approval,
            "packaged_files": [],
        }

        compat_summary = {
            "schema_version": 1,
            "counts": release_manifest["compatibility"]["counts"],
            "rules_catalog_sha256": pins["catalog_sha256"],
            "checks_with_gaps": gaps,
            "complete": compat_raw["complete"],
        }
        deployment_summary = {
            "schema_version": 1,
            "commit_sha": ctx["commit_sha"],
            "output_sha256": output_sha256,
            "effective_script": release_manifest["effective_script"],
        }

        dist_dir = Path(os.environ["RUNNER_TEMP"]) / "vpx-table-release-dist"
        archive_path, checksum_path = package_and_verify_release(
            dist_dir,
            _slugify(evidence["project_name"]),
            candidate_vpx,
            provenance_path,
            compat_summary,
            deployment_summary,
            release_manifest,
            allowlisted_docs,
            tools.engine,
        )

        notes_out = Path(os.environ["RUNNER_TEMP"]) / "vpx-table-release-notes.md"
        notes_out.write_text(render_release_notes(release_manifest), encoding="utf-8")
        manifest_out = Path(os.environ["RUNNER_TEMP"]) / "vpx-table-release-manifest.json"
        manifest_out.write_text(
            json.dumps(release_manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary_path:
            with Path(summary_path).open("a", encoding="utf-8") as fh:
                fh.write(notes_out.read_text(encoding="utf-8"))

        table_ci.write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
            "publish_authorized": approval["authorized"],
            "archive_name": archive_path.name,
            "archive_path": archive_path,
            "checksum_path": checksum_path,
            "archive_sha256": table_ci.file_digest(archive_path),
            "output_sha256": output_sha256,
            "extracted_tree_sha256": extracted_tree_sha256,
            "dist_dir": dist_dir,
            "notes_path": notes_out,
            "manifest_path": manifest_out,
        })


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("resolve", "build-and-package"))
    args = parser.parse_args()
    try:
        if args.command == "resolve":
            command_resolve()
        else:
            command_build_and_package()
    except (
        ReleaseError,
        table_ci.ValidationError,
        KeyError,
        TypeError,
        ValueError,
        OSError,
        subprocess.SubprocessError,
    ) as error:
        print(f"VPX_TABLE_RELEASE_ERROR: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
