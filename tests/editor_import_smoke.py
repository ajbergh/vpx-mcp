"""End-to-end smoke test for P5 reviewed editor import (headless CLI and MCP)."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from smoke import Client, digest


def run_cli(server, args, env=None, expect_success=True):
    result = subprocess.run(
        [str(server), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=300,
        stdin=subprocess.DEVNULL,
    )
    if (result.returncode == 0) != expect_success:
        raise AssertionError(
            f"Unexpected CLI exit {result.returncode} for {args}:\n"
            f"STDOUT:\n{result.stdout}\nSTDERR:\n{result.stderr}"
        )
    return result


def make_fixture_clean(server, vpxtool, tables_dir, projects_dir, backup_dir):
    base_vpx = tables_dir / "BaseStart.vpx"
    subprocess.run([str(vpxtool), "new", str(base_vpx)], check=True, capture_output=True, timeout=120)
    stage = tables_dir.parent / "extract-init"
    subprocess.run([str(vpxtool), "extract", "-o", str(stage), str(base_vpx)],
                   check=True, capture_output=True, timeout=120)
    (stage / "version.txt").write_bytes(b"1072")
    gd = json.loads((stage / "gamedata.json").read_text(encoding="utf-8"))
    gd["friction"] = 0.075
    (stage / "gamedata.json").write_text(json.dumps(gd, indent=2) + "\n", encoding="utf-8")
    (stage / "script.vbs").write_text("Option Explicit\r\nSub GI_01_Hit():End Sub\r\n", encoding="utf-8")
    assembled = tables_dir / "Fixture.vpx"
    subprocess.run([str(vpxtool), "assemble", str(stage), str(assembled)],
                   check=True, capture_output=True, timeout=120)

    env = {
        **os.environ,
        "VPX_TABLES_ROOT": str(tables_dir),
        "VPX_OUTPUT_ROOT": str(backup_dir),
        "VPXTOOL_PATH": str(vpxtool),
        "VPX_ENABLE_MCP_WRITES": "1",
        "VPX_ENABLE_SOURCE_WRITES": "1",
        "VPX_TOOL_PROFILES": "author,inspect",
    }
    client = Client(str(server), env)
    try:
        assert "result" in client.request("initialize", {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "editor-import-fixture-builder", "version": "1"},
        })
        client.send({"method": "notifications/initialized"})

        def apply_steps(steps):
            fp = client.call("vpx_get_table_fingerprint", {"path": assembled.name})["sha256"]
            for step in steps:
                step["edit"]["expected_source_sha256"] = fp
            plan = client.call("vpx_plan_authoring_sequence", {
                "path": assembled.name,
                "edit": {"expected_source_sha256": fp, "steps": steps},
            })
            client.call("vpx_apply_source_edit", {
                "path": assembled.name,
                "request": {
                    "plan": plan,
                    "reviewed_plan_id": plan["plan_id"],
                    "confirm_source_write": True,
                },
            })

        apply_steps([{
            "kind": "item_append",
            "edit": {"expected_source_sha256": "", "kind": "light", "name": f"GI_{i:02d}", "x": 100.0 + i * 10.0, "y": 200.0},
        } for i in range(1, 17)])

        apply_steps(
            [{
                "kind": "item_append",
                "edit": {"expected_source_sha256": "", "kind": "light", "name": f"GI_{i:02d}", "x": 100.0 + i * 10.0, "y": 200.0},
            } for i in range(17, 25)]
            + [{
                "kind": "geometry_append",
                "edit": {
                    "expected_source_sha256": "",
                    "name": f"Flasher_{i:02d}",
                    "geometry": {
                        "kind": "flasher",
                        "points": [
                            {"x": 100.0 + i * 20.0, "y": 300.0},
                            {"x": 115.0 + i * 20.0, "y": 300.0},
                            {"x": 115.0 + i * 20.0, "y": 315.0},
                            {"x": 100.0 + i * 20.0, "y": 315.0},
                        ],
                        "height": 50.0,
                        "alpha": 100,
                        "visible": True,
                        "smooth": False,
                    },
                },
            } for i in range(1, 9)]
        )

        # Append FlipperLeft and an unrelated Timer to exercise unrelated preservation.
        apply_steps([
            {
                "kind": "item_append",
                "edit": {"expected_source_sha256": "", "kind": "flipper", "name": "FlipperLeft", "x": 300.0, "y": 1500.0},
            },
            {
                "kind": "item_append",
                "edit": {"expected_source_sha256": "", "kind": "timer", "name": "GameTimer", "x": 50.0, "y": 50.0},
            },
        ])
        summary = client.call("vpx_table_summary", {"path": assembled.name})
        flipper_strength = client.call("vpx_get_object_properties", {"path": assembled.name, "index": 32})["properties"]["physics"]["strength"]
        light_intensity = client.call("vpx_get_object_properties", {"path": assembled.name, "index": 0})["properties"]["rendering"]["intensity"]
        flasher_height = client.call("vpx_get_object_properties", {"path": assembled.name, "index": 24})["properties"]["geometry"]["height"]
        assert summary["stored_game_items"] == 34, summary
    finally:
        client.close()

    # Initialize and extract project cleanly via MCP.
    proj_env = {
        **os.environ,
        "VPX_TABLES_ROOT": str(tables_dir),
        "VPX_PROJECTS_ROOT": str(projects_dir),
        "VPXTOOL_PATH": str(vpxtool),
        "VPX_ENABLE_PROJECT_WRITES": "1",
        "VPX_TOOL_PROFILES": "project",
    }
    proj_client = Client(str(server), proj_env)
    try:
        assert "result" in proj_client.request("initialize", {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "editor-import-proj-init", "version": "1"},
        })
        proj_client.send({"method": "notifications/initialized"})
        proj_client.call("vpx_project_init", {
            "path": "LightingDemo",
            "name": "LightingDemo",
            "version": "1.0.0",
            "confirm": True,
        })
        proj_client.call("vpx_project_extract", {
            "project": "LightingDemo",
            "table": assembled.name,
        })
    finally:
        proj_client.close()
    return projects_dir / "LightingDemo", light_intensity, flasher_height, flipper_strength


def simulate_editor_save(server, vpxtool, editor_vpx, tables_dir, backup_dir, old_intensity, old_height, old_strength):
    """Simulate a lighting-only editor save with 24 GI + 8 Flasher + 2 accidental physics changes."""
    # Copy editor_vpx into tables_dir, edit via reviewed authoring sequences, copy saved result to saved.vpx.
    work_name = "EditorWork.vpx"
    work_path = tables_dir / work_name
    shutil.copyfile(editor_vpx, work_path)
    env = {
        **os.environ,
        "VPX_TABLES_ROOT": str(tables_dir),
        "VPX_OUTPUT_ROOT": str(backup_dir),
        "VPXTOOL_PATH": str(vpxtool),
        "VPX_ENABLE_MCP_WRITES": "1",
        "VPX_ENABLE_SOURCE_WRITES": "1",
        "VPX_TOOL_PROFILES": "author,inspect",
    }
    client = Client(str(server), env)
    try:
        assert "result" in client.request("initialize", {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "editor-save-simulator", "version": "1"},
        })
        client.send({"method": "notifications/initialized"})

        def apply_steps(steps):
            fp = client.call("vpx_get_table_fingerprint", {"path": work_name})["sha256"]
            for step in steps:
                step["edit"]["expected_source_sha256"] = fp
            plan = client.call("vpx_plan_authoring_sequence", {
                "path": work_name,
                "edit": {"expected_source_sha256": fp, "steps": steps},
            })
            client.call("vpx_apply_source_edit", {
                "path": work_name,
                "request": {
                    "plan": plan,
                    "reviewed_plan_id": plan["plan_id"],
                    "confirm_source_write": True,
                },
            })

        # 16 GI lights
        apply_steps([{
            "kind": "object_property",
            "edit": {
                "expected_source_sha256": "",
                "index": i,
                "expected_name": f"GI_{i + 1:02d}",
                "property": "light_intensity",
                "expected_value": old_intensity,
                "new_value": 4.5,
            },
        } for i in range(16)])

        # Remaining 8 GI lights + 8 flashers
        apply_steps(
            [{
                "kind": "object_property",
                "edit": {
                    "expected_source_sha256": "",
                    "index": i,
                    "expected_name": f"GI_{i + 1:02d}",
                    "property": "light_intensity",
                    "expected_value": old_intensity,
                    "new_value": 4.5,
                },
            } for i in range(16, 24)]
            + [{
                "kind": "object_property",
                "edit": {
                    "expected_source_sha256": "",
                    "index": 24 + i,
                    "expected_name": f"Flasher_{i + 1:02d}",
                    "property": "flasher_height",
                    "expected_value": old_height,
                    "new_value": 85.0,
                },
            } for i in range(8)]
        )

        # 2 unintended physics changes: table.friction + FlipperLeft.strength
        apply_steps([
            {
                "kind": "table_property",
                "edit": {
                    "expected_source_sha256": "",
                    "property": "friction",
                    "expected_value": 0.075,
                    "new_value": 0.120,
                },
            },
            {
                "kind": "object_property",
                "edit": {
                    "expected_source_sha256": "",
                    "index": 32,
                    "expected_name": "FlipperLeft",
                    "property": "flipper_strength",
                    "expected_value": old_strength,
                    "new_value": old_strength + 400.0,
                },
            },
        ])
    finally:
        client.close()
    shutil.copyfile(work_path, editor_vpx)
    return work_path


def verify(server, vpxtool):
    with tempfile.TemporaryDirectory(prefix="vpx-editor-import-smoke-") as directory:
        root = Path(directory)
        tables_dir = root / "tables"
        projects_dir = root / "projects"
        backup_dir = root / "backups"
        app_root = root / "app"
        prefs_root = root / "prefs"
        for d in (tables_dir, projects_dir, backup_dir, app_root / "scripts", prefs_root):
            d.mkdir(parents=True)

        project_dir, old_intensity, old_height, old_strength = make_fixture_clean(
            server, vpxtool, tables_dir, projects_dir, backup_dir
        )

        # 1) Headless CLI workflow (--editor-import)
        wc_dir = root / "cli-working-copy"
        reports_dir = root / "cli-reports"
        reports_dir.mkdir()
        wc_report_path = reports_dir / "wc.json"
        run_cli(server, [
            "--editor-import", "create-working-copy",
            "--project", str(project_dir),
            "--vpxtool", str(vpxtool),
            "--target", "10.9",
            "--working-copy", str(wc_dir),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--json", str(wc_report_path),
        ])
        wc_report = json.loads(wc_report_path.read_bytes())
        editor_vpx = Path(wc_report["editor_copy_file"])
        assert editor_vpx.is_file() and (wc_dir / "base.vpx").is_file()
        assert "Never launch VPX automatically" in wc_report["open_manually_instruction"]

        # Refuses overwriting existing working copy.
        run_cli(server, [
            "--editor-import", "create-working-copy",
            "--project", str(project_dir),
            "--vpxtool", str(vpxtool),
            "--target", "10.9",
            "--working-copy", str(wc_dir),
            "--json", str(reports_dir / "wc2.json"),
        ], expect_success=False)

        saved_in_tables = simulate_editor_save(
            server, vpxtool, editor_vpx, tables_dir, backup_dir,
            old_intensity, old_height, old_strength,
        )

        plan_path = reports_dir / "plan.json"
        run_cli(server, [
            "--editor-import", "plan-import",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--edited", str(saved_in_tables),
            "--scope", "subsystem:lighting",
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--json", str(plan_path),
        ])
        plan = json.loads(plan_path.read_bytes())
        assert len(plan["selected_candidates"]) == 32, len(plan["selected_candidates"])
        assert len(plan["proven_incidental_changes"]) == 2, len(plan["proven_incidental_changes"])
        assert plan["ready_for_export"] is True, plan["blockers"]

        # Unsupported selection must be rejected explicitly.
        run_cli(server, [
            "--editor-import", "export-changeset",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--edited", str(saved_in_tables),
            "--scope", "object:Flasher_01:rendering.alpha",
            "--description", "Unsupported alpha",
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--out", str(reports_dir / "bad-cs.json"),
        ], expect_success=False)

        cs_path = reports_dir / "changeset.json"
        run_cli(server, [
            "--editor-import", "export-changeset",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--edited", str(saved_in_tables),
            "--scope", "subsystem:lighting",
            "--description", "Approve 24 GI + 8 flasher lighting changes",
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--out", str(cs_path),
        ])
        changeset = json.loads(cs_path.read_bytes())
        assert len(changeset["operations"]) == 32

        # Apply requires VPX_ENABLE_WRITES=1.
        out_dir = root / "cli-output"
        out_dir.mkdir()
        cand_vpx = out_dir / "ReviewedCandidate.vpx"
        cand_src = out_dir / "ReviewedProject"
        no_write_env = {k: v for k, v in os.environ.items() if k != "VPX_ENABLE_WRITES"}
        run_cli(server, [
            "--editor-import", "apply",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--changeset", str(cs_path),
            "--expected-import-id", changeset["import_id"],
            "--confirm-apply",
            "--output-vpx", str(cand_vpx),
            "--state-dir", str(out_dir),
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--json", str(reports_dir / "apply-denied.json"),
        ], env=no_write_env, expect_success=False)

        write_env = {**no_write_env, "VPX_ENABLE_WRITES": "1"}
        apply_report_path = reports_dir / "apply.json"
        run_cli(server, [
            "--editor-import", "apply",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--changeset", str(cs_path),
            "--expected-import-id", changeset["import_id"],
            "--confirm-apply",
            "--output-vpx", str(cand_vpx),
            "--candidate-source", str(cand_src),
            "--vpxtool", str(vpxtool),
            "--state-dir", str(out_dir),
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--json", str(apply_report_path),
        ], env=write_env)
        apply_report = json.loads(apply_report_path.read_bytes())
        assert apply_report["operations_applied"] == 32
        assert apply_report["excluded_changes_preserved"] == 2
        assert cand_vpx.is_file() and (cand_src / "src" / "table" / "gamedata.json").is_file()

        # No-clobber / replay fails.
        run_cli(server, [
            "--editor-import", "apply",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--changeset", str(cs_path),
            "--expected-import-id", changeset["import_id"],
            "--confirm-apply",
            "--output-vpx", str(cand_vpx),
            "--state-dir", str(out_dir),
            "--json", str(reports_dir / "apply-replay.json"),
        ], env=write_env, expect_success=False)

        status_path = reports_dir / "status.json"
        run_cli(server, [
            "--editor-import", "status",
            "--state-dir", str(out_dir),
            "--transaction-id", apply_report["transaction_id"],
            "--json", str(status_path),
        ], env=no_write_env)
        status_report = json.loads(status_path.read_bytes())
        assert status_report["status"] == "published" and status_report["mac_verified"] is True

        verify_path = reports_dir / "verify.json"
        run_cli(server, [
            "--editor-import", "verify",
            "--project", str(project_dir),
            "--working-copy", str(wc_dir),
            "--changeset", str(cs_path),
            "--candidate-vpx", str(cand_vpx),
            "--candidate-source", str(cand_src),
            "--vpxtool", str(vpxtool),
            "--app-root", str(app_root),
            "--prefs-root", str(prefs_root),
            "--profile-id", "desktop-7328",
            "--player-build", "7328",
            "--platform", "windows",
            "--json", str(verify_path),
        ])
        verify_report = json.loads(verify_path.read_bytes())
        assert verify_report["status"] == "verified"
        assert verify_report["logical_state_matches_rebuild"] is True
        assert verify_report["source_rebuild_verified"] is True
        assert verify_report["unexpected_changes"] == []

        # Confirm candidate source kept friction=0.075 (no accidental physics leak).
        cand_gd = json.loads((cand_src / "src" / "table" / "gamedata.json").read_text(encoding="utf-8"))
        assert abs(cand_gd["friction"] - 0.075) < 1e-6, cand_gd["friction"]

        # 2) MCP stdio workflow (vpx_project_*)
        mcp_out = root / "mcp-output"
        mcp_out.mkdir()
        mcp_env = {
            **os.environ,
            "VPX_TABLES_ROOT": str(tables_dir),
            "VPX_PROJECTS_ROOT": str(projects_dir),
            "VPX_OUTPUT_ROOT": str(mcp_out),
            "VPXTOOL_PATH": str(vpxtool),
            "VPX_ENABLE_PROJECT_WRITES": "1",
            "VPX_ENABLE_WRITES": "1",
            "VPX_SCRIPT_ROOTS": json.dumps({"app": str(app_root), "prefs": str(prefs_root)}),
            "VPX_TOOL_PROFILES": "project",
        }
        profile = {
            "id": "desktop-7328",
            "player_build": 7328,
            "platform": "windows",
            "application_root": "app",
            "preferences_root": "prefs",
        }
        client = Client(str(server), mcp_env)
        try:
            assert "result" in client.request("initialize", {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "editor-import-mcp-smoke", "version": "1"},
            })
            client.send({"method": "notifications/initialized"})
            wc_mcp = client.call("vpx_project_create_working_copy", {
                "project": "LightingDemo",
                "destination": "wc-mcp",
                "profile": profile,
            })
            mcp_plan = client.call("vpx_project_plan_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "edited_table": saved_in_tables.name,
                "scope": [{"kind": "subsystem", "subsystem": "lighting"}],
                "profile": profile,
            })
            assert len(mcp_plan["selected_candidates"]) == 32
            assert len(mcp_plan["proven_incidental_changes"]) == 2

            mcp_sel = client.call("vpx_project_select_changes", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "edited_table": saved_in_tables.name,
                "scope": [{"kind": "subsystem", "subsystem": "lighting"}],
                "description": "MCP selective lighting approval",
                "profile": profile,
            })
            mcp_cs = client.call("vpx_project_export_changeset", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "edited_table": saved_in_tables.name,
                "scope": [{"kind": "subsystem", "subsystem": "lighting"}],
                "description": "MCP selective lighting approval",
                "profile": profile,
            })
            assert mcp_cs["import_id"] == mcp_sel["import_id"]

            # Wrong expected_import_id fails.
            client.call("vpx_project_apply_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "output_name": "ShouldFail.vpx",
                "changeset": mcp_cs,
                "expected_import_id": "0" * 64,
                "confirm_apply": True,
                "ttl_seconds": 300,
                "profile": profile,
            }, expect_error=True)

            applied = client.call("vpx_project_apply_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "output_name": "McpCandidate.vpx",
                "changeset": mcp_cs,
                "expected_import_id": mcp_cs["import_id"],
                "confirm_apply": True,
                "ttl_seconds": 300,
                "candidate_source_directory": "mcp-cand-src",
                "profile": profile,
            })
            assert applied["operations_applied"] == 32 and applied["mac_verified"] is True

            # No-clobber / replay fails.
            client.call("vpx_project_apply_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "output_name": "McpCandidate.vpx",
                "changeset": mcp_cs,
                "expected_import_id": mcp_cs["import_id"],
                "confirm_apply": True,
                "ttl_seconds": 300,
                "profile": profile,
            }, expect_error=True)

            verified = client.call("vpx_project_verify_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "candidate_path": "McpCandidate.vpx",
                "changeset": mcp_cs,
                "candidate_source_directory": "mcp-cand-src",
                "profile": profile,
            })
            assert verified["status"] == "verified" and verified["source_rebuild_verified"] is True

            rollback = client.call("vpx_project_reverse_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "candidate_path": "McpCandidate.vpx",
                "changeset": mcp_cs,
                "profile": profile,
            })
            assert len(rollback["operations"]) == 32

            # Sidecar shadowing on wc-mcp blocks subsequent import.
            sidecar = mcp_out / "wc-mcp" / "base.vbs"
            sidecar.write_bytes(b"' sidecar override\r\n")
            client.call("vpx_project_plan_import", {
                "project": "LightingDemo",
                "working_copy": "wc-mcp",
                "edited_table": saved_in_tables.name,
                "scope": [{"kind": "subsystem", "subsystem": "lighting"}],
                "profile": profile,
            }, expect_error=True)
        finally:
            client.close()

    print("PASS: P5 reviewed editor import (CLI + MCP: 24 GI + 8 flasher lighting, physics excluded, verified rebuild & negative controls)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--vpxtool", required=True, type=Path)
    args = parser.parse_args()
    verify(args.server.resolve(strict=True), args.vpxtool.resolve(strict=True))
