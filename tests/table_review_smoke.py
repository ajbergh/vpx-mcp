"""Headless review smoke using generated project source and pinned VPXTool."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path


def copy_project(example, destination):
    destination.mkdir(parents=True)
    shutil.copyfile(example / "vpx-project.toml", destination / "vpx-project.toml")
    shutil.copytree(example / "src" / "table", destination / "src" / "table")


def set_friction(project, friction):
    data = project / "src" / "table" / "gamedata.json"
    values = json.loads(data.read_text(encoding="utf-8"))
    values["friction"] = friction
    data.write_text(json.dumps(values, indent=2) + "\n", encoding="utf-8")


def set_legacy_ball_mapping(project, enabled):
    data = project / "src" / "table" / "gamedata.json"
    values = json.loads(data.read_text(encoding="utf-8"))
    values["ball_spherical_mapping"] = enabled
    data.write_text(json.dumps(values, indent=2) + "\n", encoding="utf-8")


def verify(server, vpxtool, example):
    with tempfile.TemporaryDirectory(prefix="vpx-table-review-") as directory:
        root = Path(directory)
        base = root / "projects" / "base"
        candidate = root / "projects" / "candidate"
        copy_project(example, base)
        copy_project(example, candidate)
        set_friction(base, 0.075)
        set_friction(candidate, 0.120)
        manifest = tomllib.loads((candidate / "vpx-project.toml").read_text(encoding="utf-8"))
        target = manifest["toolchain"]["vpx_target"]
        report_dir = root / "reports"
        report_dir.mkdir()
        json_path = report_dir / "review.json"
        markdown_path = report_dir / "review.md"
        result = subprocess.run(
            [
                str(server),
                "--table-review",
                "compare",
                "--base",
                str(base),
                "--candidate",
                str(candidate),
                "--vpxtool",
                str(vpxtool or root / "obsolete-vpxtool.exe"),
                "--target",
                target,
                "--profile-id",
                "generated-windows-7328",
                "--player-build",
                "7328",
                "--platform",
                "windows",
                "--scope",
                "setting:friction",
                "--json",
                str(json_path),
                "--markdown",
                str(markdown_path),
            ],
            capture_output=True,
            text=True,
            timeout=300,
        )
        assert "--vpxtool is deprecated and ignored" in result.stderr, result.stderr
        report = json.loads(json_path.read_bytes())
        assert result.returncode == report["exit_code"], result.stderr
        assert report["schema_version"] == 1
        assert report["policy_outcome"] in {
            "review_ready",
            "review_required",
            "incomplete_evidence",
        }
        assert report["base"]["output_sha256"] != report["candidate"]["output_sha256"]
        assert report["base"]["revision"] is None
        assert report["candidate"]["revision"] is None
        assert report["compatibility"]["counts"]["new"] == 0
        friction, = [change for change in report["setting_changes"] if change["field"] == "friction"]
        assert friction["before"] == float(__import__("struct").unpack("f", __import__("struct").pack("f", 0.075))[0])
        assert friction["after"] == float(__import__("struct").unpack("f", __import__("struct").pack("f", 0.120))[0])
        assert abs(friction["percent_change"] - 60.0) < 0.00002
        assert (
            "| <code>friction</code> | <code>0.075</code> | <code>0.120</code> | +60% | in_scope |"
            in markdown_path.read_text(encoding="utf-8")
        )

        community_index = root / "community-index.json"
        community_bytes = json.dumps(
            {"schema_version": 1, "entries": []}, separators=(",", ":")
        ).encode("utf-8")
        community_index.write_bytes(community_bytes)
        complete_static_env = {
            key: value
            for key, value in os.environ.items()
            if not key.startswith("VPX_")
        }
        complete_static_env["VPX_COMMUNITY_INDEX"] = str(community_index)
        complete_static_env["VPX_COMMUNITY_SHA256"] = hashlib.sha256(
            community_bytes
        ).hexdigest()
        build_base = root / "projects" / "base-build-context"
        build_candidate = root / "projects" / "candidate-build-context"
        copy_project(example, build_base)
        copy_project(example, build_candidate)
        set_friction(build_base, 0.075)
        set_friction(build_candidate, 0.120)
        build_json = report_dir / "build-context.json"
        build_markdown = report_dir / "build-context.md"
        build_context = subprocess.run(
            [
                str(server),
                "--table-review", "compare",
                "--base", str(build_base),
                "--candidate", str(build_candidate),
                "--target", target,
                "--profile-id", "generated-windows-7328",
                "--player-build", "7328",
                "--platform", "windows",
                "--scope", "setting:friction",
                "--context", "build",
                "--json", str(build_json),
                "--markdown", str(build_markdown),
            ],
            capture_output=True,
            text=True,
            env=complete_static_env,
            timeout=300,
        )
        assert build_json.is_file(), build_context.stderr
        build_report = json.loads(build_json.read_bytes())
        assert build_context.returncode == build_report["exit_code"]
        assert build_report["policy_outcome"] == "incomplete_evidence"
        assert build_report["context"]["id"] == "build"
        assert not build_report["context"]["candidate_authorized"]
        build_evidence = {
            item["id"]: item["status"]
            for item in build_report["context"]["mandatory_evidence"]
        }
        assert build_evidence["clean-build"] == "observed"
        assert build_evidence["comparison-evidence"] == "missing"
        incomplete_checks = {
            check["check_id"]
            for check in build_report["compatibility"]["checks"]
            if check["base_status"] != "complete"
            or check["candidate_status"] != "complete"
        }
        assert "legacy-ball" in incomplete_checks
        assert incomplete_checks, "source-only build context must expose unresolved coverage"

        empty_package = root / "empty-deployment"
        application_root = empty_package / "application"
        preferences_root = empty_package / "preferences"
        application_root.mkdir(parents=True)
        preferences_root.mkdir()
        deployment_base = root / "projects" / "base-deployment"
        deployment_candidate = root / "projects" / "candidate-deployment"
        copy_project(example, deployment_base)
        copy_project(example, deployment_candidate)
        set_friction(deployment_base, 0.075)
        set_friction(deployment_candidate, 0.120)
        deployment_json = report_dir / "empty-deployment.json"
        deployment_markdown = report_dir / "empty-deployment.md"
        deployment_env = complete_static_env.copy()
        deployment_env["VPX_SCRIPT_ROOTS"] = json.dumps({
            "application": str(application_root),
            "preferences": str(preferences_root),
        })
        deployment = subprocess.run(
            [
                str(server),
                "--table-review",
                "compare",
                "--base",
                str(deployment_base),
                "--candidate",
                str(deployment_candidate),
                "--vpxtool",
                str(vpxtool or root / "obsolete-vpxtool.exe"),
                "--target",
                target,
                "--profile-id",
                "generated-windows-7328",
                "--player-build",
                "7328",
                "--platform",
                "windows",
                "--scope",
                "setting:friction",
                "--context",
                "deployment",
                "--application-root",
                "application",
                "--preferences-root",
                "preferences",
                "--json",
                str(deployment_json),
                "--markdown",
                str(deployment_markdown),
            ],
            capture_output=True,
            text=True,
            env=deployment_env,
            timeout=300,
        )
        assert deployment_json.is_file(), deployment.stderr
        deployment_report = json.loads(deployment_json.read_bytes())
        assert deployment.returncode == deployment_report["exit_code"], deployment.stderr
        assert deployment_report["policy_outcome"] == "incomplete_evidence"
        assert not deployment_report["context"]["candidate_authorized"], (
            "empty search roots must not authorize a deployment"
        )
        assert any(
            item["id"] == "effective-script-search" and item["status"] == "missing"
            for item in deployment_report["context"]["mandatory_evidence"]
        )
        for identity in deployment_report["effective_scripts"]:
            roots = {item["role"]: item for item in identity["root_evidence"]}
            assert set(roots) == {"application", "preferences"}
            assert all(
                roots[role]["status"] == "observed_empty"
                and roots[role]["script_count"] == 0
                for role in ("application", "preferences")
            )

        candidate_receipt = json.loads(
            (candidate / "build" / "provenance.json").read_bytes()
        )
        table_script_name = Path(
            candidate_receipt["evidence"]["output_path"]
        ).stem + ".vbs"
        populated_package = root / "populated-deployment"
        populated_application = populated_package / "application"
        populated_preferences = populated_package / "preferences"
        populated_application.mkdir(parents=True)
        populated_preferences.mkdir()
        (populated_application / table_script_name).write_text(
            "' authorized generated fixture; never executed\r\n", encoding="utf-8"
        )
        (populated_preferences / "DifferentTable.vbs").write_text(
            "' authorized generated fixture; never executed\r\n", encoding="utf-8"
        )
        deployment_base = root / "projects" / "base-ready-deployment"
        deployment_candidate = root / "projects" / "candidate-ready-deployment"
        copy_project(example, deployment_base)
        copy_project(example, deployment_candidate)
        set_friction(deployment_base, 0.075)
        set_friction(deployment_candidate, 0.120)
        set_legacy_ball_mapping(deployment_base, False)
        set_legacy_ball_mapping(deployment_candidate, False)
        ready_json = report_dir / "ready-deployment.json"
        ready_markdown = report_dir / "ready-deployment.md"
        ready_deployment = subprocess.run(
            [
                str(server),
                "--table-review", "compare",
                "--base", str(deployment_base),
                "--candidate", str(deployment_candidate),
                "--target", target,
                "--profile-id", "generated-windows-7328",
                "--player-build", "7328",
                "--platform", "windows",
                "--scope", "setting:friction",
                "--context", "deployment",
                "--base-application-root", str(populated_application),
                "--base-preferences-root", str(populated_preferences),
                "--candidate-application-root", str(populated_application),
                "--candidate-preferences-root", str(populated_preferences),
                "--json", str(ready_json),
                "--markdown", str(ready_markdown),
            ],
            capture_output=True,
            text=True,
            env=complete_static_env,
            timeout=300,
        )
        assert ready_json.is_file(), ready_deployment.stderr
        ready_report = json.loads(ready_json.read_bytes())
        assert ready_deployment.returncode == ready_report["exit_code"], (
            ready_deployment.stderr
        )
        assert ready_report["policy_outcome"] == "review_ready"
        assert ready_report["context"]["candidate_authorized"]
        assert ready_report["context"]["package_profile_complete"]
        ready_summary = ready_markdown.read_text(encoding="utf-8")
        assert "Outcome: **review_ready**" in ready_summary
        assert "## Native settings" in ready_summary
        assert "| <code>friction</code> | <code>0.075</code> | <code>0.120</code> | +60% |" in ready_summary
        assert str(populated_package) not in ready_summary
        assert "authorized generated fixture; never executed" not in ready_summary
        mandatory = {
            item["id"]: item["status"]
            for item in ready_report["context"]["mandatory_evidence"]
        }
        assert mandatory["clean-build"] == "observed"
        assert mandatory["effective-script-search"] == "observed"
        assert mandatory["comparison-evidence"] == "observed"
        incomplete_checks = {
            check["check_id"]
            for check in ready_report["compatibility"]["checks"]
            if check["base_status"] != "complete"
            or check["candidate_status"] != "complete"
        }
        assert not incomplete_checks, incomplete_checks
        for identity in ready_report["effective_scripts"]:
            assert identity["origin"] == "tablename"
            assert identity["root_alias"] == "application"
            assert identity["selected_sha256"]
            assert identity["selected_bytes"] > 0
            assert all(
                evidence["status"] == "observed"
                for evidence in identity["root_evidence"]
            )

        release_json = report_dir / "unapproved-release.json"
        release_markdown = report_dir / "unapproved-release.md"
        release_base = root / "projects" / "base-unapproved-release"
        release_candidate = root / "projects" / "candidate-unapproved-release"
        copy_project(example, release_base)
        copy_project(example, release_candidate)
        set_friction(release_base, 0.075)
        set_friction(release_candidate, 0.120)
        set_legacy_ball_mapping(release_base, False)
        set_legacy_ball_mapping(release_candidate, False)
        unapproved_release = subprocess.run(
            [
                str(server),
                "--table-review", "compare",
                "--base", str(release_base),
                "--candidate", str(release_candidate),
                "--target", target,
                "--profile-id", "generated-windows-7328",
                "--player-build", "7328",
                "--platform", "windows",
                "--scope", "setting:friction",
                "--context", "release",
                "--base-application-root", str(populated_application),
                "--base-preferences-root", str(populated_preferences),
                "--candidate-application-root", str(populated_application),
                "--candidate-preferences-root", str(populated_preferences),
                "--json", str(release_json),
                "--markdown", str(release_markdown),
            ],
            capture_output=True,
            text=True,
            env=complete_static_env,
            timeout=300,
        )
        assert release_json.is_file(), unapproved_release.stderr
        release_report = json.loads(release_json.read_bytes())
        assert unapproved_release.returncode == release_report["exit_code"]
        assert release_report["policy_outcome"] == "incomplete_evidence"
        assert not release_report["context"]["candidate_authorized"]

        for project in (base, candidate):
            receipt = json.loads((project / "build" / "provenance.json").read_bytes())
            assert receipt["schema_version"] == 2
            assert receipt["producer"] == "vpx-mcp"
    print(
        "PASS: generated source/build/deployment/release reviews; complete deployment is "
        "review_ready; scripts were not executed and no upload was attempted"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--vpxtool", type=Path)
    parser.add_argument("--example", required=True, type=Path)
    args = parser.parse_args()
    server = args.server.resolve(strict=True)
    verify(server, args.vpxtool, args.example.resolve(strict=True))
