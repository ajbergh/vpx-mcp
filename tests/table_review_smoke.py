"""Headless review smoke using generated project source and pinned VPXTool."""

import argparse
import json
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
        for project in (base, candidate):
            receipt = json.loads((project / "build" / "provenance.json").read_bytes())
            assert receipt["schema_version"] == 2
            assert receipt["producer"] == "vpx-mcp"
    print("PASS: headless review verifies separate build identities and reports friction +60%")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--vpxtool", type=Path)
    parser.add_argument("--example", required=True, type=Path)
    args = parser.parse_args()
    server = args.server.resolve(strict=True)
    verify(server, args.vpxtool, args.example.resolve(strict=True))
