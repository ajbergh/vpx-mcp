"""Trusted glue for the reusable, read-only VPX table workflow."""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass
import hashlib
import html
import json
import math
import os
from pathlib import Path, PurePosixPath, PureWindowsPath
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

try:
    from scripts import vpxtool_provenance
except ImportError:  # Direct invocation or loading from a companion checkout
    import vpxtool_provenance


ROOT = Path(__file__).resolve().parents[1]
PIN_PATH = ROOT / "scripts" / "vpx-table-ci-pins.json"
ZERO_SHA = "0" * 40
WORKFLOW_REF_PREFIX = "ajbergh/vpx-mcp/.github/workflows/vpx-table-ci.yml"
POLICY_OUTCOMES = {"review_ready", "review_required", "scope_drift", "incomplete_evidence"}
EXIT_CODES = {"review_ready": 0, "review_required": 1, "scope_drift": 1, "incomplete_evidence": 3}
SHA1_RE = re.compile(r"^[0-9a-f]{40}$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
REPOSITORY_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
PROFILE_ID_RE = re.compile(r"^[a-z0-9][a-z0-9-]{0,63}$")
TARGET_RE = re.compile(r"^[0-9]+(?:\.[0-9]+)+$")
FIELD_RE = re.compile(r"^[A-Za-z0-9_. -]{1,128}$")
SCOPE_RE = re.compile(r"^(?:setting|object|asset|dependency):[^\r\n\x00]{1,512}$|^script:effective$")
EVIDENCE_NAME_RE = re.compile(r"^[a-z][a-z0-9-]{0,127}$")
MAX_DEPLOYMENT_PACKAGE_BYTES = 64 * 1024
MAX_SCRIPT_ROOT_FILES = 2_048
MAX_SCRIPT_ROOT_BYTES = 64 * 1024 * 1024


class ValidationError(ValueError):
    pass


@dataclass(frozen=True)
class Revisions:
    event_name: str
    base_sha: str
    head_sha: str
    merge_ref_sha: str | None
    base_repository: str
    head_repository: str
    is_fork: bool
    event_ref: str


def _sha(value: object, name: str, pattern: re.Pattern[str] = SHA1_RE) -> str:
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise ValidationError(f"{name} must be a full lowercase hexadecimal SHA")
    return value


def _repository(value: object, name: str) -> str:
    if not isinstance(value, str) or not REPOSITORY_RE.fullmatch(value):
        raise ValidationError(f"{name} must be owner/repository")
    return value


def resolve_revisions(
    event_name: str,
    event: dict,
    inputs: dict[str, str],
    github_sha: str,
    github_ref: str,
    github_repository: str,
    workflow_ref: str,
    workflow_sha: str,
) -> Revisions:
    if not isinstance(event, dict):
        raise ValidationError("GitHub event payload must be an object")
    _sha(workflow_sha, "reusable workflow SHA")
    if not isinstance(workflow_ref, str):
        raise ValidationError("Reusable workflow reference is missing")
    match = re.fullmatch(
        re.escape(WORKFLOW_REF_PREFIX) + r"@([0-9a-f]{40})",
        workflow_ref,
    )
    if not match or match.group(1) != workflow_sha:
        raise ValidationError(
            "Reusable workflow must use the canonical repository and an immutable full commit SHA"
        )
    github_sha = _sha(github_sha, "workflow run SHA")
    github_repository = _repository(github_repository, "workflow repository")

    supplied_base = inputs.get("base-sha", "").strip()
    supplied_head = inputs.get("head-sha", "").strip()
    supplied_merge = inputs.get("merge-ref-sha", "").strip()

    if event_name == "pull_request":
        pr = event.get("pull_request")
        if not isinstance(pr, dict):
            raise ValidationError("pull_request payload is missing")
        base = pr.get("base")
        head = pr.get("head")
        if not isinstance(base, dict) or not isinstance(head, dict):
            raise ValidationError("pull_request base/head payload is missing")
        base_sha = _sha(base.get("sha"), "pull_request base SHA")
        head_sha = _sha(head.get("sha"), "pull_request head SHA")
        base_repo_data = base.get("repo")
        head_repo_data = head.get("repo")
        if not isinstance(base_repo_data, dict) or not isinstance(head_repo_data, dict):
            raise ValidationError("pull_request base/head repository payload is missing")
        base_repo = _repository(base_repo_data.get("full_name"), "base repository")
        head_repo = _repository(head_repo_data.get("full_name"), "head repository")
        if base_repo.casefold() != github_repository.casefold():
            raise ValidationError("pull_request base repository does not match the workflow repository")
        pr_number = pr.get("number")
        if (
            not isinstance(pr_number, int)
            or isinstance(pr_number, bool)
            or github_ref != f"refs/pull/{pr_number}/merge"
        ):
            raise ValidationError("pull_request merge ref is missing or substituted")
        if supplied_base and supplied_base != base_sha:
            raise ValidationError("caller substituted the pull_request base SHA")
        if supplied_head and supplied_head != head_sha:
            raise ValidationError("caller substituted the pull_request head SHA")
        if supplied_merge and supplied_merge != github_sha:
            raise ValidationError("caller substituted the pull_request merge-ref SHA")
        return Revisions(
            event_name,
            base_sha,
            head_sha,
            github_sha,
            base_repo,
            head_repo,
            base_repo.casefold() != head_repo.casefold(),
            github_ref,
        )

    if event_name == "push":
        base_sha = _sha(event.get("before"), "push before SHA")
        head_sha = _sha(event.get("after"), "push after SHA")
        if base_sha == ZERO_SHA:
            raise ValidationError("push event has no base revision")
        if head_sha != github_sha:
            raise ValidationError("push after SHA does not match the workflow run SHA")
        if supplied_base and supplied_base != base_sha:
            raise ValidationError("caller substituted the push base SHA")
        if supplied_head and supplied_head != head_sha:
            raise ValidationError("caller substituted the push head SHA")
        if supplied_merge:
            raise ValidationError("push events do not have a merge-ref SHA")
        return Revisions(
            event_name, base_sha, head_sha, None,
            github_repository, github_repository, False, github_ref,
        )

    if event_name == "workflow_dispatch":
        if supplied_merge:
            raise ValidationError("workflow_dispatch has no verified merge ref; omit merge-ref-sha")
        base_sha = _sha(supplied_base, "dispatch base SHA")
        head_sha = _sha(supplied_head, "dispatch head SHA")
        if head_sha != github_sha:
            raise ValidationError("dispatch head SHA must equal the workflow run SHA")
        return Revisions(
            event_name, base_sha, head_sha, None,
            github_repository, github_repository, False, github_ref,
        )

    raise ValidationError(f"unsupported caller event: {event_name}")


def load_pins(path: Path = PIN_PATH) -> dict:
    try:
        pins = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ValidationError(f"trusted pin file is unavailable or malformed: {error}") from error
    if not isinstance(pins, dict) or pins.get("schema_version") != 1:
        raise ValidationError("trusted pin file has an unsupported schema")

    engine = pins.get("engine")
    vpxtool = pins.get("vpxtool")
    if not isinstance(engine, dict) or not isinstance(vpxtool, dict):
        raise ValidationError("trusted engine or VPXTool pins are missing")
    _repository(engine.get("repository"), "engine repository pin")
    _sha(engine.get("revision"), "engine revision pin")
    _sha(engine.get("cargo_lock_sha256"), "engine Cargo.lock digest pin", SHA256_RE)
    if not isinstance(engine.get("rust_toolchain"), str) or not re.fullmatch(
        r"[0-9]+\.[0-9]+\.[0-9]+", engine["rust_toolchain"]
    ):
        raise ValidationError("exact Rust toolchain pin is missing or malformed")
    _sha(pins.get("catalog_sha256"), "compatibility catalog digest pin", SHA256_RE)
    version = vpxtool.get("version")
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValidationError("VPXTool version pin is missing or malformed")
    _sha(vpxtool.get("revision"), "VPXTool source revision pin")
    return pins


def catalog_digest(engine_root: Path) -> str:
    files = ("compatibility-rules-v2.json", "compatibility-detectors-v1.json")
    try:
        payload = b"".join((engine_root / "data" / name).read_bytes() for name in files)
    except OSError as error:
        raise ValidationError(f"trusted compatibility catalog is unavailable: {error}") from error
    return hashlib.sha256(payload).hexdigest()


def verify_checkout(checkout: Path, expected_sha: str, project_path: str) -> Path:
    expected_sha = _sha(expected_sha, "expected source SHA")
    try:
        actual = subprocess.check_output(
            ["git", "-C", str(checkout), "rev-parse", "--verify", "HEAD"],
            stdin=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=30,
            text=True,
        ).strip()
    except (OSError, subprocess.SubprocessError) as error:
        raise ValidationError(f"unable to verify checked-out source revision: {error}") from error
    if actual != expected_sha:
        raise ValidationError(f"stale source checkout: expected {expected_sha}, got {actual}")

    if not isinstance(project_path, str) or not project_path or "\x00" in project_path:
        raise ValidationError("project path is required")
    windows_path = PureWindowsPath(project_path)
    if "\\" in project_path or windows_path.is_absolute() or windows_path.drive:
        raise ValidationError("project path must be relative and use forward slashes")
    posix = PurePosixPath(project_path)
    if posix.is_absolute() or any(part in {"..", ".git"} for part in posix.parts):
        raise ValidationError("project path escapes the clean checkout or targets Git metadata")
    root = checkout.resolve(strict=True)
    lexical = root
    for part in posix.parts:
        lexical = lexical / part
        try:
            lexical.lstat()
        except OSError as error:
            raise ValidationError("project path is missing or escapes the clean checkout") from error
        if lexical.is_symlink() or (
            hasattr(lexical, "is_junction") and lexical.is_junction()
        ):
            raise ValidationError("project path cannot traverse a link")
    try:
        project = (root / Path(*posix.parts)).resolve(strict=True)
        project.relative_to(root)
    except (OSError, ValueError) as error:
        raise ValidationError("project path is missing or escapes the clean checkout") from error
    if not project.is_dir():
        raise ValidationError("project path must identify a directory")
    if project != root and (project / ".git").exists():
        raise ValidationError("nested or unrelated Git metadata is not allowed")
    current = project
    while current != root:
        if (current / ".git").exists():
            raise ValidationError("nested or unrelated Git metadata is not allowed")
        if current.is_symlink() or (hasattr(current, "is_junction") and current.is_junction()):
            raise ValidationError("project path cannot traverse a link")
        current = current.parent
    try:
        relative_project = project.relative_to(root)
    except ValueError as error:
        raise ValidationError("project path escapes the clean checkout") from error
    if any(part in {"", "..", ".git"} for part in relative_project.parts):
        raise ValidationError("project path must be normalized and relative")
    try:
        status = subprocess.check_output(
            ["git", "-C", str(checkout), "status", "--porcelain", "--untracked-files=all"],
            stdin=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=30,
            text=True,
        )
    except (OSError, subprocess.SubprocessError) as error:
        raise ValidationError(f"unable to verify checkout cleanliness: {error}") from error
    if status.strip():
        raise ValidationError("source checkout is not clean before review")
    return project


def discover_projects(checkout: Path, max_depth: int = 8, limit: int = 1000) -> dict[str, Path]:
    """Discover project roots without following links, with a bounded workspace contract."""
    if not 1 <= max_depth <= 8 or not 1 <= limit <= 1000:
        raise ValidationError("workspace discovery bounds must be depth 1-8 and limit 1-1000")
    root = checkout.resolve(strict=True)
    projects: dict[str, Path] = {}
    entries = 0
    for current, directories, files in os.walk(root, topdown=True, followlinks=False):
        current_path = Path(current)
        depth = len(current_path.relative_to(root).parts)
        directories[:] = [
            name for name in directories
            if name != ".git"
            and not (current_path / name).is_symlink()
            and not (hasattr(current_path / name, "is_junction") and (current_path / name).is_junction())
        ]
        if depth >= max_depth and directories:
            raise ValidationError("workspace discovery exceeded the configured depth bound")
        if depth >= max_depth:
            directories[:] = []
        entries += 1
        if entries > 10000:
            raise ValidationError("workspace discovery exceeded the bounded entry limit")
        manifest = current_path / "vpx-project.toml"
        if "vpx-project.toml" in files:
            try:
                if manifest.is_symlink() or not manifest.is_file():
                    continue
                manifest.resolve(strict=True).relative_to(root)
            except (OSError, ValueError):
                continue
            relative = current_path.relative_to(root).as_posix()
            relative = "." if relative == "" or relative == "." else relative
            projects[relative] = current_path
            if len(projects) > limit:
                raise ValidationError("workspace discovery exceeded the configured project limit")
    return dict(sorted(projects.items()))


def _tree_paths(checkout: Path) -> dict[str, str]:
    root = checkout.resolve(strict=True)
    paths: dict[str, str] = {}
    for current, directories, files in os.walk(root, topdown=True, followlinks=False):
        current_path = Path(current)
        directories[:] = [
            name for name in directories
            if name != ".git"
            and not (current_path / name).is_symlink()
            and not (hasattr(current_path / name, "is_junction") and (current_path / name).is_junction())
        ]
        for name in files:
            path = current_path / name
            if path.is_symlink():
                continue
            relative = path.relative_to(root).as_posix()
            if path.is_file():
                paths[relative] = hashlib.sha256(path.read_bytes()).hexdigest()
            else:
                paths[relative] = "non-file"
    return paths


def select_affected_projects(
    base_checkout: Path,
    head_checkout: Path,
    base_sha: str,
    head_sha: str,
    explicit_project: str | None = None,
) -> list[str]:
    """Select projects by both trees; unknown/shared locations select every project."""
    base_sha = _sha(base_sha, "base SHA")
    head_sha = _sha(head_sha, "head SHA")
    for checkout, expected in ((base_checkout, base_sha), (head_checkout, head_sha)):
        try:
            actual = subprocess.check_output(
                ["git", "-C", str(checkout), "rev-parse", "--verify", "HEAD"],
                stdin=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                timeout=30,
                text=True,
            ).strip()
        except (OSError, subprocess.SubprocessError) as error:
            raise ValidationError(f"unable to verify workspace revision: {error}") from error
        if actual != expected:
            raise ValidationError("workspace revision does not match the trusted base/head SHA")
    base_projects = discover_projects(base_checkout)
    head_projects = discover_projects(head_checkout)
    union = dict(base_projects)
    union.update(head_projects)
    if explicit_project is not None:
        normalized = PurePosixPath(explicit_project)
        explicit = "." if explicit_project in {"", "."} else normalized.as_posix()
        if explicit not in union:
            raise ValidationError("affected project is missing from one or both workspace trees")
        if explicit not in base_projects or explicit not in head_projects:
            raise ValidationError("project was added or deleted; missing project is a conservative failure")
        return [explicit]

    base_paths = _tree_paths(base_checkout)
    head_paths = _tree_paths(head_checkout)
    changed = sorted(set(base_paths) | set(head_paths))
    changed = [path for path in changed if base_paths.get(path) != head_paths.get(path)]
    if not changed:
        return sorted(union)

    selected: set[str] = set()
    project_roots = sorted(
        (root for root in union if root != "."),
        key=lambda root: (len(PurePosixPath(root).parts), root),
        reverse=True,
    )
    for path in changed:
        owners = [
            root for root in project_roots
            if path == root or path.startswith(root + "/")
        ]
        if owners:
            if len(owners) > 1:
                raise ValidationError(
                    f"ambiguous project ownership for changed path: {path}"
                )
            selected.add(owners[0])
        elif "." in union and (
            path == "vpx-project.toml"
            or path.startswith(("src/table/", "release/"))
        ):
            selected.add(".")
        else:
            # Shared tooling and unknown paths conservatively affect every project.
            selected.update(union)
    return sorted(selected)


def verify_workflow_revision(checkout: Path, expected_sha: str) -> None:
    expected_sha = _sha(expected_sha, "trusted workflow SHA")
    try:
        actual = subprocess.check_output(
            ["git", "-C", str(checkout), "rev-parse", "--verify", "HEAD"],
            stdin=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=30,
            text=True,
        ).strip()
    except (OSError, subprocess.SubprocessError) as error:
        raise ValidationError(f"unable to verify trusted workflow checkout: {error}") from error
    if actual != expected_sha:
        raise ValidationError(f"trusted workflow source is stale: expected {expected_sha}, got {actual}")


def verify_engine_source(engine_root: Path, pins: dict) -> dict:
    engine = pins["engine"]
    verify_workflow_revision(engine_root, engine["revision"])
    if normalized_file_digest(engine_root / "Cargo.lock") != engine["cargo_lock_sha256"]:
        raise ValidationError("engine dependencies differ from the trusted Cargo.lock pin")
    if catalog_digest(engine_root) != pins["catalog_sha256"]:
        raise ValidationError("engine compatibility rules differ from the trusted catalog pin")
    try:
        tool_pin = json.loads((engine_root / "scripts" / "vpxtool-pin.json").read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ValidationError(f"P1 VPXTool pin file is unavailable or malformed: {error}") from error
    expected_tool = pins["vpxtool"]
    try:
        embedded = vpxtool_provenance.pinned_source_identity(engine_root, engine["revision"])
    except ValueError as error:
        raise ValidationError(str(error)) from error
    if embedded is None:
        raise ValidationError("P1 engine must contain embedded VPXTool")
    if any(tool_pin.get(key) != expected_tool.get(key) for key in ("version", "revision")):
        raise ValidationError("P1 VPXTool pins differ from the trusted reusable-workflow pins")
    return embedded


def verify_rust_toolchain(expected: str) -> None:
    for executable, command in (("rustc", ["rustc", "--version"]), ("cargo", ["cargo", "--version"])):
        try:
            result = subprocess.run(
                command,
                capture_output=True,
                stdin=subprocess.DEVNULL,
                timeout=30,
                check=False,
                text=True,
            )
        except (OSError, subprocess.SubprocessError) as error:
            raise ValidationError(f"unable to inspect {executable}: {error}") from error
        if result.returncode != 0 or not re.search(rf"\b{re.escape(expected)}\b", result.stdout):
            raise ValidationError(f"{executable} does not match trusted Rust toolchain {expected}")


@dataclass(frozen=True)
class VerifiedTools:
    engine: Path
    engine_sha256: str

    @property
    def vpxtool_sha256(self) -> str:
        return self.engine_sha256


def verify_tools(engine_root: Path, binary: Path, pins: dict) -> VerifiedTools:
    embedded_source = verify_engine_source(engine_root, pins)
    binary = binary.resolve()
    engine_sha256 = file_digest(binary) if binary.is_file() else ""
    if not SHA256_RE.fullmatch(engine_sha256):
        raise ValidationError("P1 engine binary is missing or unreadable")
    try:
        vpxtool_provenance.verify_embedded(binary, embedded_source, pins["vpxtool"])
    except ValueError as error:
        raise ValidationError(str(error)) from error
    try:
        result = subprocess.run(
            [str(binary), "--list-compatibility-rules"],
            capture_output=True,
            stdin=subprocess.DEVNULL,
            timeout=60,
            check=False,
        )
        embedded = json.loads(result.stdout)
    except (OSError, subprocess.SubprocessError, json.JSONDecodeError) as error:
        raise ValidationError(f"unable to verify the engine's embedded rules: {error}") from error
    if (
        result.returncode != 0
        or not isinstance(embedded, dict)
        or embedded.get("catalog_sha256") != pins["catalog_sha256"]
    ):
        raise ValidationError("P1 engine embedded rules do not match the trusted catalog pin")
    return VerifiedTools(binary, engine_sha256)


def configured_tools(pins: dict) -> VerifiedTools:
    return verify_tools(
        Path(os.environ["ENGINE_CHECKOUT"]),
        Path(os.environ["ENGINE_BINARY"]),
        pins,
    )


def file_digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def normalized_file_digest(path: Path) -> str:
    try:
        content = path.read_bytes()
    except OSError as error:
        raise ValidationError(f"unable to read trusted file {path.name}: {error}") from error
    return hashlib.sha256(content.replace(b"\r\n", b"\n")).hexdigest()


def _integer(value: object, name: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ValidationError(f"{name} must be a nonnegative integer")
    return value


def _report_build(
    build: object,
    expected_revision: str,
    pins: dict,
    engine_sha256: str,
    vpxtool_sha256: str,
) -> dict:
    if not isinstance(build, dict):
        raise ValidationError("build identity is missing")
    revision = build.get("revision")
    if revision != expected_revision:
        raise ValidationError("build receipt revision does not match the selected source")
    repository_sha = build.get("repository_sha")
    if repository_sha is not None and repository_sha != expected_revision:
        raise ValidationError("build receipt repository SHA does not match the selected source")
    project_path = build.get("project_path")
    if project_path == "":
        project_path = "."
    project_path = _normalize_project_path(project_path, "build receipt")
    hashes = {}
    for key in ("manifest_sha256", "source_sha256", "output_sha256", "receipt_sha256"):
        hashes[key] = _sha(build.get(key), key, SHA256_RE)
    _sha(build.get("engine_sha256"), "build engine digest", SHA256_RE)
    if build["engine_sha256"] != engine_sha256:
        raise ValidationError("build receipt identifies a different engine binary")
    _sha(build.get("vpxtool_sha256"), "build VPXTool digest", SHA256_RE)
    if build["vpxtool_sha256"] != vpxtool_sha256:
        raise ValidationError("build receipt identifies a different VPXTool backend")
    _sha(build.get("embedded_script_sha256"), "embedded script digest", SHA256_RE)
    return {
        "revision": expected_revision,
        "repository_sha": repository_sha,
        "project_path": project_path,
        **hashes,
        "engine_sha256": build["engine_sha256"],
        "vpxtool_sha256": build["vpxtool_sha256"],
        "embedded_script_sha256": build["embedded_script_sha256"],
        "target": build.get("target"),
    }


def _normalize_project_path(value: object, source: str = "project path") -> str:
    if (
        not isinstance(value, str)
        or not value
        or "\x00" in value
        or any(ord(character) < 32 for character in value)
        or "\\" in value
        or PureWindowsPath(value).is_absolute()
        or PureWindowsPath(value).drive
    ):
        raise ValidationError(f"{source} is not normalized")
    if value == ".":
        return value
    path = PurePosixPath(value)
    if (
        path.is_absolute()
        or not path.parts
        or path.as_posix() != value
        or any(part in {"", ".", "..", ".git"} for part in path.parts)
    ):
        raise ValidationError(f"{source} is not normalized")
    return value


def _is_link_or_junction(path: Path) -> bool:
    return path.is_symlink() or (
        hasattr(path, "is_junction") and path.is_junction()
    )


def _script_root_inventory(root: Path) -> dict:
    try:
        resolved_root = root.resolve(strict=True)
        if _is_link_or_junction(root) or not resolved_root.is_dir():
            raise ValidationError("deployment search root is not a regular directory")
        entries = 0
        script_rows = []
        total_bytes = 0
        for current, directories, files in os.walk(
            resolved_root, topdown=True, followlinks=False
        ):
            current_path = Path(current)
            depth = len(current_path.relative_to(resolved_root).parts)
            if depth > 16:
                raise ValidationError("deployment search root exceeds the depth limit")
            for name in directories + files:
                entries += 1
                path = current_path / name
                if entries > 10_000 or _is_link_or_junction(path):
                    raise ValidationError("deployment search root is linked or exceeds entry limits")
                if name in directories and not path.is_dir():
                    raise ValidationError("deployment search root contains an invalid directory")
            for name in files:
                path = current_path / name
                if path.suffix.lower() != ".vbs":
                    continue
                if not path.is_file():
                    raise ValidationError("deployment script entry is not a regular file")
                size = path.stat().st_size
                if size > 8 * 1024 * 1024 or len(script_rows) >= MAX_SCRIPT_ROOT_FILES:
                    raise ValidationError("deployment script inventory exceeds file limits")
                content = path.read_bytes()
                if len(content) != size:
                    raise ValidationError("deployment script changed while reading")
                total_bytes += size
                if total_bytes > MAX_SCRIPT_ROOT_BYTES:
                    raise ValidationError("deployment script inventory exceeds byte limits")
                relative = path.relative_to(resolved_root).as_posix()
                script_rows.append(
                    (relative, size, hashlib.sha256(content).hexdigest())
                )
        script_rows.sort(key=lambda row: row[0])
        encoded = bytearray()
        for relative, size, digest in script_rows:
            encoded.extend(relative.encode("utf-8"))
            encoded.extend(b"\0")
            encoded.extend(str(size).encode("ascii"))
            encoded.extend(b"\0")
            encoded.extend(digest.encode("ascii"))
            encoded.extend(b"\n")
        return {
            "status": "observed" if script_rows else "observed_empty",
            "inventory_sha256": hashlib.sha256(encoded).hexdigest(),
            "script_count": len(script_rows),
            "total_bytes": total_bytes,
        }
    except ValidationError:
        raise
    except (OSError, UnicodeError, ValueError) as error:
        raise ValidationError(f"deployment search root is unavailable: {error}") from error


def _load_deployment_root(
    package: Path,
    declaration: object,
    role: str,
    label: str,
    require_direct: bool = False,
) -> dict:
    if (
        not isinstance(declaration, dict)
        or set(declaration) != {"path", "inventory_sha256"}
    ):
        raise ValidationError(f"deployment {label} root declaration is malformed")
    declared = declaration["path"]
    if require_direct and declared != role:
        raise ValidationError(f"deployment {label} root declaration is malformed")
    normalized = _normalize_project_path(declared, f"deployment {label} root path")
    if normalized == ".":
        raise ValidationError(
            f"deployment {label} root path must name a bounded subdirectory"
        )
    root = package
    for part in PurePosixPath(normalized).parts:
        root = root / part
        if _is_link_or_junction(root):
            raise ValidationError(f"deployment {label} root cannot be a link")
    try:
        resolved_root = root.resolve(strict=True)
        resolved_root.relative_to(package)
    except (OSError, ValueError) as error:
        raise ValidationError(
            f"deployment {label} root is missing or escapes the package"
        ) from error
    if not resolved_root.is_dir():
        raise ValidationError(f"deployment {label} root must be a directory")
    inventory = _script_root_inventory(resolved_root)
    if not SHA256_RE.fullmatch(str(declaration["inventory_sha256"])) or (
        declaration["inventory_sha256"] != inventory["inventory_sha256"]
    ):
        raise ValidationError(
            f"deployment {label} inventory digest differs from its manifest"
        )
    return {
        **inventory,
        "path": resolved_root,
    }


def load_deployment_package(
    project_root: Path,
    package_path: str,
    profile: dict,
    project_path: str,
    head_sha: str,
    base_sha: str | None = None,
) -> dict:
    normalized = _normalize_project_path(package_path, "deployment package path")
    if normalized == ".":
        raise ValidationError("deployment package path must name a bounded subdirectory")
    project = project_root.resolve(strict=True)
    package = project
    for part in PurePosixPath(normalized).parts:
        package = package / part
        if _is_link_or_junction(package):
            raise ValidationError("deployment package path cannot traverse a link")
    try:
        package = package.resolve(strict=True)
        package.relative_to(project)
    except (OSError, ValueError) as error:
        raise ValidationError("deployment package path is missing or escapes the project") from error
    if not package.is_dir():
        raise ValidationError("deployment package path must identify a directory")

    manifest_path = package / "deployment-package.json"
    if _is_link_or_junction(manifest_path) or not manifest_path.is_file():
        raise ValidationError("deployment package manifest is missing or is a link")
    if manifest_path.stat().st_size > MAX_DEPLOYMENT_PACKAGE_BYTES:
        raise ValidationError("deployment package manifest exceeds its size limit")
    manifest_sha256 = file_digest(manifest_path)
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ValidationError(f"deployment package manifest is malformed: {error}") from error
    if not isinstance(manifest, dict):
        raise ValidationError("deployment package revision, project, profile, or schema differs from the request")
    schema_version = manifest.get("schema_version")
    if isinstance(schema_version, bool):
        raise ValidationError("deployment package revision, project, profile, or schema differs from the request")
    if schema_version == 1:
        if (
            set(manifest) != {
                "schema_version",
                "project_path",
                "head_sha",
                "profile",
                "roots",
            }
            or manifest.get("project_path") != project_path
            or manifest.get("head_sha") != head_sha
            or manifest.get("profile") != profile
        ):
            raise ValidationError(
                "deployment package revision, project, profile, or schema differs from the request"
            )
        if file_digest(manifest_path) != manifest_sha256:
            raise ValidationError("deployment package manifest changed while being verified")
        roots = manifest.get("roots")
        if not isinstance(roots, dict) or set(roots) != {"application", "preferences"}:
            raise ValidationError(
                "deployment package must declare application and preferences roots"
            )
        verified_roots = {
            role: _load_deployment_root(
                package, roots[role], role, role, require_direct=True
            )
            for role in ("application", "preferences")
        }
        return {
            "path": package,
            "profile": profile,
            "manifest_sha256": manifest_sha256,
            "schema_version": 1,
            "head_sha": head_sha,
            "roots": verified_roots,
            "base_roots": verified_roots,
        }
    if schema_version == 2:
        required = {
            "schema_version",
            "project_path",
            "base_sha",
            "profile",
            "roots",
        }
        if (
            not required.issubset(manifest)
            or not set(manifest).issubset(required | {"head_sha"})
            or manifest.get("project_path") != project_path
            or ("head_sha" in manifest and manifest.get("head_sha") != head_sha)
            or manifest.get("profile") != profile
        ):
            raise ValidationError(
                "deployment package revision, project, profile, or schema differs from the request"
            )
        manifest_base_sha = _sha(
            manifest.get("base_sha"), "deployment package base SHA"
        )
        if base_sha is not None and manifest_base_sha != _sha(
            base_sha, "base SHA"
        ):
            raise ValidationError(
                "deployment package base revision differs from the request"
            )
        if file_digest(manifest_path) != manifest_sha256:
            raise ValidationError("deployment package manifest changed while being verified")
        roots = manifest.get("roots")
        if not isinstance(roots, dict) or set(roots) != {"base", "head"}:
            raise ValidationError(
                "deployment package must declare base and head roots"
            )
        verified_sides = {}
        for side in ("base", "head"):
            side_roots = roots[side]
            if not isinstance(side_roots, dict) or set(side_roots) != {
                "application",
                "preferences",
            }:
                raise ValidationError(
                    f"deployment package must declare application and preferences roots for {side}"
                )
            verified_sides[side] = {
                role: _load_deployment_root(
                    package, side_roots[role], role, f"{side} {role}"
                )
                for role in ("application", "preferences")
            }
        return {
            "path": package,
            "profile": profile,
            "manifest_sha256": manifest_sha256,
            "schema_version": 2,
            "base_sha": manifest_base_sha,
            "head_sha": head_sha,
            "roots": verified_sides["head"],
            "base_roots": verified_sides["base"],
        }
    raise ValidationError(
        "deployment package revision, project, profile, or schema differs from the request"
    )


def verify_deployment_package_unchanged(package: dict) -> None:
    manifest_path = package["path"] / "deployment-package.json"
    if (
        _is_link_or_junction(manifest_path)
        or not manifest_path.is_file()
        or file_digest(manifest_path) != package["manifest_sha256"]
    ):
        raise ValidationError("deployment package manifest changed after verification")
    base_roots = package.get("base_roots", package["roots"])
    root_sets = []
    if base_roots is not package["roots"]:
        root_sets.append(("base", base_roots))
        root_sets.append(("head", package["roots"]))
    else:
        root_sets.append((None, package["roots"]))
    seen = set()
    for side, roots in root_sets:
        for role, expected in roots.items():
            key = (role, str(expected["path"]))
            if key in seen:
                continue
            seen.add(key)
            current = _script_root_inventory(expected["path"])
            if any(
                current[field] != expected[field]
                for field in ("status", "inventory_sha256", "script_count", "total_bytes")
            ):
                label = role if side is None else f"{side} {role}"
                raise ValidationError(
                    f"deployment {label} root changed after verification"
                )


def verify_deployment_script_evidence(
    raw: dict,
    base_package: dict,
    candidate_package: dict,
    profile: dict,
    *,
    sides: tuple[str, ...] = ("base", "candidate"),
) -> None:
    if raw.get("profile") != profile:
        raise ValidationError("deployment report profile differs from the verified package")
    verify_deployment_package_unchanged(base_package)
    if candidate_package is not base_package:
        verify_deployment_package_unchanged(candidate_package)
    scripts = raw.get("effective_scripts")
    if not isinstance(scripts, list) or len(scripts) != 2:
        raise ValidationError("deployment report omitted base/head effective-script evidence")
    if not sides or any(side not in {"base", "candidate"} for side in sides):
        raise ValidationError("deployment evidence sides are invalid")
    for side in sides:
        script = scripts[0] if side == "base" else scripts[1]
        package = base_package if side == "base" else candidate_package
        roots = (
            package.get("base_roots", package["roots"])
            if side == "base"
            else package["roots"]
        )
        if not isinstance(script, dict):
            raise ValidationError(f"{side} effective-script evidence is malformed")
        evidence = script.get("root_evidence")
        if not isinstance(evidence, list) or len(evidence) != 2:
            raise ValidationError(f"{side} script-root inventory evidence is incomplete")
        by_role = {row.get("role"): row for row in evidence if isinstance(row, dict)}
        if set(by_role) != {"application", "preferences"}:
            raise ValidationError(f"{side} script-root roles differ from the package")
        for role, expected in roots.items():
            actual = by_role[role]
            if (
                actual.get("alias") != role
                or actual.get("status") != expected["status"]
                or actual.get("inventory_sha256") != expected["inventory_sha256"]
                or actual.get("script_count") != expected["script_count"]
                or actual.get("total_bytes") != expected["total_bytes"]
            ):
                raise ValidationError(f"{side} {role} script inventory differs from the package")

        origin = script.get("origin")
        alias = script.get("root_alias")
        step = script.get("search_step")
        relative_file = script.get("relative_file")
        selected_sha256 = script.get("selected_sha256")
        selected_bytes = script.get("selected_bytes")
        allowed_steps = {
            "application": {
                "application",
                "application_user",
                "application_scripts",
                "application_tables",
            },
            "preferences": {
                "preferences",
                "preferences_user",
                "preferences_scripts",
            },
        }
        if (
            origin not in {"tablename", "table_name"}
            or alias not in allowed_steps
            or step not in allowed_steps[alias]
            or not isinstance(relative_file, str)
            or "\\" in relative_file
            or PurePosixPath(relative_file).is_absolute()
            or any(part in {"", ".", ".."} for part in PurePosixPath(relative_file).parts)
        ):
            raise ValidationError(f"{side} selected script origin is outside the package roots")
        selected_path = roots[alias]["path"].joinpath(
            *PurePosixPath(relative_file).parts
        )
        if _is_link_or_junction(selected_path) or not selected_path.is_file():
            raise ValidationError(f"{side} selected script is missing or is a link")
        if (
            not SHA256_RE.fullmatch(str(selected_sha256))
            or isinstance(selected_bytes, bool)
            or not isinstance(selected_bytes, int)
            or selected_bytes < 0
            or selected_path.stat().st_size != selected_bytes
            or file_digest(selected_path) != selected_sha256
        ):
            raise ValidationError(f"{side} selected script bytes differ from the package")


def _safe_setting(change: object) -> dict:
    if not isinstance(change, dict):
        raise ValidationError("setting comparison entry is malformed")
    field = change.get("field")
    if not isinstance(field, str) or len(field) > 512:
        raise ValidationError("setting field identity is malformed")
    safe_field = field if FIELD_RE.fullmatch(field) else f"field-sha256:{hashlib.sha256(field.encode()).hexdigest()}"

    values = {}
    for key in ("before", "after"):
        value = change.get(key)
        if isinstance(value, bool) or value is None:
            values[key] = value
        elif isinstance(value, (int, float)):
            if isinstance(value, float) and not math.isfinite(value):
                raise ValidationError("setting value is non-finite")
            values[key] = value
        else:
            values[key] = {"sha256": hashlib.sha256(
                json.dumps(value, ensure_ascii=False, sort_keys=True).encode("utf-8")
            ).hexdigest()}
    percent = change.get("percent_change")
    if percent is not None and (
        isinstance(percent, bool)
        or not isinstance(percent, (int, float))
        or not math.isfinite(percent)
    ):
        raise ValidationError("setting percentage is malformed")
    classification = change.get("classification")
    if classification not in {"in_scope", "scope_drift"}:
        raise ValidationError("setting classification is malformed")
    if not isinstance(change.get("zero_baseline"), bool):
        raise ValidationError("setting zero-baseline flag is malformed")
    return {
        "field": safe_field,
        **values,
        "percent_change": percent,
        "zero_baseline": change["zero_baseline"],
        "classification": classification,
    }


def sanitize_report(
    raw: object,
    revisions: Revisions,
    pins: dict,
    target: str,
    profile: dict,
    review_policy: str,
    engine_sha256: str,
    vpxtool_sha256: str | None = None,
) -> dict:
    if vpxtool_sha256 is None:
        vpxtool_sha256 = engine_sha256
    if (
        not isinstance(raw, dict)
        or isinstance(raw.get("schema_version"), bool)
        or raw.get("schema_version") != 1
    ):
        raise ValidationError("P1 table-review report has an unsupported schema")
    if target != raw.get("target") or not TARGET_RE.fullmatch(target):
        raise ValidationError("review target differs from the requested target")
    if review_policy not in {"advisory", "require-ready"}:
        raise ValidationError("review policy must be advisory or require-ready")
    if not PROFILE_ID_RE.fullmatch(profile.get("id", "")):
        raise ValidationError("profile ID is malformed")
    if (
        not isinstance(profile.get("player_build"), int)
        or isinstance(profile["player_build"], bool)
        or not 1 <= profile["player_build"] <= 0xFFFFFFFF
    ):
        raise ValidationError("player build must be a positive integer")
    if profile.get("platform") not in {"windows", "linux", "macos"}:
        raise ValidationError("player platform is unsupported")
    expected_profile = {
        "id": profile["id"],
        "player_build": profile["player_build"],
        "platform": profile["platform"],
    }
    raw_profile = raw.get("profile")
    if (
        not isinstance(raw_profile, dict)
        or not isinstance(raw_profile.get("id"), str)
        or not isinstance(raw_profile.get("player_build"), int)
        or isinstance(raw_profile.get("player_build"), bool)
        or not isinstance(raw_profile.get("platform"), str)
        or raw_profile != expected_profile
    ):
        raise ValidationError("review profile differs from the requested profile")

    outcome = raw.get("policy_outcome")
    exit_code = raw.get("exit_code")
    if (
        outcome not in POLICY_OUTCOMES
        or not isinstance(exit_code, int)
        or isinstance(exit_code, bool)
        or exit_code != EXIT_CODES[outcome]
    ):
        raise ValidationError("P1 review policy outcome and exit code are inconsistent")
    base = _report_build(
        raw.get("base"), revisions.base_sha, pins, engine_sha256, vpxtool_sha256
    )
    candidate = _report_build(
        raw.get("candidate"), revisions.head_sha, pins, engine_sha256, vpxtool_sha256
    )
    if base.get("target") != target or candidate.get("target") != target:
        raise ValidationError("build receipt target differs from the requested target")
    context = raw.get("context")
    if context is None:
        context = {
            "id": "source",
            "package_profile_complete": False,
            "candidate_authorized": False,
        }
    if not isinstance(context, dict):
        raise ValidationError("review context is malformed")
    context_id = context.get("id")
    if context_id not in {"source", "build", "deployment", "release"}:
        raise ValidationError("review context is unsupported")
    if not isinstance(context.get("package_profile_complete"), bool):
        raise ValidationError("package profile completeness is malformed")
    if not isinstance(context.get("candidate_authorized"), bool):
        raise ValidationError("candidate authorization flag is malformed")
    mandatory_evidence = context.get("mandatory_evidence", [])
    external_inputs = context.get("external_inputs", [])
    if not isinstance(mandatory_evidence, list) or not isinstance(external_inputs, list):
        raise ValidationError("context evidence lists are malformed")
    safe_mandatory = []
    for evidence in mandatory_evidence:
        if not isinstance(evidence, dict):
            raise ValidationError("mandatory evidence entry is malformed")
        evidence_id = evidence.get("id")
        status = evidence.get("status")
        detail = evidence.get("detail")
        if not isinstance(evidence_id, str) or len(evidence_id) > 128:
            raise ValidationError("mandatory evidence identity is malformed")
        if status not in {"observed", "observed_empty", "missing", "unavailable"}:
            raise ValidationError("mandatory evidence status is malformed")
        if not isinstance(detail, str) or len(detail) > 1024:
            raise ValidationError("mandatory evidence detail is malformed")
        safe_id = (
            evidence_id
            if EVIDENCE_NAME_RE.fullmatch(evidence_id)
            else f"evidence-sha256:{hashlib.sha256(evidence_id.encode()).hexdigest()}"
        )
        safe_mandatory.append({
            "id": safe_id,
            "status": status,
            "detail": "Evidence detail omitted by sanitizer.",
        })
    safe_external = []
    for external in external_inputs:
        if not isinstance(external, str) or len(external) > 128:
            raise ValidationError("external input identity is malformed")
        safe_external.append(
            external
            if EVIDENCE_NAME_RE.fullmatch(external)
            else f"input-sha256:{hashlib.sha256(external.encode()).hexdigest()}"
        )

    compatibility = raw.get("compatibility")
    counts = compatibility.get("counts") if isinstance(compatibility, dict) else None
    if not isinstance(counts, dict):
        raise ValidationError("compatibility counts are missing")
    safe_counts = {
        key: _integer(counts.get(key), f"compatibility {key}")
        for key in ("new", "existing", "resolved", "unassessed")
    }
    setting_changes = raw.get("setting_changes")
    scope_drift = raw.get("scope_drift")
    unknowns = raw.get("unknowns")
    object_fields = raw.get("object_fields")
    dependencies = raw.get("dependencies")
    effective_scripts = raw.get("effective_scripts")
    coverage_pages = raw.get("coverage_pages")
    if not all(isinstance(value, list) for value in (
        setting_changes, scope_drift, unknowns, object_fields, effective_scripts, coverage_pages
    )) or len(effective_scripts) != 2 or not isinstance(dependencies, dict):
        raise ValidationError("table-review evidence collections are malformed")
    safe_scripts = []
    for script in effective_scripts:
        if not isinstance(script, dict):
            raise ValidationError("effective-script identity is malformed")
        for key in ("selected_sha256", "embedded_sha256"):
            value = script.get(key)
            if value is not None:
                _sha(value, f"effective script {key}", SHA256_RE)
        if not isinstance(script.get("coverage_complete"), bool):
            raise ValidationError("effective-script coverage flag is malformed")
        selected_bytes = script.get("selected_bytes")
        if selected_bytes is not None:
            _integer(selected_bytes, "effective script byte count")
        if (script.get("selected_sha256") is None) != (selected_bytes is None):
            raise ValidationError("effective-script digest and byte count are inconsistent")
        origin = script.get("origin")
        if origin is not None and (
            not isinstance(origin, str)
            or origin not in {"embedded", "tablename", "foldername", "table_name", "folder_name"}
        ):
            raise ValidationError("effective-script origin is unsupported")
        root_alias = script.get("root_alias")
        if root_alias is not None and (
            not isinstance(root_alias, str)
            or not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", root_alias)
        ):
            raise ValidationError("effective-script root alias is unsupported")
        safe_root_alias = root_alias
        safe_origin = {
            "tablename": "table_name",
            "foldername": "folder_name",
        }.get(origin, origin)
        search_step = script.get("search_step")
        if search_step is not None and (
            not isinstance(search_step, str)
            or search_step not in {
            None,
            "table_directory",
            "table_user",
            "table_scripts",
            "folder_name",
            "application",
            "application_user",
            "application_scripts",
            "application_tables",
            "preferences",
            "preferences_user",
            "preferences_scripts",
            }
        ):
            raise ValidationError("effective-script search step is unsupported")
        root_evidence = script.get("root_evidence")
        if not isinstance(root_evidence, list) or len(root_evidence) != 2:
            raise ValidationError("effective-script root evidence is malformed")
        safe_roots = []
        for root in root_evidence:
            if not isinstance(root, dict):
                raise ValidationError("effective-script root evidence entry is malformed")
            role = root.get("role")
            alias = root.get("alias")
            status = root.get("status")
            if (
                not isinstance(role, str)
                or role not in {"application", "preferences"}
                or (
                    alias is not None
                    and (
                not isinstance(alias, str)
                or not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", alias)
                    )
                )
                or not isinstance(status, str)
                or status
                not in {
                    "observed",
                    "observed_empty",
                    "unconfigured",
                    "missing",
                    "unavailable",
                    "limit_exceeded",
                }
            ):
                raise ValidationError("effective-script root identity or status is unsupported")
            root_sha = root.get("inventory_sha256")
            script_count = root.get("script_count")
            total_bytes = root.get("total_bytes")
            if status in {"observed", "observed_empty"}:
                _sha(root_sha, "script-root inventory digest", SHA256_RE)
                _integer(script_count, "script-root script count")
                _integer(total_bytes, "script-root byte count")
                if (status == "observed_empty") != (script_count == 0):
                    raise ValidationError("script-root status conflicts with its script count")
            elif root_sha is not None or script_count is not None or total_bytes is not None:
                raise ValidationError("unobserved script root contains inventory values")
            safe_roots.append({
                "role": role,
                "alias": alias,
                "status": status,
                "inventory_sha256": root_sha,
                "script_count": script_count,
                "total_bytes": total_bytes,
            })
        if {root["role"] for root in safe_roots} != {"application", "preferences"}:
            raise ValidationError("effective-script root roles are duplicated or incomplete")
        safe_scripts.append({
            "selected_sha256": script.get("selected_sha256"),
            "selected_bytes": selected_bytes,
            "origin": safe_origin,
            "root_alias": safe_root_alias,
            "search_step": search_step,
            "embedded_sha256": script.get("embedded_sha256"),
            "search_policy_sha256": _sha(
                script.get("search_policy_sha256"), "script search policy digest", SHA256_RE
            ),
            "inventory_sha256": _sha(
                script.get("inventory_sha256"), "script inventory digest", SHA256_RE
            ),
            "coverage_complete": script["coverage_complete"],
            "root_evidence": safe_roots,
        })

    field_summary = []
    for field in object_fields:
        if not isinstance(field, dict) or field.get("status") not in {"complete", "incomplete"}:
            raise ValidationError("object field coverage entry is malformed")
        if not isinstance(field.get("truncated"), bool):
            raise ValidationError("object field truncation flag is malformed")
        field_summary.append({
            "status": field["status"],
            "truncated": field["truncated"],
            "total_changed_fields": _integer(field.get("total_changed_fields"), "field change count"),
        })
    if not all(isinstance(page, dict) for page in coverage_pages):
        raise ValidationError("coverage page entry is malformed")
    native_changes = 0
    object_changes = 0
    asset_changes = 0
    for page in coverage_pages:
        native = page.get("native_streams")
        objects = page.get("named_objects")
        assets = page.get("named_assets")
        if not all(isinstance(value, dict) for value in (native, objects, assets)):
            raise ValidationError("coverage page detail is malformed")
        for key, details in (
            ("changes", native),
            ("rows", objects),
            ("rows", assets),
        ):
            if not isinstance(details.get(key), list):
                raise ValidationError("coverage page detail list is malformed")
        native_changes += len(native["changes"])
        object_changes += len(objects["rows"])
        asset_changes += len(assets["rows"])
    if not isinstance(raw.get("evidence_truncated"), bool):
        raise ValidationError("evidence truncation flag is malformed")

    mandatory_missing = any(item["status"] != "observed" for item in safe_mandatory)
    expected_authorization = (
        outcome == "review_ready"
        and context["package_profile_complete"] is True
        and context_id in {"deployment", "release"}
    )
    if context["candidate_authorized"] is not expected_authorization:
        raise ValidationError("candidate authorization conflicts with policy and context evidence")
    if context_id == "release" and context["candidate_authorized"]:
        release_evidence = {item["id"]: item["status"] for item in safe_mandatory}
        if any(
            release_evidence.get(name) != "observed"
            for name in ("release-metadata", "maintainer-approval")
        ):
            raise ValidationError(
                "release authorization lacks complete approval evidence"
            )
    if outcome == "review_ready" and any(
        not script["coverage_complete"] for script in safe_scripts
    ):
        raise ValidationError(
            "review_ready conflicts with incomplete effective-script coverage"
        )
    if outcome == "review_ready" and {
        item["id"]: item["status"] for item in safe_mandatory
    }.get("comparison-evidence") != "observed":
        raise ValidationError(
            "review_ready conflicts with incomplete comparison evidence"
        )
    if outcome == "review_ready" and (
        mandatory_missing or raw["evidence_truncated"] or scope_drift
        or safe_counts["new"] != 0 or not context["package_profile_complete"]
    ):
        raise ValidationError("review_ready conflicts with incomplete, truncated, or changed evidence")
    if outcome == "review_ready" and context_id in {"deployment", "release"}:
        for script in safe_scripts:
            if (
                not script["coverage_complete"]
                or script["origin"] != "table_name"
                or script["root_alias"] not in {"application", "preferences"}
                or any(root["status"] != "observed" for root in script["root_evidence"])
            ):
                raise ValidationError(
                    "deployment readiness conflicts with effective-script root evidence"
                )

    dependency_changes = dependencies.get("changes")
    if not isinstance(dependency_changes, list):
        raise ValidationError("dependency change list is malformed")
    for key in ("base_truncated", "candidate_truncated"):
        if not isinstance(dependencies.get(key), bool):
            raise ValidationError("dependency truncation flag is malformed")
    dep_summary = {
        "base_total": _integer(dependencies.get("base_total"), "base dependency count"),
        "candidate_total": _integer(dependencies.get("candidate_total"), "candidate dependency count"),
        "changes": _integer(len(dependency_changes), "dependency change count"),
        "base_truncated": dependencies["base_truncated"],
        "candidate_truncated": dependencies["candidate_truncated"],
    }

    return {
        "schema_version": 1,
        "event": {
            "name": revisions.event_name,
            "base_sha": revisions.base_sha,
            "head_sha": revisions.head_sha,
            "merge_ref_sha": revisions.merge_ref_sha,
            "is_fork": revisions.is_fork,
        },
        "trust": {
            "workflow_sha": None,
            "engine_revision": pins["engine"]["revision"],
            "engine_sha256": engine_sha256,
            "catalog_sha256": pins["catalog_sha256"],
            "vpxtool_revision": pins["vpxtool"]["revision"],
            "vpxtool_sha256": vpxtool_sha256,
        },
        "target": target,
        "profile": expected_profile,
        "context": {
            "id": context_id,
            "mandatory_evidence": safe_mandatory,
            "external_inputs": safe_external,
            "package_profile_complete": context["package_profile_complete"],
            "candidate_authorized": context["candidate_authorized"],
        },
        "policy": {
            "requested": review_policy,
            "outcome": outcome,
            "exit_code": raw["exit_code"],
            "evidence_truncated": raw["evidence_truncated"],
            "scope_drift_count": len(scope_drift),
            "unknown_count": len(unknowns),
        },
        "builds": {"base": base, "candidate": candidate},
        "compatibility": safe_counts,
        "native_changes": {
            "streams": native_changes,
            "objects": object_changes,
            "assets": asset_changes,
            "settings": [_safe_setting(change) for change in setting_changes],
            "object_fields": field_summary,
            "dependencies": dep_summary,
            "effective_scripts": safe_scripts,
        },
    }


def render_summary(report: dict) -> str:
    if report.get("schema_version") == 2:
        event = report["event"]
        workspace = report["workspace"]
        decision = workspace["policy"]
        totals = workspace["totals"]
        lines = [
            "## Static VPX workspace review",
            "",
            "Table scripts are not executed. This report does not certify gameplay or cabinet behavior.",
            "",
            f"- Workspace decision: **{decision['outcome']}** (exit {decision['exit_code']}; "
            f"policy `{decision['requested']}`)",
            f"- Event: `{event['name']}`; fork: `{'yes' if event['is_fork'] else 'no'}`",
            f"- Base revision: `{event['base_sha']}`",
            f"- Candidate revision: `{event['head_sha']}`",
            f"- Merge ref SHA: `{event['merge_ref_sha'] or 'not applicable'}`",
            "",
            "| Project | Target | Profile | Outcome | Exit |",
            "| --- | --- | --- | --- | ---: |",
        ]
        for project in report["projects"]:
            profile = project["profile"]
            path = html.escape(project["project_path"]).replace("`", "&#96;")
            path = path.replace("|", "&#124;")
            lines.append(
                f"| `{path}` | `{project['target']}` | "
                f"`{profile['id']}` / {profile['player_build']} / `{profile['platform']}` | "
                f"**{project['policy']['outcome']}** | {project['policy']['exit_code']} |"
            )
        findings = totals["findings"]
        changes = totals["modeled_changes"]
        truncation = totals["truncation"]
        lines.extend([
            "",
            "| Workspace totals | Count |",
            "| --- | ---: |",
            f"| Findings: new / existing / resolved / unassessed | "
            f"{findings['new']} / {findings['existing']} / {findings['resolved']} / {findings['unassessed']} |",
            f"| Modeled changes: streams / objects / assets / settings | "
            f"{changes['streams']} / {changes['objects']} / {changes['assets']} / {changes['settings']} |",
            f"| Modeled changes: object fields / dependencies | "
            f"{changes['object_field_changes']} / {changes['dependencies']} |",
            f"| Scope drift entries | {totals['scope_drift']} |",
            f"| Unknowns | {totals['unknowns']} |",
            f"| Projects with truncated evidence | {truncation['projects']} "
            f"(any: `{'yes' if truncation['any'] else 'no'}`) |",
            "",
            "## Totals by target/profile",
            "",
            "| Target | Profile | Projects | Findings new/existing/resolved/unassessed | Modeled changes S/O/A/S/F/D | Scope drift | Unknowns | Truncated projects |",
            "| --- | --- | ---: | --- | --- | ---: | ---: | ---: |",
        ])
        for profile_total in workspace["profile_totals"]:
            profile = profile_total["profile"]
            values = profile_total["totals"]
            finding_counts = values["findings"]
            modeled = values["modeled_changes"]
            lines.append(
                f"| `{profile_total['target']}` | "
                f"`{profile['id']}` / {profile['player_build']} / `{profile['platform']}` | "
                f"{profile_total['project_count']} | "
                f"{finding_counts['new']}/{finding_counts['existing']}/"
                f"{finding_counts['resolved']}/{finding_counts['unassessed']} | "
                f"{modeled['streams']}/{modeled['objects']}/{modeled['assets']}/"
                f"{modeled['settings']}/{modeled['object_field_changes']}/"
                f"{modeled['dependencies']} | "
                f"{values['scope_drift']} | {values['unknowns']} | "
                f"{values['truncation']['projects']} |"
            )
        lines.extend([
            "",
            "## Per-project evidence",
            "",
        ])
        for project in report["projects"]:
            path = html.escape(project["project_path"]).replace("`", "&#96;")
            path = path.replace("|", "&#124;")
            coverage = project["native_changes"]["effective_scripts"]
            base_coverage = coverage[0]["coverage_complete"]
            candidate_coverage = coverage[1]["coverage_complete"]
            lost_coverage = base_coverage and not candidate_coverage
            missing_evidence = [
                html.escape(item["id"]).replace("|", "&#124;")
                for item in project["context"]["mandatory_evidence"]
                if item["status"] != "observed"
            ]
            missing_text = ", ".join(f"`{item}`" for item in missing_evidence) or "none"
            project_findings = project["compatibility"]
            project_changes = project["native_changes"]
            lines.extend([
                f"### `{path}` — {project['policy']['outcome']}",
                "",
                f"- Findings new/existing/resolved/unassessed: "
                f"{project_findings['new']}/{project_findings['existing']}/"
                f"{project_findings['resolved']}/{project_findings['unassessed']}.",
                f"- Modeled changes: {project_changes['streams']} streams, "
                f"{project_changes['objects']} objects, {project_changes['assets']} assets, "
                f"{len(project_changes['settings'])} settings, "
                f"{sum(item['total_changed_fields'] for item in project_changes['object_fields'])} "
                f"object fields, {project_changes['dependencies']['changes']} dependency deltas.",
                f"- Context: `{project['context']['id']}`; package profile complete: "
                f"`{'yes' if project['context']['package_profile_complete'] else 'no'}`; "
                f"candidate authorized by review: "
                f"`{'yes' if project['context']['candidate_authorized'] else 'no'}`.",
                f"- Missing mandatory evidence: {missing_text}.",
                f"- Effective-script coverage: base `{'complete' if base_coverage else 'incomplete'}`, "
                f"candidate `{'complete' if candidate_coverage else 'incomplete'}`; "
                f"lost coverage: `{'yes' if lost_coverage else 'no'}`.",
                f"- Scope drift: {project['policy']['scope_drift_count']}; "
                f"unknowns: {project['policy']['unknown_count']}; "
                f"evidence truncated: `{'yes' if project['policy']['evidence_truncated'] else 'no'}`.",
                "",
                "| Setting | Before | After | Change | Scope |",
                "| --- | --- | --- | --- | --- |",
            ])
            settings = project["native_changes"]["settings"]
            if settings:
                for change in settings:
                    before = change["before"]
                    after = change["after"]
                    if isinstance(before, dict):
                        before = f"sha256:{before['sha256']}"
                    if isinstance(after, dict):
                        after = f"sha256:{after['sha256']}"
                    percent = (
                        "undefined (zero baseline)"
                        if change["zero_baseline"]
                        else "not numeric"
                        if change["percent_change"] is None
                        else f"{change['percent_change']:+.0f}%"
                    )
                    field = html.escape(change["field"]).replace("`", "&#96;")
                    field = field.replace("|", "&#124;")
                    lines.append(
                        f"| `{field}` | `{before}` | `{after}` | {percent} | "
                        f"{change['classification']} |"
                    )
            else:
                lines.append("| _No setting changes reported_ | — | — | — | — |")
            lines.append("")
        selected = workspace["candidate_project"]
        lines.extend([
            "## Candidate decision",
            "",
            f"- Configured project: `{selected['project_path']}` at verified head "
            f"`{selected['revision']}`.",
            f"- Project decision: **{selected['policy']['outcome']}** "
            f"(exit {selected['policy']['exit_code']}); workspace candidate authorization: "
            f"`{'yes' if selected['workspace_authorized'] else 'no'}`.",
            f"- Candidate output SHA-256: `{selected['output_sha256']}`; "
            f"manifest SHA-256: `{selected['manifest_sha256']}`.",
            f"- Candidate context: `{selected['context_id']}`; target `{selected['target']}`; "
            f"profile `{selected['profile']['id']}` / build "
            f"`{selected['profile']['player_build']}` / `{selected['profile']['platform']}`.",
        ])
        deployment_project = next(
            (
                project
                for project in report["projects"]
                if project["project_path"] == selected["project_path"]
            ),
            None,
        )
        deployment_package = (
            deployment_project.get("deployment_package")
            if deployment_project is not None
            else None
        )
        if deployment_package is not None:
            if deployment_package.get("schema_version") == 2:
                lines.extend([
                    f"- Deployment manifest SHA-256: `{deployment_package['manifest_sha256']}` "
                    f"bound to base `{deployment_package['base_sha']}` / head "
                    f"`{deployment_package['head_sha']}`.",
                    "- Deployment roots: "
                    + "; ".join(
                        f"`{side}.{role}` `{root['status']}` `{root['inventory_sha256']}` "
                        f"({root['script_count']} scripts)"
                        for side in ("base", "head")
                        for role, root in deployment_package["roots"][side].items()
                    )
                    + ".",
                ])
            else:
                lines.extend([
                    f"- Deployment manifest SHA-256: `{deployment_package['manifest_sha256']}` "
                    f"bound to head `{deployment_package['head_sha']}`.",
                    "- Deployment roots: "
                    + "; ".join(
                        f"`{role}` `{root['status']}` `{root['inventory_sha256']}` "
                        f"({root['script_count']} scripts)"
                        for role, root in deployment_package["roots"].items()
                    )
                    + ".",
                ])
        lines.extend([
            "",
            "Only sanitized metadata is shown; private paths, raw scripts, dependency names, "
            "and asset/object names are omitted. The JSON report is the machine-readable evidence.",
        ])
        return "\n".join(lines) + "\n"

    event = report["event"]
    policy = report["policy"]
    counts = report["compatibility"]
    profile = report["profile"]
    lines = [
        "## Static VPX table review",
        "",
        "Table scripts are not executed. This report does not certify gameplay or cabinet behavior.",
        "",
        f"- Outcome: **{policy['outcome']}** (P1 exit {policy['exit_code']}; policy `{policy['requested']}`)",
        f"- Event: `{event['name']}`; fork: `{'yes' if event['is_fork'] else 'no'}`",
        f"- Base revision: `{event['base_sha']}`",
        f"- Candidate revision: `{event['head_sha']}`",
        f"- Merge ref SHA: `{event['merge_ref_sha'] or 'not applicable'}`",
        f"- Profile: `{profile['id']}` / build `{profile['player_build']}` / `{profile['platform']}`",
        f"- Target: `{report['target']}`",
        "",
        "| Compatibility | New | Existing | Resolved | Unassessed |",
        "| --- | ---: | ---: | ---: | ---: |",
        f"| Findings | {counts['new']} | {counts['existing']} | {counts['resolved']} | {counts['unassessed']} |",
        "",
        f"- Modeled changes: {report['native_changes']['streams']} streams, "
        f"{report['native_changes']['objects']} objects, {report['native_changes']['assets']} assets, "
        f"{len(report['native_changes']['settings'])} settings.",
        f"- Scope drift entries: {policy['scope_drift_count']}; unknowns: {policy['unknown_count']}.",
        f"- Evidence truncated: `{'yes' if policy['evidence_truncated'] else 'no'}`.",
        f"- Trusted engine: `{report['trust']['engine_sha256']}`.",
        f"- Trusted VPXTool: `{report['trust']['vpxtool_sha256']}`.",
        "",
        "Only sanitized metadata is shown; paths, raw scripts, dependency names and asset/object names are omitted.",
    ]
    for change in report["native_changes"]["settings"]:
        before = change["before"]
        after = change["after"]
        if isinstance(before, dict):
            before = f"sha256:{before['sha256']}"
        if isinstance(after, dict):
            after = f"sha256:{after['sha256']}"
        percent = (
            "undefined (zero baseline)"
            if change["zero_baseline"]
            else "not numeric"
            if change["percent_change"] is None
            else f"{change['percent_change']:+.0f}%"
        )
        lines.insert(
            lines.index("Only sanitized metadata is shown; paths, raw scripts, dependency names and asset/object names are omitted."),
            f"- Setting `{html.escape(change['field'])}`: `{before}` -> `{after}` ({percent}; {change['classification']}).",
        )
    return "\n".join(lines) + "\n"


def validate_output_path(
    workspace: Path, value: str, reserved: set[str], suffix: str
) -> Path:
    windows_path = PureWindowsPath(value)
    if (not value or "\x00" in value or "\\" in value
            or windows_path.is_absolute() or windows_path.drive):
        raise ValidationError("report output paths must be relative forward-slash paths")
    relative = PurePosixPath(value)
    if relative.is_absolute() or any(part in {"..", ".git"} for part in relative.parts):
        raise ValidationError("report output path escapes the workspace")
    if relative.parts and relative.parts[0].casefold() in {item.casefold() for item in reserved}:
        raise ValidationError("report output path overlaps a trusted checkout")
    if (
        len(relative.parts) != 2
        or relative.parts[0] != "reports"
        or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,123}" + re.escape(suffix), relative.name)
    ):
        raise ValidationError(
            f"report outputs must be a safe filename under reports/ ending in {suffix}"
        )
    root = workspace.resolve()
    report_directory = root / "reports"
    if report_directory.is_symlink():
        raise ValidationError("reports/ cannot be a symbolic link")
    destination = root.joinpath(*relative.parts)
    try:
        destination.resolve().relative_to(root)
    except ValueError as error:
        raise ValidationError("report output path escapes the workspace") from error
    return destination


def should_publish_candidate(
    policy: str,
    is_fork: bool,
    outcome: str,
    context: str = "source",
    package_profile_complete: bool = False,
    candidate_authorized: bool = False,
    project_outcome: str | None = None,
) -> bool:
    if policy not in {"deny", "allow"}:
        raise ValidationError("candidate publication policy must be deny or allow")
    return (
        policy == "allow"
        and not is_fork
        and outcome == "review_ready"
        and (project_outcome is None or project_outcome == "review_ready")
        and context in {"deployment", "release"}
        and package_profile_complete
        and candidate_authorized
    )


def _write_json(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=True, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def create_candidate_package(
    output_directory: Path,
    candidate_vpx: Path,
    report: dict,
    markdown: str,
    project_report: dict | None = None,
    *,
    project_root: Path,
    playtest_path: Path,
    run_url: str,
    artifact_name: str,
) -> Path:
    if not isinstance(report, dict):
        raise ValidationError("candidate package report is malformed")
    report_schema = report.get("schema_version")
    if (
        isinstance(report_schema, bool)
        or not isinstance(report_schema, int)
        or report_schema not in {1, 2}
    ):
        raise ValidationError("candidate package report has an unsupported schema")
    if report_schema == 1 and project_report is not None and project_report is not report:
        raise ValidationError("single-project report cannot use a separate project decision")
    if project_report is None:
        project_report = report
    if not isinstance(project_report, dict):
        raise ValidationError("candidate project report is malformed")
    project_schema = project_report.get("schema_version")
    if (
        isinstance(project_schema, bool)
        or not isinstance(project_schema, int)
        or project_schema != 1
    ):
        raise ValidationError("candidate project report has an unsupported schema")
    if (
        _is_link_or_junction(candidate_vpx)
        or not candidate_vpx.is_file()
        or _is_link_or_junction(project_root)
        or not project_root.is_dir()
    ):
        raise ValidationError("candidate VPX is missing or is not a regular file")
    project_root = project_root.resolve(strict=True)
    candidate_vpx = candidate_vpx.resolve(strict=True)
    try:
        candidate_vpx.relative_to(project_root)
    except ValueError as error:
        raise ValidationError("candidate VPX is outside the configured project") from error

    project_builds = project_report.get("builds")
    if not isinstance(project_builds, dict):
        raise ValidationError("candidate package is missing build receipt evidence")
    expected_candidate = project_builds.get("candidate")
    if not isinstance(expected_candidate, dict):
        raise ValidationError("candidate package is missing candidate build evidence")
    expected_sha = expected_candidate.get("output_sha256")
    if not SHA256_RE.fullmatch(str(expected_sha)) or file_digest(candidate_vpx) != expected_sha:
        raise ValidationError("candidate VPX differs from the selected build receipt")

    project_context = project_report.get("context")
    project_policy = project_report.get("policy")
    workspace = report.get("workspace")
    if (
        not isinstance(project_context, dict)
        or project_context.get("id") not in {"deployment", "release"}
        or project_context.get("candidate_authorized") is not True
        or project_context.get("package_profile_complete") is not True
        or not isinstance(project_policy, dict)
        or project_policy.get("outcome") != "review_ready"
    ):
        raise ValidationError("candidate package requires an authorized ready project report")
    if report_schema == 2:
        candidate_decision = (
            workspace.get("candidate_project")
            if isinstance(workspace, dict)
            else None
        )
        project_identity = expected_candidate.get("project_path")
        project_profile = project_report.get("profile")
        if (
            not isinstance(workspace, dict)
            or not isinstance(workspace.get("policy"), dict)
            or workspace["policy"].get("outcome") != "review_ready"
            or not isinstance(candidate_decision, dict)
            or candidate_decision.get("project_path") != project_identity
            or candidate_decision.get("revision") != expected_candidate.get("revision")
            or candidate_decision.get("workspace_authorized") is not True
            or candidate_decision.get("project_authorized") is not True
            or candidate_decision.get("candidate_authorized") is not True
            or candidate_decision.get("output_sha256") != expected_sha
            or candidate_decision.get("manifest_sha256")
            != expected_candidate.get("manifest_sha256")
            or candidate_decision.get("target") != project_report.get("target")
            or candidate_decision.get("profile") != project_profile
            or candidate_decision.get("context_id") != project_context.get("id")
            or candidate_decision.get("context") != project_context
            or candidate_decision.get("policy") != project_policy
        ):
            raise ValidationError("workspace decision does not authorize this project package")
    else:
        single_policy = report.get("policy")
        single_context = report.get("context")
        if (
            not isinstance(single_policy, dict)
            or single_policy.get("outcome") != "review_ready"
            or not isinstance(single_context, dict)
            or single_context.get("candidate_authorized") is not True
        ):
            raise ValidationError("single-project report does not authorize a candidate package")

    report_event = report.get("event")
    if (
        not isinstance(report_event, dict)
        or report_event.get("head_sha") != expected_candidate.get("revision")
    ):
        raise ValidationError("candidate package report differs from the verified head revision")

    if _is_link_or_junction(playtest_path) or not playtest_path.is_file():
        raise ValidationError("project PLAYTEST.md is missing or is a link")
    try:
        relative_playtest = playtest_path.resolve(strict=True).relative_to(project_root)
    except (OSError, ValueError) as error:
        raise ValidationError("project PLAYTEST.md is outside the configured project") from error
    current = project_root
    for part in relative_playtest.parts:
        current = current / part
        if _is_link_or_junction(current):
            raise ValidationError("project PLAYTEST.md traverses a link")
    if playtest_path.stat().st_size > 1024 * 1024:
        raise ValidationError("project PLAYTEST.md exceeds its size limit")
    try:
        playtest = playtest_path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise ValidationError(f"project PLAYTEST.md is unreadable: {error}") from error

    head_sha = expected_candidate.get("revision")
    if not SHA1_RE.fullmatch(str(head_sha)):
        raise ValidationError("candidate build receipt revision is malformed")
    if (
        not isinstance(run_url, str)
        or not re.fullmatch(r"https://[^/\s]+/.+/actions/runs/[0-9]+", run_url)
        or artifact_name != f"vpx-table-candidate-{head_sha}"
    ):
        raise ValidationError("tester handoff run or artifact identity is malformed")
    if (
        not isinstance(project_builds.get("base"), dict)
        or not isinstance(project_builds.get("candidate"), dict)
    ):
        raise ValidationError("candidate package is missing build receipt evidence")

    output_directory.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(candidate_vpx, output_directory / "candidate.vpx")
    _write_json(output_directory / "review.json", report)
    if project_report is not report:
        _write_json(output_directory / "project-review.json", project_report)
    (output_directory / "review.md").write_text(markdown, encoding="utf-8")
    _write_json(output_directory / "compatibility.json", {
        "schema_version": 1,
        "counts": project_report["compatibility"],
    })
    _write_json(output_directory / "build-receipts.json", {
        "schema_version": 1,
        "base": project_builds["base"],
        "candidate": project_builds["candidate"],
    })
    _write_json(output_directory / "deployment.json", {
        "schema_version": 1,
        "event": report["event"],
        "target": project_report["target"],
        "profile": project_report["profile"],
        "context": project_report["context"],
        "workspace_decision": (
            report["workspace"]["policy"]
            if isinstance(report.get("workspace"), dict)
            else report.get("policy")
        ),
        "candidate_project_decision": (
            report["workspace"]["candidate_project"]
            if isinstance(report.get("workspace"), dict)
            else {
                "project_path": expected_candidate["project_path"],
                "revision": expected_candidate["revision"],
                "output_sha256": expected_candidate["output_sha256"],
                "manifest_sha256": expected_candidate["manifest_sha256"],
                "context": project_context,
                "policy": project_policy,
            }
        ),
        "base": project_report["builds"]["base"],
        "candidate": project_report["builds"]["candidate"],
        "engine_sha256": report["trust"]["engine_sha256"],
        "vpxtool_sha256": report["trust"]["vpxtool_sha256"],
    })
    _write_json(output_directory / "provenance.json", {
        "schema_version": 1,
        "project_path": project_report.get("project_path", project_report["builds"]["candidate"]["project_path"]),
        "base_receipt_sha256": project_report["builds"]["base"]["receipt_sha256"],
        "candidate_receipt_sha256": project_report["builds"]["candidate"]["receipt_sha256"],
        "candidate_output_sha256": project_report["builds"]["candidate"]["output_sha256"],
        "manifest_sha256": project_report["builds"]["candidate"]["manifest_sha256"],
        "engine_revision": report["trust"]["engine_revision"],
        "engine_sha256": report["trust"]["engine_sha256"],
        "vpxtool_sha256": report["trust"]["vpxtool_sha256"],
        "catalog_sha256": report["trust"]["catalog_sha256"],
    })
    (output_directory / "PLAYTEST.md").write_text(playtest, encoding="utf-8")
    (output_directory / "TESTER-HANDOFF.md").write_text(
        f"# Independent tester handoff\n\n"
        f"- Review run: {run_url}\n"
        f"- Artifact name: `{artifact_name}` (retained for 3 days)\n"
        f"- Reviewed head: `{head_sha}`\n"
        f"- Candidate VPX SHA-256: `{expected_sha}`\n"
        "- This is static evidence only; it is not gameplay certification.\n\n"
        "## Verify before opening the table\n\n"
        "Run this PowerShell check after extracting the downloaded artifact:\n\n"
        "```powershell\n"
        "Get-Content .\\SHA256SUMS.txt | ForEach-Object {\n"
        "  $hash, $name = $_ -split '  ', 2\n"
        "  if ((Get-FileHash -LiteralPath $name -Algorithm SHA256).Hash -ne $hash) {\n"
        "    throw \"Checksum mismatch: $name\"\n"
        "  }\n"
        "}\n"
        "```\n\n"
        "## Recovery\n\n"
        "If any checksum fails, do not open or play the candidate. Keep the run "
        "URL and mismatch output, discard the extracted copy, and download the "
        "artifact again from that same run. If the artifact expired, request a "
        "new reviewed run for the exact source revision; do not rebuild or edit "
        "the downloaded VPX to repair it. Record human results separately in "
        "`PLAYTEST.md` and bind them to this candidate digest.\n",
        encoding="utf-8",
    )
    files = sorted(path for path in output_directory.iterdir() if path.is_file())
    sums = "".join(f"{file_digest(path)}  {path.name}\n" for path in files)
    (output_directory / "SHA256SUMS.txt").write_text(sums, encoding="ascii")
    return output_directory


def action_run_url(repository: str, run_id: str, server_url: str) -> str:
    if (
        not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository)
        or not re.fullmatch(r"[0-9]+", run_id)
        or not re.fullmatch(r"https://[^/\s]+", server_url)
    ):
        raise ValidationError("GitHub Actions run identity is malformed")
    return f"{server_url}/{repository}/actions/runs/{run_id}"


def write_action_outputs(path: Path, values: dict[str, object]) -> None:
    if not path:
        return
    with path.open("a", encoding="utf-8", newline="\n") as stream:
        for key, value in values.items():
            text = str(value).lower() if isinstance(value, bool) else str(value)
            if "\n" in text or "\r" in text:
                raise ValidationError(f"unsafe multiline action output: {key}")
            stream.write(f"{key}={text}\n")


def command_resolve() -> None:
    event_path = Path(os.environ["GITHUB_EVENT_PATH"])
    event = json.loads(event_path.read_text(encoding="utf-8"))
    inputs = {
        "base-sha": os.environ.get("INPUT_BASE_SHA", ""),
        "head-sha": os.environ.get("INPUT_HEAD_SHA", ""),
        "merge-ref-sha": os.environ.get("INPUT_MERGE_REF_SHA", ""),
    }
    revisions = resolve_revisions(
        os.environ["GITHUB_EVENT_NAME"],
        event,
        inputs,
        os.environ["GITHUB_SHA"],
        os.environ["GITHUB_REF"],
        os.environ["GITHUB_REPOSITORY"],
        os.environ["REUSABLE_WORKFLOW_REF"],
        os.environ["REUSABLE_WORKFLOW_SHA"],
    )
    revision_data = asdict(revisions)
    revision_path = Path(os.environ["RUNNER_TEMP"]) / "vpx-table-ci-revisions.json"
    _write_json(revision_path, revision_data)
    write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
        "base_sha": revisions.base_sha,
        "head_sha": revisions.head_sha,
        "merge_ref_sha": revisions.merge_ref_sha or "",
        "base_repository": revisions.base_repository,
        "head_repository": revisions.head_repository,
        "is_fork": revisions.is_fork,
        "event_name": revisions.event_name,
        "workflow_repository": os.environ["REUSABLE_WORKFLOW_REPOSITORY"],
        "workflow_sha": os.environ["REUSABLE_WORKFLOW_SHA"],
        "revisions_path": revision_path,
    })


def command_pins() -> None:
    pins = load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
        "engine_repository": pins["engine"]["repository"],
        "engine_revision": pins["engine"]["revision"],
        "engine_cargo_lock_sha256": pins["engine"]["cargo_lock_sha256"],
        "rust_toolchain": pins["engine"]["rust_toolchain"],
        "catalog_sha256": pins["catalog_sha256"],
    })


def command_verify_checkouts() -> None:
    resolutions = json.loads(Path(os.environ["REVISIONS_JSON"]).read_text(encoding="utf-8"))
    project_path = os.environ["PROJECT_PATH"]
    base_project = verify_checkout(
        Path(os.environ["BASE_CHECKOUT"]), resolutions["base_sha"], project_path
    )
    head_project = verify_checkout(
        Path(os.environ["HEAD_CHECKOUT"]), resolutions["head_sha"], project_path
    )
    write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
        "base_project": base_project,
        "head_project": head_project,
    })


def command_verify_tools() -> None:
    pins = load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    tools = configured_tools(pins)
    write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {"engine_sha256": tools.engine_sha256})


def command_verify_source() -> None:
    pins = load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    engine_root = Path(os.environ["ENGINE_CHECKOUT"])
    verify_engine_source(engine_root, pins)
    write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
        "engine_revision": pins["engine"]["revision"],
        "rust_toolchain": pins["engine"]["rust_toolchain"],
    })


def command_verify_toolchain() -> None:
    pins = load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    verify_rust_toolchain(pins["engine"]["rust_toolchain"])


def _review_scope(value: str) -> list[str]:
    tokens = [line.strip() for line in value.splitlines() if line.strip()]
    if len(tokens) > 512 or any(not SCOPE_RE.fullmatch(token) for token in tokens):
        raise ValidationError("expected-scope must contain at most 512 valid scope tokens")
    return tokens


def aggregate_project_reports(
    raw_reports: list[dict],
    revisions: Revisions,
    pins: dict,
    target: str,
    profile: dict,
    review_policy: str,
    engine_sha256: str,
    vpxtool_sha256: str,
    candidate_project_path: str,
) -> dict:
    if not raw_reports:
        raise ValidationError("at least one affected project is required")
    sanitized = [
        sanitize_report(
            raw,
            revisions,
            pins,
            raw.get("target") if isinstance(raw, dict) else target,
            profile,
            review_policy,
            engine_sha256,
            vpxtool_sha256,
        )
        for raw in raw_reports
    ]
    projects = []
    for item in sanitized:
        base_path = item["builds"]["base"]["project_path"]
        candidate_path = item["builds"]["candidate"]["project_path"]
        if base_path != candidate_path:
            raise ValidationError("base and candidate receipts identify different projects")
        project_path = _normalize_project_path(candidate_path, "build receipt project path")
        item["project_path"] = project_path
        projects.append(item)
    projects.sort(key=lambda item: item["project_path"])
    project_paths = [item["project_path"] for item in projects]
    if len(project_paths) != len(set(project_paths)):
        raise ValidationError("duplicate affected project reports are not allowed")

    candidate_project_path = _normalize_project_path(
        candidate_project_path, "configured candidate project path"
    )
    selected = [item for item in projects if item["project_path"] == candidate_project_path]
    if not selected:
        raise ValidationError("configured candidate project is not in the affected project set")
    if len(selected) != 1:
        raise ValidationError("duplicate configured candidate project reports are not allowed")
    selected = selected[0]

    rank = {"review_ready": 0, "review_required": 1, "scope_drift": 2, "incomplete_evidence": 3}
    outcome = max(
        (item["policy"]["outcome"] for item in projects),
        key=lambda value: rank[value],
    )

    def totals_for(reports: list[dict]) -> dict:
        truncated_projects = sum(
            item["policy"]["evidence_truncated"] for item in reports
        )
        return {
            "findings": {
                key: sum(item["compatibility"][key] for item in reports)
                for key in ("new", "existing", "resolved", "unassessed")
            },
            "modeled_changes": {
                "streams": sum(item["native_changes"]["streams"] for item in reports),
                "objects": sum(item["native_changes"]["objects"] for item in reports),
                "assets": sum(item["native_changes"]["assets"] for item in reports),
                "settings": sum(
                    len(item["native_changes"]["settings"]) for item in reports
                ),
                "object_field_changes": sum(
                    field["total_changed_fields"]
                    for item in reports
                    for field in item["native_changes"]["object_fields"]
                ),
                "dependencies": sum(
                    item["native_changes"]["dependencies"]["changes"]
                    for item in reports
                ),
            },
            "scope_drift": sum(
                item["policy"]["scope_drift_count"] for item in reports
            ),
            "unknowns": sum(item["policy"]["unknown_count"] for item in reports),
            "truncation": {
                "projects": truncated_projects,
                "any": truncated_projects > 0,
            },
        }

    profiles = {}
    for item in projects:
        profile_key = (
            item["target"],
            item["profile"]["id"],
            item["profile"]["player_build"],
            item["profile"]["platform"],
        )
        profiles.setdefault(profile_key, []).append(item)
    profile_totals = [
        {
            "target": key[0],
            "profile": group[0]["profile"],
            "project_count": len(group),
            "totals": totals_for(group),
        }
        for key, group in sorted(profiles.items())
    ]
    project_authorized = (
        selected["policy"]["outcome"] == "review_ready"
        and selected["context"]["candidate_authorized"]
        and selected["context"]["package_profile_complete"]
    )
    workspace_authorized = outcome == "review_ready" and project_authorized
    return {
        "schema_version": 2,
        "event": projects[0]["event"],
        "trust": projects[0]["trust"],
        "workspace": {
            "policy": {
                "requested": review_policy,
                "outcome": outcome,
                "exit_code": EXIT_CODES[outcome],
            },
            "project_count": len(projects),
            "profiles": [
                {"target": key[0], "profile": reports[0]["profile"]}
                for key, reports in sorted(profiles.items())
            ],
            "profile_totals": profile_totals,
            "totals": totals_for(projects),
            "candidate_project": {
                "project_path": candidate_project_path,
                "target": selected["target"],
                "profile": selected["profile"],
                "revision": selected["builds"]["candidate"]["revision"],
                "output_sha256": selected["builds"]["candidate"]["output_sha256"],
                "manifest_sha256": selected["builds"]["candidate"]["manifest_sha256"],
                "context_id": selected["context"]["id"],
                "context": selected["context"],
                "policy": selected["policy"],
                "candidate_authorized": selected["context"]["candidate_authorized"],
                "project_authorized": project_authorized,
                "workspace_authorized": workspace_authorized,
            },
        },
        "projects": projects,
    }


def select_candidate_project(
    report: dict,
    configured_project_path: str,
    expected_head_revision: str,
) -> dict:
    configured_project_path = _normalize_project_path(
        configured_project_path, "configured candidate project path"
    )
    expected_head_revision = _sha(expected_head_revision, "verified candidate revision")
    if report.get("schema_version") != 2 or not isinstance(report.get("workspace"), dict):
        raise ValidationError("workspace candidate report is missing or unsupported")
    projects = report.get("projects")
    if not isinstance(projects, list):
        raise ValidationError("affected project reports are missing")
    matches = [
        item for item in projects
        if isinstance(item, dict) and item.get("project_path") == configured_project_path
    ]
    if not matches:
        raise ValidationError("configured candidate project is not in the affected set")
    if len(matches) != 1:
        raise ValidationError("duplicate reports for configured candidate project")
    selected = matches[0]
    candidate = report["workspace"].get("candidate_project")
    if not isinstance(candidate, dict) or candidate.get("project_path") != configured_project_path:
        raise ValidationError("configured candidate project differs from workspace selection")
    builds = selected.get("builds")
    identity = builds.get("candidate") if isinstance(builds, dict) else None
    context = selected.get("context")
    policy = selected.get("policy")
    if (
        not isinstance(identity, dict)
        or identity.get("project_path") != configured_project_path
        or identity.get("revision") != expected_head_revision
        or candidate.get("revision") != expected_head_revision
    ):
        raise ValidationError("candidate project report does not match the verified head revision")
    for key in ("output_sha256", "manifest_sha256"):
        if candidate.get(key) != identity.get(key):
            raise ValidationError(f"workspace candidate {key} differs from project evidence")
    if (
        candidate.get("target") != selected.get("target")
        or candidate.get("profile") != selected.get("profile")
        or not isinstance(context, dict)
        or not isinstance(policy, dict)
        or candidate.get("context_id") != context.get("id")
        or candidate.get("context") != context
        or candidate.get("policy") != policy
        or candidate.get("candidate_authorized") != context.get("candidate_authorized")
        or candidate.get("project_authorized") != (
            policy.get("outcome") == "review_ready"
            and context.get("candidate_authorized") is True
            and context.get("package_profile_complete") is True
        )
        or candidate.get("workspace_authorized") != (
            report["workspace"]["policy"].get("outcome") == "review_ready"
            and candidate.get("project_authorized") is True
        )
    ):
        raise ValidationError("workspace candidate decision differs from project evidence")
    return selected


def project_target(project: Path) -> str:
    manifest_path = project / "vpx-project.toml"
    try:
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError, UnicodeDecodeError) as error:
        raise ValidationError(f"project manifest is unavailable or malformed: {error}") from error
    toolchain = manifest.get("toolchain") if isinstance(manifest, dict) else None
    target = toolchain.get("vpx_target") if isinstance(toolchain, dict) else None
    if not isinstance(target, str) or not TARGET_RE.fullmatch(target):
        raise ValidationError("project target is missing or malformed")
    return target


def _candidate_output(
    project: Path,
    expected_sha256: str,
    expected_manifest_sha256: str | None = None,
) -> Path:
    manifest_path = project / "vpx-project.toml"
    try:
        if manifest_path.is_symlink() or not manifest_path.is_file():
            raise ValidationError("candidate project manifest is not a regular file")
        if manifest_path.stat().st_size > 1024 * 1024:
            raise ValidationError("candidate project manifest exceeds the supported size")
        if (
            expected_manifest_sha256 is not None
            and file_digest(manifest_path) != _sha(
                expected_manifest_sha256, "candidate manifest digest", SHA256_RE
            )
        ):
            raise ValidationError("candidate manifest differs from the verified build receipt")
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise ValidationError(f"candidate project manifest is unavailable or malformed: {error}") from error
    build = manifest.get("build") if isinstance(manifest, dict) else None
    directory = build.get("directory") if isinstance(build, dict) else None
    filename = build.get("filename") if isinstance(build, dict) else None
    if not isinstance(directory, str) or not isinstance(filename, str):
        raise ValidationError("candidate build output is missing from the project manifest")

    relative_directory = PurePosixPath(directory)
    relative_filename = PurePosixPath(filename)
    if (
        not directory
        or "\\" in directory
        or PureWindowsPath(directory).is_absolute()
        or PureWindowsPath(directory).drive
        or relative_directory.is_absolute()
        or not relative_directory.parts
        or any(part in {"", ".", "..", ".git"} for part in relative_directory.parts)
        or "\\" in filename
        or PureWindowsPath(filename).is_absolute()
        or PureWindowsPath(filename).drive
        or len(relative_filename.parts) != 1
        or relative_filename.suffix.casefold() != ".vpx"
        or any(part in {"", ".", "..", ".git"} for part in relative_filename.parts)
    ):
        raise ValidationError("candidate build output path is not a safe relative VPX path")

    root = project.resolve(strict=True)
    output = root
    for part in (*relative_directory.parts, relative_filename.name):
        output = output / part
        if output.is_symlink() or output.is_junction():
            raise ValidationError("candidate VPX output cannot traverse a link")
    try:
        resolved = output.resolve(strict=True)
        resolved.relative_to(root)
    except (OSError, ValueError) as error:
        raise ValidationError("candidate VPX output is missing or escapes the project") from error
    if not resolved.is_file():
        raise ValidationError("candidate VPX output is not a regular file")
    if file_digest(resolved) != _sha(expected_sha256, "candidate output digest", SHA256_RE):
        raise ValidationError("candidate VPX bytes do not match the verified build receipt")
    return resolved


def community_index_environment(directory: Path) -> dict[str, str]:
    """Create a deterministic empty replacement index for complete compatibility coverage."""
    index_path = directory / "community-index.json"
    payload = b'{"schema_version":1,"entries":[]}\n'
    index_path.write_bytes(payload)
    return {
        "VPX_COMMUNITY_INDEX": str(index_path.resolve()),
        "VPX_COMMUNITY_SHA256": hashlib.sha256(payload).hexdigest(),
    }


def command_review() -> None:
    workspace = Path(os.environ["GITHUB_WORKSPACE"])
    reserved = {"_trusted-workflow", "_engine", "_table"}
    json_output = validate_output_path(
        workspace, os.environ.get("INPUT_REPORT_JSON", ""), reserved, ".json"
    )
    markdown_output = validate_output_path(
        workspace, os.environ.get("INPUT_REPORT_MARKDOWN", ""), reserved, ".md"
    )
    if json_output == markdown_output:
        raise ValidationError("JSON and Markdown report outputs must differ")
    if json_output.exists() or markdown_output.exists():
        raise ValidationError("report destination already exists")

    resolutions = json.loads(Path(os.environ["REVISIONS_JSON"]).read_text(encoding="utf-8"))
    base_checkout = Path(os.environ["BASE_CHECKOUT"])
    head_checkout = Path(os.environ["HEAD_CHECKOUT"])
    configured_project_path = _normalize_project_path(
        os.environ["PROJECT_PATH"], "configured project path"
    )
    base_root = verify_checkout(
        base_checkout, resolutions["base_sha"], configured_project_path
    )
    head_root = verify_checkout(
        head_checkout, resolutions["head_sha"], configured_project_path
    )
    affected = select_affected_projects(
        base_checkout,
        head_checkout,
        resolutions["base_sha"],
        resolutions["head_sha"],
    )
    pins = load_pins(Path(os.environ["TRUSTED_WORKFLOW_ROOT"]) / "scripts" / "vpx-table-ci-pins.json")
    tools = configured_tools(pins)

    profile = {
        "id": os.environ["INPUT_PROFILE_ID"],
        "player_build": int(os.environ["INPUT_PLAYER_BUILD"]),
        "platform": os.environ["INPUT_PLATFORM"],
    }
    target = os.environ["INPUT_TARGET"]
    review_policy = os.environ["INPUT_REVIEW_POLICY"]
    if review_policy not in {"advisory", "require-ready"}:
        raise ValidationError("review policy must be advisory or require-ready")
    if not TARGET_RE.fullmatch(target):
        raise ValidationError("target must be a dotted VPX target version")
    if project_target(head_root) != target or project_target(base_root) != target:
        raise ValidationError("configured target differs from the project's verified manifest")
    scopes = _review_scope(os.environ.get("INPUT_EXPECTED_SCOPE", ""))
    review_context = os.environ.get("INPUT_REVIEW_CONTEXT", "source")
    if review_context not in {"source", "build", "deployment", "release"}:
        raise ValidationError("review context must be source, build, deployment, or release")
    package_path = os.environ.get("INPUT_DEPLOYMENT_PACKAGE_PATH", "").strip()
    deployment_package = None
    if review_context in {"deployment", "release"}:
        if not package_path:
            raise ValidationError("deployment and release reviews require a verified package")
        if (
            os.environ.get("INPUT_APPLICATION_ROOT_DECLARED", "").strip()
            or os.environ.get("INPUT_PREFERENCES_ROOT_DECLARED", "").strip()
        ):
            raise ValidationError(
                "deployment package roots cannot be combined with generic root aliases"
            )
        deployment_package = load_deployment_package(
            head_root,
            package_path,
            profile,
            configured_project_path,
            resolutions["head_sha"],
            resolutions["base_sha"],
        )
    elif package_path:
        raise ValidationError(
            "deployment package path is only valid for deployment or release"
        )
    revisions = Revisions(
        event_name=resolutions["event_name"],
        base_sha=resolutions["base_sha"],
        head_sha=resolutions["head_sha"],
        merge_ref_sha=resolutions["merge_ref_sha"],
        base_repository=resolutions["base_repository"],
        head_repository=resolutions["head_repository"],
        is_fork=resolutions["is_fork"],
        event_ref=resolutions["event_ref"],
    )

    with tempfile.TemporaryDirectory(prefix="vpx-table-review-") as temp:
        community_env = community_index_environment(Path(temp))
        raw_reports = []
        for index, project_path in enumerate(affected):
            base_project = base_checkout if project_path == "." else verify_checkout(
                base_checkout, resolutions["base_sha"], project_path
            )
            head_project = head_checkout if project_path == "." else verify_checkout(
                head_checkout, resolutions["head_sha"], project_path
            )
            base_project_target = project_target(base_project)
            head_project_target = project_target(head_project)
            if base_project_target != head_project_target:
                raise ValidationError(
                    f"affected project {project_path} changed VPX target between revisions"
                )
            project_target_value = base_project_target
            project_dir = Path(temp) / f"project-{index}"
            project_dir.mkdir()
            raw_json = project_dir / "raw-review.json"
            raw_markdown = project_dir / "raw-review.md"
            command = [
                str(tools.engine), "--table-review", "compare",
                "--base", str(base_project), "--candidate", str(head_project),
                "--base-checkout", str(base_checkout),
                "--base-revision", resolutions["base_sha"],
                "--candidate-checkout", str(head_checkout),
                "--candidate-revision", resolutions["head_sha"],
                "--target", project_target_value,
                "--profile-id", profile["id"],
                "--player-build", str(profile["player_build"]),
                "--platform", profile["platform"],
                "--json", str(raw_json), "--markdown", str(raw_markdown),
            ]
            for scope in scopes:
                command.extend(["--scope", scope])
            project_context = (
                review_context
                if project_path == configured_project_path
                else "source"
            )
            command.extend(["--context", project_context])
            if deployment_package is not None and project_path == configured_project_path:
                for side in ("base", "candidate"):
                    side_roots = (
                        deployment_package["base_roots"]
                        if side == "base"
                        else deployment_package["roots"]
                    )
                    command.extend([
                        f"--{side}-application-root",
                        str(side_roots["application"]["path"]),
                        f"--{side}-preferences-root",
                        str(side_roots["preferences"]["path"]),
                    ])
            else:
                application_root = os.environ.get(
                    "INPUT_APPLICATION_ROOT_DECLARED", ""
                ).strip()
                preferences_root = os.environ.get(
                    "INPUT_PREFERENCES_ROOT_DECLARED", ""
                ).strip()
                if application_root:
                    command.extend(["--application-root", application_root])
                if preferences_root:
                    command.extend(["--preferences-root", preferences_root])
            if os.environ.get("INPUT_RELEASE_MANIFEST_DECLARED", "false").lower() == "true":
                command.extend(["--release-manifest", "declared"])
            if os.environ.get("INPUT_MAINTAINER_APPROVAL_DECLARED", "false").lower() == "true":
                command.extend(["--release-approved", "declared"])
            review_env = dict(os.environ)
            review_env.update(community_env)
            result = subprocess.run(
                command,
                capture_output=True,
                stdin=subprocess.DEVNULL,
                env=review_env,
                timeout=900,
                check=False,
            )
            if result.returncode not in EXIT_CODES.values():
                detail = result.stderr.decode("utf-8", errors="replace")[-2000:]
                raise ValidationError(
                    f"P1 table review failed for {project_path} with exit {result.returncode}: {detail.strip()}"
                )
            if not raw_json.is_file() or not raw_markdown.is_file():
                raise ValidationError(
                    f"P1 table review did not produce both report files for {project_path}"
                )
            try:
                raw = json.loads(raw_json.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError) as error:
                raise ValidationError(
                    f"P1 review JSON is missing or malformed for {project_path}: {error}"
                ) from error
            if not isinstance(raw, dict) or raw.get("exit_code") != result.returncode:
                raise ValidationError(
                    f"P1 process exit code differs from its report for {project_path}"
                )
            if deployment_package is not None and project_path == configured_project_path:
                verify_deployment_script_evidence(
                    raw, deployment_package, deployment_package, profile
                )
            raw_reports.append(raw)

        report = aggregate_project_reports(
            raw_reports,
            revisions,
            pins,
            target,
            profile,
            review_policy,
            tools.engine_sha256,
            tools.vpxtool_sha256,
            configured_project_path,
        )
        report["trust"]["workflow_sha"] = os.environ["REUSABLE_WORKFLOW_SHA"]
        for project in report["projects"]:
            project["trust"]["workflow_sha"] = os.environ["REUSABLE_WORKFLOW_SHA"]
        selected_project = select_candidate_project(
            report, configured_project_path, resolutions["head_sha"]
        )
        if deployment_package is not None:
            def summarize_roots(roots):
                return {
                    role: {
                        key: root[key]
                        for key in (
                            "status",
                            "inventory_sha256",
                            "script_count",
                            "total_bytes",
                        )
                    }
                    for role, root in roots.items()
                }

            if deployment_package["schema_version"] == 1:
                selected_project["deployment_package"] = {
                    "schema_version": 1,
                    "manifest_sha256": deployment_package["manifest_sha256"],
                    "project_path": configured_project_path,
                    "head_sha": resolutions["head_sha"],
                    "profile": profile,
                    "roots": summarize_roots(deployment_package["roots"]),
                }
            else:
                selected_project["deployment_package"] = {
                    "schema_version": 2,
                    "manifest_sha256": deployment_package["manifest_sha256"],
                    "project_path": configured_project_path,
                    "base_sha": deployment_package["base_sha"],
                    "head_sha": resolutions["head_sha"],
                    "profile": profile,
                    "roots": {
                        "base": summarize_roots(deployment_package["base_roots"]),
                        "head": summarize_roots(deployment_package["roots"]),
                    },
                }
        markdown = render_summary(report)
        candidate_output = _candidate_output(
            head_root,
            selected_project["builds"]["candidate"]["output_sha256"],
            selected_project["builds"]["candidate"]["manifest_sha256"],
        )
        _write_json(json_output, report)
        markdown_output.parent.mkdir(parents=True, exist_ok=True)
        markdown_output.write_text(markdown, encoding="utf-8")
        summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary_path:
            with Path(summary_path).open("a", encoding="utf-8") as summary:
                summary.write(markdown)

        candidate_allowed = should_publish_candidate(
            os.environ.get("CANDIDATE_ARTIFACT_POLICY", "deny"),
            revisions.is_fork,
            report["workspace"]["policy"]["outcome"],
            selected_project["context"]["id"],
            selected_project["context"]["package_profile_complete"],
            selected_project["context"]["candidate_authorized"],
            selected_project["policy"]["outcome"],
        )
        package_path = ""
        if candidate_allowed:
            package_path = str(create_candidate_package(
                Path(os.environ["RUNNER_TEMP"]) / "vpx-table-candidate",
                candidate_output,
                report,
                markdown,
                selected_project,
                project_root=head_root,
                playtest_path=head_root / "PLAYTEST.md",
                run_url=action_run_url(
                    os.environ.get("GITHUB_REPOSITORY", ""),
                    os.environ.get("GITHUB_RUN_ID", ""),
                    os.environ.get("GITHUB_SERVER_URL", "https://github.com"),
                ),
                artifact_name=f"vpx-table-candidate-{resolutions['head_sha']}",
            ))
        write_action_outputs(Path(os.environ["GITHUB_OUTPUT"]), {
            "outcome": report["workspace"]["policy"]["outcome"],
            "policy_passed": (
                review_policy == "advisory"
                or report["workspace"]["policy"]["outcome"] == "review_ready"
            ),
            "candidate_allowed": candidate_allowed,
            "package_path": package_path,
        })


def command_enforce_policy() -> None:
    if os.environ.get("INPUT_REVIEW_POLICY") == "require-ready" and os.environ.get("REVIEW_OUTCOME") != "review_ready":
        raise ValidationError(
            f"required review policy rejected outcome {os.environ.get('REVIEW_OUTCOME', 'missing')}"
        )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "command",
        choices=(
            "resolve", "pins", "verify-checkouts", "verify-source",
            "verify-toolchain", "verify-tools", "review", "enforce-policy",
        ),
    )
    args = parser.parse_args()
    try:
        {
            "resolve": command_resolve,
            "pins": command_pins,
            "verify-checkouts": command_verify_checkouts,
            "verify-source": command_verify_source,
            "verify-toolchain": command_verify_toolchain,
            "verify-tools": command_verify_tools,
            "review": command_review,
            "enforce-policy": command_enforce_policy,
        }[args.command]()
    except (ValidationError, KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"VPX_TABLE_CI_ERROR: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
