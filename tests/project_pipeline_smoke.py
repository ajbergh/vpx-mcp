"""Clean generated project rehearsal against companion checkouts."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from smoke import Client, digest


def copy_fixture(checkout, destination, include_source):
    destination.mkdir()
    shutil.copyfile(checkout / "vpx-project.toml", destination / "vpx-project.toml")
    shutil.copytree(checkout / "scripts", destination / "scripts",
                    ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    if include_source:
        shutil.copytree(checkout / "src" / "table", destination / "src" / "table")


def run_pipeline(project, action, *arguments, expect_success=True):
    result = subprocess.run(
        [sys.executable, project / "scripts" / "pipeline.py", action, *arguments],
        cwd=project, capture_output=True, text=True, encoding="utf-8", timeout=900,
        stdin=subprocess.DEVNULL,
    )
    if (result.returncode == 0) != expect_success:
        raise AssertionError(f"Unexpected pipeline result for {action}: {result.stdout}{result.stderr}")
    return result.stdout


def verify(server, vpxtool, template, example):
    with tempfile.TemporaryDirectory(prefix="vpx-companion-smoke-") as directory:
        root = Path(directory)
        tables = root / "tables"
        projects = root / "projects"
        tables.mkdir()
        projects.mkdir()
        template_copy = projects / "Starter"
        example_copy = projects / "Generated"
        copy_fixture(template, template_copy, include_source=False)
        copy_fixture(example, example_copy, include_source=True)
        legacy = {
            project for project in (template_copy, example_copy)
            if not (project / "scripts" / "trusted-pipeline.json").is_file()
        }
        if legacy and vpxtool.resolve() == server.resolve():
            tool_dir = root / "tools"
            tool_dir.mkdir()
            vpxtool = tool_dir / ("vpxtool.exe" if os.name == "nt" else "vpxtool")
            shutil.copy2(server, vpxtool)
        template_tool_args = ("--vpxtool", vpxtool) if template_copy in legacy else ()

        run_pipeline(template_copy, "validate")
        assert not (template_copy / "src" / "table").exists()
        original = tables / "Baseline.vpx"
        subprocess.run([vpxtool, "new", original], check=True, capture_output=True, timeout=120)
        original_sha256 = digest(original)
        run_pipeline(template_copy, "extract", *template_tool_args, "--table", original)
        run_pipeline(template_copy, "extract", *template_tool_args, "--table", original,
                     expect_success=False)

        env = {**os.environ, "VPX_TABLES_ROOT": str(tables), "VPX_PROJECTS_ROOT": str(projects),
               "VPX_ENABLE_PROJECT_WRITES": "1",
               "VPX_TOOL_PROFILES": "project"}
        for key in ("VPX_ASSETS_ROOT", "VPX_OUTPUT_ROOT"):
            env.pop(key, None)
        client = Client(str(server), env)
        try:
            assert "result" in client.request("initialize", {"protocolVersion": "2025-11-25",
                "capabilities": {}, "clientInfo": {"name": "companion-pipeline-smoke", "version": "1"}})
            client.send({"method": "notifications/initialized"})
            server_sha256 = digest(server)
            for project in (template_copy, example_copy):
                run_pipeline(project, "validate")
                tool_args = ("--vpxtool", vpxtool) if project in legacy else ()
                run_pipeline(project, "build", *tool_args)
                run_pipeline(project, "check")
                source = project / "src" / "table" / "gamedata.json"
                source_bytes = source.read_bytes()
                source.write_bytes(source_bytes + b" ")
                run_pipeline(project, "check", expect_success=False)
                source.write_bytes(source_bytes)
                args = {"path": project.name}
                check = client.call("vpx_project_check", args)
                if project in legacy:
                    assert check["build_state"] == "unknown_provenance" and check["status"] == "failed", check
                else:
                    receipt = json.loads((project / "build" / "provenance.json").read_bytes())
                    assert receipt["schema_version"] == 2 and receipt["producer"] == "vpx-mcp", receipt
                    toolchain = receipt["evidence"]["toolchain"]
                    if {toolchain[name]["sha256"] for name in ("vpx_mcp", "vpxtool")} == {server_sha256}:
                        assert check["build_state"] == "verified" and check["status"] == "passed", check
                    else:
                        assert check["build_state"] == "stale_build" and check["status"] == "failed", check
                        assert "toolchain_changed" in check["provenance"]["issues"], check
                (project / "build").rename(project / "python-build")
                client.call("vpx_project_assemble", {"project": project.name})
                current = client.call("vpx_project_check", args)
                assert current["status"] == "passed" and current["build_state"] == "verified", current
                source.write_bytes(b"{invalid")
                invalid = client.call("vpx_project_check", args)
                assert invalid["build_state"] == "invalid_source" and invalid["status"] == "failed", invalid
                source.write_bytes(source_bytes)
                assert client.call("vpx_project_check", args)["status"] == "passed"
        finally:
            client.close()
        assert digest(original) == original_sha256
    print("PASS: template and example builds, companion receipt checks, and source drift")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--vpxtool", type=Path)
    parser.add_argument("--template", required=True, type=Path)
    parser.add_argument("--example", required=True, type=Path)
    args = parser.parse_args()
    server = args.server.resolve(strict=True)
    verify(server, (args.vpxtool or server).resolve(strict=True), args.template.resolve(strict=True),
           args.example.resolve(strict=True))
