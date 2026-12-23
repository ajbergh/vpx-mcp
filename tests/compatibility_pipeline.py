"""Windows CI rehearsal with pinned public fixtures. No table repository code runs here."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from smoke import Client, digest


ROOT = Path(__file__).resolve().parents[1]
REVISIONS = {
    "base": "06347b7324430bd9b81e288359d40afb76abcb0f",
    "candidate": "37b20ecf81736ba455fe67ad38b0dfea15c7707c",
}


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", repo, *args], timeout=60, stdin=subprocess.DEVNULL
    ).decode().strip()


def check_tools(args):
    require(digest(args.server) == args.engine_sha256, "MCP executable changed")
    require(args.vpxtool.resolve() == args.server.resolve(), "VPXTool is not embedded")
    require(re.fullmatch("[0-9a-f]{40}", args.engine_revision)
            and args.engine_revision == git(ROOT, "rev-parse", "HEAD"), "Wrong engine revision")


def assemble(args, client, root, side, revision):
    # Use only reviewed generated example commits. Never take a workflow or a
    # build script from the table tree. Detached HEAD is part of the receipt.
    project = root / "projects" / side
    git(root, "clone", "--no-hardlinks", "--no-checkout", "--quiet", args.example, project)
    git(project, "-c", "core.autocrlf=false", "checkout", "--quiet", "--detach", revision)
    require(git(project, "rev-parse", "HEAD") == revision, "Wrong fixture revision")
    require(not (project / "build").exists(), "Expected an empty build destination")
    client.call("vpx_project_assemble", {"project": side})
    check = client.call("vpx_project_check", {"path": side})
    require(check["status"] == "passed" and check["build_state"] == "verified",
            "Project integrity gate failed")
    receipt = project / "build/provenance.json"
    evidence = json.loads(receipt.read_bytes())["evidence"]
    require(evidence["git_revision"] == revision, "Wrong receipt revision")
    tools = evidence["toolchain"]
    require(tools["vpx_mcp"]["sha256"] == args.engine_sha256
            and tools["vpxtool"]["sha256"] == digest(args.vpxtool), "Build producer changed")
    table = root / "tables" / side / "Example Table.vpx"
    table.parent.mkdir()
    shutil.copyfile(project / "build" / table.name, table)
    require(evidence["output"]["sha256"] == digest(table), "Deployment differs from receipt")
    return {
        "revision": revision,
        "receipt_sha256": digest(receipt),
        "manifest_sha256": evidence["manifest_sha256"],
        "inventory_sha256": evidence["source"]["sha256"],
        "vpx_sha256": digest(table),
        "embedded_sha256": digest(project / "src/table/script.vbs"),
        "layout": evidence["verification"]["native_vpx_format"],
    }


def rehearse(args, root):
    check_tools(args)
    tables, projects = root / "tables", root / "projects"
    tables.mkdir()
    projects.mkdir()
    env = {k: v for k, v in os.environ.items() if not k.startswith("VPX")}
    env.update(VPX_TABLES_ROOT=str(tables), VPX_PROJECTS_ROOT=str(projects),
               VPX_ENABLE_PROJECT_WRITES="1",
               VPX_TOOL_PROFILES="full")
    client = Client(str(args.server), env)
    try:
        reply = client.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                              "clientInfo": {"name": "compat-ci", "version": "1"}})
        require("result" in reply, "Initialization failed")
        client.send({"method": "notifications/initialized"})
        builds = {side: assemble(args, client, root, side, revision)
                  for side, revision in REVISIONS.items()}
        paths = {side: f"{side}/Example Table.vpx" for side in builds}
        semantic = client.call("vpx_compare_coverage", {
            "original": paths["base"], "modified": paths["candidate"]})
        for side, key in (("base", "original"), ("candidate", "modified")):
            require(semantic[key]["sha256"] == builds[side]["vpx_sha256"], "Wrong semantic input")
    finally:
        client.close()
    report = {
        "schema_version": 1, "engine_revision": args.engine_revision,
        "engine_sha256": args.engine_sha256, "vpxtool_sha256": digest(args.vpxtool),
        "builds": builds, "runtime_tested": False, "policy": "advisory",
        "semantic": {
            "outcome": semantic["outcome"],
            "areas": [{k: area[k] for k in ("area", "complete", "findings")}
                      for area in semantic["covered_areas"]],
            "uncovered": semantic["uncovered_areas"],
        },
    }
    analyze(args, tables, paths, report)
    check_tools(args)
    return report


PROFILE = {"id": "windows-7328", "platform": "windows", "player_build": 7328,
           "application_root": "app", "preferences_root": "preferences"}
MANDATORY = {"saved-values", "camera", "windows-com"}
SCRIPTS = {
    "base": b'SaveValue "fixture","value",1\r\nSet p = CreateObject("WScript.Shell")\r\n',
    "candidate": b'Table1.FieldOfView = 3\r\nSaveValue "fixture","value",2\r\n',
}


def cli(server, env, command, request):
    result = subprocess.run([server, "--" + command], input=json.dumps(request).encode(),
                            capture_output=True, env=env, timeout=150)
    require(result.returncode == 0 or
            (command == "analyze-compatibility" and result.returncode == 3),
            f"{command} failed with exit {result.returncode}")
    output = json.loads(result.stdout)
    require(output["schema_version"] == 1, "Unexpected compatibility schema")
    if command == "analyze-compatibility":
        require(output["complete"] == (result.returncode == 0), "Inconsistent coverage signal")
    return output


def compare(server, env, snapshots):
    return cli(server, env, "compare-compatibility-findings", snapshots)


def verify_delta(report, expected):
    for check, status in expected.items():
        actual = [row["status"] for row in report["findings"] if row["check_id"] == check]
        require(actual == [status], f"{check} expected {status}, received {actual}")


def scan(args, env, path, expected, deployment, allow_dynamic=False):
    request = {"schema_version": 1, "path": path, "profiles": [PROFILE], "limit": 40}
    result = cli(args.server, env, "analyze-compatibility", request)
    profile, = result["profiles"]
    scripts = profile["scripts"]
    snap = profile["snapshot"]
    sha = digest(Path(env["VPX_TABLES_ROOT"]) / path)
    require(scripts["coverage_complete"] and scripts["selected"]["identity"]["sha256"] == expected,
            "Incomplete or wrong effective script selection")
    require(scripts["table_fingerprint"]["sha256"] == sha and snap["source_sha256"] == sha,
            "Snapshot did not identify the deployed VPX")
    require(profile["next_offset"] is None, "Fixture evidence was truncated")
    deployment.update({
        "deployment_sha256": profile["deployment_sha256"],
        "playtests": [{"check_id": item["check_id"], "finding_id": item["finding_id"],
                       "plan": item["playtest"]} for item in profile["evidence"]],
        "vpx_sha256": sha,
        "embedded_sha256": scripts["embedded"]["sha256"],
        "effective_sha256": expected,
        "origin": scripts["selected"]["origin"],
        "search_policy_sha256": scripts["search_policy_sha256"],
        "inventory_sha256": scripts["inventory_sha256"],
    })
    context = snap["context"]
    require(context["player_build"] == PROFILE["player_build"]
            and context["profile_id"] == PROFILE["id"] and context["platform"] == PROFILE["platform"]
            and context["engine_sha256"] == args.engine_sha256
            and context["catalog_sha256"] == args.catalog_sha256, "Unexpected scan identity")
    coverage = {c["check_id"]: c["status"] for c in snap["checks"]}
    require(coverage.keys() == args.registered, "Detector inventory drift")
    for check in MANDATORY:
        status = "incomplete" if allow_dynamic and check == "windows-com" else "complete"
        require(coverage.get(check) == status, f"Expected {status} coverage for {check}")
    require("error" not in coverage.values(), "Unexpected detector failure")
    return snap


def analyze(args, tables, paths, report):
    catalog = json.loads(subprocess.check_output(
        [args.server, "--list-compatibility-rules"], timeout=60, stdin=subprocess.DEVNULL))
    files = ("compatibility-rules-v2.json", "compatibility-detectors-v1.json")
    args.catalog_sha256 = hashlib.sha256(b"".join((ROOT / "data" / f).read_bytes()
                                                for f in files)).hexdigest()
    require(catalog["catalog_sha256"] == args.catalog_sha256, "Engine embeds different rules")
    args.registered = {rule["id"] for rule in catalog["rules"]}
    args.deltas = {rule["id"] for rule in catalog["rules"] if rule.get("previous")}
    require(MANDATORY <= args.registered, "Missing mandatory detectors")
    env = {k: v for k, v in os.environ.items() if not k.startswith("VPX")}
    roots = {name: str(tables.parent / name) for name in ("app", "preferences")}
    (tables.parent / "app/scripts").mkdir(parents=True)
    (tables.parent / "preferences").mkdir()
    env.update(VPX_TABLES_ROOT=str(tables), VPX_SCRIPT_ROOTS=json.dumps(roots))

    deployments = report["deployments"] = {}

    def scan_pair(label):
        snapshots = {}
        deployments[label] = {}
        for side, path in paths.items():
            table = tables / path
            sidecar = table.with_suffix(".vbs")
            build = report["builds"][side]
            expected = digest(sidecar) if sidecar.exists() else build["embedded_sha256"]
            deployment = deployments[label][side] = {}
            snapshots[side] = scan(args, env, path, expected, deployment)
            require(deployment["embedded_sha256"] == build["embedded_sha256"]
                    and deployment["origin"] == ("table_name" if sidecar.exists() else "embedded"),
                    "Incorrect script origin or embedded identity")
            require(digest(table) == build["vpx_sha256"], "Changed input table")
            if sidecar.exists():
                require(digest(sidecar) == expected, "Changed script")
        return snapshots

    # The pinned commits differ only in documentation. Report this comparison
    # separately from the controlled deployment changes that follow.
    clean = scan_pair("clean")
    report["clean"] = compare(args.server, env, clean)
    require(report["clean"]["counts"]["new"] == report["clean"]["counts"]["resolved"] == 0,
            "Unchanged project introduced or resolved findings")
    for side, path in paths.items():
        sidecar = (tables / path).with_suffix(".vbs")
        sidecar.write_bytes(SCRIPTS[side])
    changed = scan_pair("overlay")
    report["overlay"] = compare(args.server, env, changed)
    verify_delta(report["overlay"], {"camera": "new", "saved-values": "existing",
                                     "windows-com": "resolved"})
    ambiguous = (tables / paths["candidate"]).with_suffix(".vbs")
    ambiguous.write_bytes(b"Set p = CreateObject(dynamicClass)\r\n")
    deployments["dynamic"] = {"base": deployments["overlay"]["base"], "candidate": {}}
    lost = scan(args, env, paths["candidate"], digest(ambiguous),
                deployments["dynamic"]["candidate"], allow_dynamic=True)
    report["dynamic"] = compare(args.server, env, {"base": changed["base"], "candidate": lost})
    verify_delta(report["dynamic"], {"windows-com": "unassessed"})
    generated_1080(args, tables, env, report)


def generated_1080(args, tables, env, report):
    deployments = report["deployments"]
    source = tables.parent / "generated"
    shutil.copytree(tables.parent / "projects/candidate/src/table", source)
    (source / "version.txt").write_bytes(b"1080")
    modern = tables / "Modern.vpx"
    subprocess.run([args.vpxtool, "assemble", source, modern], check=True, capture_output=True,
                   timeout=120)
    # Use a folder fallback, then a same-name override with a computed DIP
    # mask. Compare IDs, never publish the reference tool's paths or payload.
    folder = tables / f"{tables.name}.vbs"
    folder.write_bytes(SCRIPTS["base"] + SCRIPTS["candidate"] + b"\r\n".join([
        b'Set d = New cvpmDips',
        b'd.AddChk 1,2,3,Array("test",1)',
        b'If TypeName(x) = "Primitive" Then x = 1',
        b'Set r = Controller.Games("fixture").Roms',
        b'Set f = CreateObject("PinUpPlayer.PinDisplay")',
        b's = GetTextFile("nudgeplugin_blurnoaccel.vbs")',
        b'If keyShowDips Then x = 2',
        b'F.VideoCapWidth = 320',
        b'FlipperTricks x',
        b'',
    ]))
    cases = {
        "folder": (folder, MANDATORY | {"dip-overwrite", "element-typename", "pinmame-roms",
                   "pinup", "nudge-include", "key-conflict", "videocap", "script-tuning",
                   "folder-script"}),
        "override": (modern.with_suffix(".vbs"), {"dip-review"}),
    }
    report["generated_1080"] = {}
    if args.reference:
        report["reference_sha256"] = digest(args.reference)
    for label, (sidecar, expected) in cases.items():
        if label == "override":
            sidecar.write_bytes(b'Set d = New cvpmDips\r\nd.AddChk 1,2,3,Array("test",mask)\r\n')
        deployments[label] = {}
        script = digest(sidecar)
        snap = scan(args, env, modern.name, script, deployments[label])
        report["generated_1080"][label] = snap
        actual = {f["check_id"] for f in snap["findings"]}
        deltas = actual & args.deltas
        require(expected == deltas, f"Unexpected {label} deltas: {sorted(expected ^ deltas)}")
        if args.reference:
            reference = json.loads(subprocess.check_output(
                [args.reference, "scan", "-deep", "-audio", "-verify", modern], timeout=120
            ))["tables"][0]
            require(reference["script_sha256"] == script, "Reference selected a different script")
            ids = set(reference["version_delta"])
            require(ids == expected, f"Unexpected reference version deltas {ids ^ expected}")
            report.setdefault("reference_delta_ids", {})[label] = sorted(ids)
            print("PASS: matching 1080 reference deltas", sorted(ids))


def summarize(report, output):
    lines = ["## Static compatibility rehearsal (Windows build 7328)",
             "Generated examples only. Findings are advisory. Gameplay remains untested.", ""]
    for side, build in report["builds"].items():
        lines.append(f"* {side} revision `{build['revision']}`, VPX `{build['vpx_sha256']}`")
    lines.extend(["", "| Comparison | New | Existing | Resolved | Unassessed | Coverage gaps* |",
                  "|---|---:|---:|---:|---:|---:|"])
    for key in ("clean", "overlay", "dynamic"):
        diff = report[key]
        gaps = sum(c["base_status"] != "complete" or c["candidate_status"] != "complete"
                   for c in diff["checks"])
        counts = " | ".join(str(diff["counts"][k]) for k in
                            ("new", "existing", "resolved", "unassessed"))
        lines.append(f"| {key} | {counts} | {gaps} / {len(diff['checks'])} |")
    lines.extend(["", "*Gaps count checks without complete coverage on both sides.",
                  "Overlay and dynamic rows use synthetic sidecars. Only the clean row uses the "
                  "unmodified builds alone. Check camera framing and saved settings manually. "
                  "Dynamic COM selection needs separate dependency review.",
                  f"Evidence SHA-256 `{digest(output)}`"])
    summary = "\n".join(lines) + "\n"
    print(summary)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as stream:
            stream.write(summary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=lambda path: Path(path).resolve(strict=True), required=True)
    parser.add_argument("--vpxtool", type=lambda path: Path(path).resolve(strict=True))
    parser.add_argument("--example", type=lambda path: Path(path).resolve(strict=True), required=True)
    parser.add_argument("--engine-sha256", required=True)
    parser.add_argument("--engine-revision", required=True)
    parser.add_argument("--reference", type=Path, help="Optional trusted VPXCompat reference executable")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    args.vpxtool = args.vpxtool or args.server
    with tempfile.TemporaryDirectory(prefix="compat-ci-") as tmp:
        report = rehearse(args, Path(tmp))
    with args.report.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2, sort_keys=True)
    summarize(report, args.report)
    print("PASS: verified example revisions, static analysis and compatibility comparison")


if __name__ == "__main__":
    main()
