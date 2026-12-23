"""End-to-end dry-run smoke test for the reusable table release automation."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from scripts import vpx_table_ci as table_ci
from scripts import vpx_table_release as table_release


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run_git(repo: Path, *args: str) -> str:
    res = subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        check=True,
        timeout=30,
        stdin=subprocess.DEVNULL,
    )
    return res.stdout.strip()


def verify(server: Path, vpxtool: Path) -> None:
    pins = table_ci.load_pins(ROOT / "scripts" / "vpx-table-ci-pins.json")
    with tempfile.TemporaryDirectory(prefix="vpx-table-release-smoke-") as temp:
        tmp = Path(temp)
        # Give local builds, including uncommitted edits, a real fixture revision.
        engine_root = tmp / "engine-repo"
        engine_root.mkdir()
        for directory in ("data", "scripts", "vendor"):
            (engine_root / directory).mkdir()
        for name in (
            "Cargo.lock", "scripts/vpxtool-pin.json",
            "data/compatibility-rules-v2.json", "data/compatibility-detectors-v1.json",
        ):
            shutil.copyfile(ROOT / name, engine_root / name)
        shutil.copytree(ROOT / "vendor/vpxtool", engine_root / "vendor/vpxtool")
        run_git(engine_root, "init", "-q")
        run_git(engine_root, "add", ".")
        run_git(engine_root, "-c", "user.email=ci@example.invalid", "-c", "user.name=CI Fixture",
                "commit", "-qm", "Embedded engine source fixture")
        pins["engine"]["revision"] = run_git(engine_root, "rev-parse", "HEAD")
        pins["engine"]["cargo_lock_sha256"] = table_ci.normalized_file_digest(engine_root / "Cargo.lock")
        stale_standalone = vpxtool if vpxtool != server else tmp / "missing-standalone-vpxtool.exe"
        tools = table_ci.verify_tools(engine_root, server, pins, stale_standalone)
        assert tools.standalone_vpxtool is None
        engine_sha = tools.engine_sha256

        remote = tmp / "origin.git"
        subprocess.run(["git", "init", "--bare", "-q", str(remote)], check=True)

        repo = tmp / "table-repo"
        repo.mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True)
        run_git(repo, "config", "user.email", "ci@example.invalid")
        run_git(repo, "config", "user.name", "CI Fixture")
        run_git(repo, "remote", "add", "origin", str(remote))

        (repo / "src").mkdir(parents=True)
        (repo / "release").mkdir(parents=True)
        base_vpx = tmp / "generated.vpx"
        subprocess.run([str(vpxtool), "new", str(base_vpx)], check=True, capture_output=True, timeout=120)
        subprocess.run(
            [str(vpxtool), "extract", "-o", str(repo / "src" / "table"), str(base_vpx)],
            check=True, capture_output=True, timeout=120,
        )
        (repo / "src" / "table" / "version.txt").write_bytes(b"1072")
        (repo / "src" / "table" / "script.vbs").write_bytes(b"Option Explicit\r\n")
        (repo / "vpx-project.toml").write_text(
            """[project]
name = "Generated Release Demo"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Generated Release Demo.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
""",
            encoding="utf-8",
        )
        (repo / "CREDITS.md").write_text("# Credits\nGenerated fixture only.\n", encoding="utf-8")
        (repo / "secret.rom").write_bytes(b"UNAUTHORIZED")
        release_meta = {
            "schema_version": 1,
            "version": "1.0.0",
            "credits": [
                {"name": "Generated Author", "role": "Author", "attribution": "Generated fixture"}
            ],
            "rights": {
                "license": "MIT",
                "redistribution_authorized": True,
                "third_party_cleared": True,
                "roms_excluded": True,
                "authorization_reference": "Generated fixture MIT authorization",
            },
            "dependencies": [
                {
                    "name": "VPX 10.9",
                    "kind": "player",
                    "version_or_constraint": ">=10.9.0-7328",
                    "optional": False,
                    "note": "Explicit desktop profile",
                }
            ],
            "manual_evidence": [],
            "known_limitations": [
                "Generated blank fixture only; no scripts executed and no gameplay certified."
            ],
            "allowlisted_docs": ["CREDITS.md"],
        }
        (repo / "release" / "table-release.json").write_text(
            json.dumps(release_meta, indent=2) + "\n", encoding="utf-8"
        )
        run_git(repo, "add", ".")
        run_git(repo, "commit", "-q", "-m", "Initial generated release fixture")
        run_git(repo, "push", "-q", "-u", "origin", "main")
        main_sha = run_git(repo, "rev-parse", "HEAD")

        # Verify merge ancestry + unused tag passes on main_sha.
        table_release.verify_merged_and_unused_tag(
            repo, main_sha, "main", "v1.0.0", event_name="workflow_dispatch", check_remote=True
        )

        # Build cleanly with real vpx-mcp --table-review build and package dry-run release!
        build_json = tmp / "build.json"
        build_md = tmp / "build.md"
        build_res = subprocess.run(
            [
                str(server), "--table-review", "build",
                "--project", str(repo),
                "--target", "10.9",
                "--json", str(build_json),
                "--markdown", str(build_md),
            ],
            capture_output=True, text=True, timeout=300,
        )
        assert build_res.returncode == 0, build_res.stderr
        provenance_path = repo / "build" / "provenance.json"
        provenance = json.loads(provenance_path.read_text(encoding="utf-8"))
        evidence = provenance["evidence"]
        table_release.verify_build_toolchain(evidence, tools, pins["vpxtool"]["version"])
        candidate_vpx = repo / evidence["output_path"]
        extracted_dir = tmp / "extracted-candidate"
        subprocess.run(
            [str(vpxtool), "extract", "-o", str(extracted_dir), str(candidate_vpx)],
            check=True, capture_output=True, timeout=120,
        )
        extracted_tree_sha = table_release.hash_extracted_tree(extracted_dir)

        loaded_meta, meta_sha, allowlisted_docs = table_release.load_release_metadata(
            repo, "release/table-release.json", "1.0.0", "10.9", main_sha
        )
        compat_res = subprocess.run(
            [str(server), "--analyze-compatibility"],
            input=json.dumps({
                "schema_version": 1,
                "path": candidate_vpx.name,
                "profiles": [{
                    "id": "windows-7328",
                    "player_build": 7328,
                    "platform": "windows",
                    "application_root": None,
                    "preferences_root": None,
                }],
                "detectors": [],
                "limit": 40,
            }).encode("utf-8"),
            env={**os.environ, "VPX_TABLES_ROOT": str(candidate_vpx.parent)},
            capture_output=True, timeout=120,
        )
        assert compat_res.returncode in {0, 3}, compat_res.stderr
        compat_raw = json.loads(compat_res.stdout)
        prof = compat_raw["profiles"][0]
        approval = table_release.evaluate_publication_approval(
            "deny", "", False, "1.0.0", main_sha,
            evidence["source"]["sha256"], evidence["manifest_sha256"],
            evidence["embedded_script_sha256"], evidence["output"]["sha256"], extracted_tree_sha,
        )
        manifest = {
            "schema_version": 1,
            "release_version": "1.0.0",
            "tag": "v1.0.0",
            "commit": {"sha": main_sha, "default_branch": "main", "merged_on_default_branch": True},
            "project": {"name": evidence["project_name"], "version": "1.0.0", "target": "10.9", "path": "."},
            "inputs": {
                "manifest_sha256": evidence["manifest_sha256"],
                "source_sha256": evidence["source"]["sha256"],
                "source_file_count": evidence["source"]["file_count"],
                "source_total_bytes": evidence["source"]["total_bytes"],
                "embedded_script_sha256": evidence["embedded_script_sha256"],
                "release_metadata_sha256": meta_sha,
            },
            "output": {
                "filename": candidate_vpx.name,
                "sha256": evidence["output"]["sha256"],
                "bytes": evidence["output"]["bytes"],
                "extracted_tree_sha256": extracted_tree_sha,
                "build_receipt_sha256": table_ci.file_digest(provenance_path),
            },
            "toolchain": {
                "engine_repository": pins["engine"]["repository"],
                "engine_revision": pins["engine"]["revision"],
                "engine_sha256": engine_sha,
                "vpxtool_version": pins["vpxtool"]["version"],
                "vpxtool_revision": pins["vpxtool"]["revision"],
                "vpxtool_sha256": table_ci.file_digest(server),
                "rust_toolchain": pins["engine"]["rust_toolchain"],
            },
            "rules": {"catalog_sha256": pins["catalog_sha256"], "ruleset": prof["scripts"]["ruleset"]},
            "effective_script": {
                "profile": {"id": "windows-7328", "player_build": 7328, "platform": "windows"},
                "embedded_sha256": prof["scripts"]["embedded"]["sha256"],
                "selected_sha256": None,
                "origin": None,
                "search_policy_sha256": prof["scripts"]["search_policy_sha256"],
                "inventory_sha256": prof["scripts"]["inventory_sha256"],
                "coverage_complete": prof["scripts"]["coverage_complete"],
            },
            "credits": loaded_meta["credits"],
            "rights": loaded_meta["rights"],
            "dependencies": loaded_meta["dependencies"],
            "compatibility": {
                "counts": {"new": 0, "existing": len(prof["snapshot"]["findings"]), "resolved": 0, "unassessed": 0},
                "rules_catalog_sha256": pins["catalog_sha256"],
                "checks_with_gaps": sum(1 for c in prof["snapshot"]["checks"] if c["status"] != "complete"),
                "complete": compat_raw["complete"],
            },
            "manual_evidence": loaded_meta["manual_evidence"],
            "known_limitations": loaded_meta["known_limitations"],
            "approval": approval,
            "packaged_files": [],
        }

        dist_dir = tmp / "dist"
        archive, checksum = table_release.package_and_verify_release(
            dist_dir,
            "generated-release-demo",
            candidate_vpx,
            provenance_path,
            {"schema_version": 1, "counts": manifest["compatibility"]["counts"]},
            {"schema_version": 1, "commit_sha": main_sha},
            manifest,
            allowlisted_docs,
            vpxtool,
        )
        assert archive.is_file() and checksum.is_file()
        with zipfile.ZipFile(archive, "r") as zf:
            names = set(zf.namelist())
        assert "secret.rom" not in names and "CREDITS.md" in names and "SHA256SUMS.txt" in names

        # Check reused tag refusal on origin remote (remove generated build/ first so dirty check passes).
        shutil.rmtree(repo / "build")
        run_git(repo, "tag", "v1.0.0", main_sha)
        run_git(repo, "push", "-q", "origin", "refs/tags/v1.0.0")
        try:
            table_release.verify_merged_and_unused_tag(
                repo, main_sha, "main", "v1.0.0", event_name="workflow_dispatch", check_remote=True
            )
        except table_release.ReleaseError as exc:
            assert "reused tag" in str(exc)
        else:
            raise AssertionError("Expected reused tag refusal")

    print("PASS: P6 dry-run table release build, allowlisted package, checksum verification, and negative gates")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--vpxtool", type=Path)
    args = parser.parse_args()
    server = args.server.resolve(strict=True)
    verify(server, (args.vpxtool or server).resolve(strict=True))
