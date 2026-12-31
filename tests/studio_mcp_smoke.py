"""Read-only MCP smoke cases for the Studio workspace tool.

The caller owns a connected ``tests.smoke.Client`` and a disposable configured
VPX_PROJECTS_ROOT. The practice fixture is copied below that root so every
request exercises the same root confinement as ordinary project tools.
"""

import json
import pathlib
import shutil


def check_studio_mcp(client, projects_root, fixture_root):
    projects_root = pathlib.Path(projects_root).resolve()
    project = projects_root / "StudioPractice"
    if project.exists():
        shutil.rmtree(project)
    shutil.copytree(fixture_root, project)

    status = client.call("vpx_project_studio", {"path": "StudioPractice"})
    assert status["view"] == "status" and status["revision"], status
    assert status["status"] in {"ready", "incomplete"}, status

    first = client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "snapshot", "offset": 0, "limit": 2,
    })
    assert first["view"] == "snapshot" and first["total"] >= 2, first
    assert len(first["inputs"]) == 2 and first["next_offset"] == 2, first
    assert all(set(row) >= {"key", "sha256"} for row in first["inputs"]), first
    second = client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "snapshot", "offset": first["next_offset"], "limit": 100,
    })
    assert second["view"] == "snapshot" and second["revision"] == first["revision"], second
    assert len(first["inputs"]) + len(second["inputs"]) == first["total"], second

    tasks = client.call("vpx_project_studio", {"path": "StudioPractice", "view": "tasks"})
    assert tasks["view"] == "tasks" and tasks["tasks"] == [], tasks

    input_rows = first["inputs"] + second["inputs"]
    digests = {row["key"]: row["sha256"] for row in input_rows}
    component = json.loads((project / "components" / "inserts.json").read_text(encoding="utf-8"))
    revision = status["revision"]
    proposal = {
        "schema_version": 1,
        "task_id": "inserts",
        "attempt": 1,
        "owner": "inserts",
        "base_revision": revision,
        "read_dependencies": {
            "layout": digests["layout"],
            "asset:playfield": digests["asset:playfield"],
            "component:inserts": digests["component:inserts"],
        },
        "owned_ids": component["owns"],
        "changes": component["devices"],
        "asset_digests": {"playfield": digests["asset:playfield"]},
        "checks": ["read-only protocol fixture proposal"],
        "assumptions": [],
    }
    proposal_path = project / "proposal-smoke.json"
    proposal_path.write_text(json.dumps(proposal), encoding="utf-8")
    oversized_path = project / "proposal-oversized.json"
    oversized_path.write_text("{" + " " * 70000 + "}", encoding="utf-8")
    before = sorted(str(path.relative_to(project)) for path in project.rglob("*"))
    validated = client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "validate_proposal", "proposal_file": proposal_path.name,
    })
    assert validated["view"] == "validate_proposal" and validated["valid"] is True, validated

    outside = projects_root.parent / "StudioOutside"
    client.call("vpx_project_studio", {"path": "../StudioOutside"}, expect_error=True)
    client.call("vpx_project_studio", {"path": "StudioPractice", "view": "claim"}, expect_error=True)

    stale = dict(proposal)
    stale["read_dependencies"] = dict(proposal["read_dependencies"])
    stale["read_dependencies"]["layout"] = "0" * 64
    proposal_path.write_text(json.dumps(stale), encoding="utf-8")
    client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "validate_proposal", "proposal_file": proposal_path.name,
    }, expect_error=True)

    proposal_path.write_text("{}", encoding="utf-8")
    too_large = client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "snapshot", "offset": 0, "limit": 1000000,
    }, expect_error=True)
    assert too_large is None
    client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "validate_proposal", "proposal_file": "../outside.json",
    }, expect_error=True)
    client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "validate_proposal",
        "proposal_file": oversized_path.name,
    }, expect_error=True)

    after = sorted(str(path.relative_to(project)) for path in project.rglob("*"))
    assert after == before, after
    assert not (project / "runs").exists(), "read-only tool created run state"
    assert not outside.exists(), "outside-root probe created a path"
    client.call("vpx_project_studio", {
        "path": "StudioPractice", "view": "validate_proposal", "proposal_file": proposal_path.name,
    }, expect_error=True)

    print("PASS: Studio MCP read-only status, paging, proposal validation and root confinement")
