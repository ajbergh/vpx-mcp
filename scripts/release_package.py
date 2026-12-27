"""Create, verify and inventory native release archives using only Python stdlib."""
import argparse
import hashlib
import json
import pathlib
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile

try:
    from scripts import vpxtool_provenance
except ModuleNotFoundError:  # Direct invocation from scripts/
    import vpxtool_provenance

ROOT = pathlib.Path(__file__).resolve().parents[1]
TARGETS = {
    "x86_64-pc-windows-msvc": ("windows-x64", "vpx-mcp.exe", ".zip"),
    "x86_64-unknown-linux-gnu": ("linux-x64", "vpx-mcp", ".tar.gz"),
    "aarch64-apple-darwin": ("macos-arm64", "vpx-mcp", ".tar.gz"),
    "x86_64-apple-darwin": ("macos-x64", "vpx-mcp", ".tar.gz"),
}
# Documentation named by --help or required for offline use of the packaged binary.
REQUIRED_DOCS = ("CLI_REFERENCE.md", "CAPABILITIES.md", "TROUBLESHOOTING.md")


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def metadata(target):
    return json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1",
         "--filter-platform", target], cwd=ROOT))


def sbom(meta, target, revision):
    """CycloneDX inventory of the resolved Cargo graph (including build/test deps)."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    if root not in packages:
        raise ValueError("Cannot identify root package")
    reachable = set()
    pending = [root]
    while pending:
        current = pending.pop()
        if current in reachable:
            continue
        reachable.add(current)
        pending.extend(nodes[current]["dependencies"])
    def component(id_, kind):
        p = packages[id_]
        item = {"type": kind, "bom-ref": id_, "name": p["name"],
                "version": p["version"]}
        if (p.get("source") or "").startswith("registry+"):
            item["purl"] = f"pkg:cargo/{p['name']}@{p['version']}"
        if p.get("license"):
            item["licenses"] = [{"expression": p["license"]}]
        return item
    return {
        "bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
        "metadata": {"component": component(root, "application"),
                     "properties": [{"name": "vpx-mcp:target", "value": target},
                                    {"name": "vpx-mcp:revision", "value": revision},
                                    {"name": "vpx-mcp:scope", "value": "resolved Cargo graph, including build/test dependencies"}]},
        "components": [component(i, "library") for i in sorted(reachable - {root})],
        "dependencies": [{"ref": i, "dependsOn": sorted(nodes[i]["dependencies"])}
                         for i in sorted(reachable)],
    }


def package(target, version, revision, binary, notices, out, extracted):
    if not re.fullmatch(r"0\.\d+\.\d+-beta\.[1-9]\d*", version):
        raise ValueError("Expected explicit beta version")
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Expected exact Git commit")
    label, exe, ext = TARGETS[target]
    binary, notices, out, extracted = map(pathlib.Path, (binary, notices, out, extracted))
    if binary.name != exe or not binary.is_file() or not notices.is_file() or notices.stat().st_size == 0:
        raise ValueError("Missing release binary or third-party license report")
    meta = metadata(target)
    root = next(p for p in meta["packages"] if p["id"] == meta["resolve"]["root"])
    if root["version"] != version:
        raise ValueError("Cargo version mismatch")
    upstream_pin_file = ROOT / "scripts" / "vpxtool-pin.json"
    upstream_pin = json.loads(upstream_pin_file.read_bytes())
    embedded_source = vpxtool_provenance.pinned_source_identity(ROOT, revision)
    if embedded_source is None:
        raise ValueError("The release revision does not contain embedded VPXTool")
    out.mkdir(parents=True, exist_ok=True)
    name = f"vpx-mcp-{version}-{label}"
    archive = out / (name + ext)
    if archive.exists() or extracted.exists():
        raise FileExistsError("Refusing to overwrite release outputs")
    with tempfile.TemporaryDirectory() as d:
        stage = pathlib.Path(d) / name
        stage.mkdir()
        shutil.copy2(binary, stage / exe)
        (stage / exe).chmod(0o755)
        vpxtool = vpxtool_provenance.verify_embedded(stage / exe, embedded_source, upstream_pin)
        for doc in ("LICENSE", "README.md", "SECURITY.md", "CHANGELOG.md"):
            shutil.copy2(ROOT / doc, stage / doc)
        shutil.copytree(ROOT / "docs", stage / "docs",
                        ignore=shutil.ignore_patterns("history"))
        for doc in REQUIRED_DOCS:
            if not (stage / "docs" / doc).is_file():
                raise ValueError(f"Release package is missing docs/{doc}")
        shutil.copytree(ROOT / "examples", stage / "examples",
                        ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        (stage / "scripts").mkdir()
        shutil.copy2(ROOT / "scripts" / "preview_setup.py", stage / "scripts" / "preview_setup.py")
        shutil.copy2(upstream_pin_file, stage / "scripts" / "vpxtool-pin.json")
        vendor = vpxtool_provenance.VENDOR_PATH
        (stage / vendor).mkdir(parents=True)
        for notice in ("LICENSE", "UPSTREAM.json", "UPSTREAM.md"):
            shutil.copy2(ROOT / vendor / notice, stage / vendor / notice)
        shutil.copy2(notices, stage / "THIRD_PARTY_LICENSES.html")
        (stage / "SBOM.cdx.json").write_text(json.dumps(sbom(meta, target, revision), indent=2) + "\n", encoding="utf-8")
        (stage / "BUILD.json").write_text(json.dumps({
            "version": version, "revision": revision, "target": target,
            "binary_sha256": sha(stage / exe),
            "vpxtool_bundled": True,
            "vpxtool_version": vpxtool["version"],
            "vpxtool_upstream_repository": vpxtool["upstream_repository"],
            "vpxtool_upstream_revision": vpxtool["upstream_revision"],
            "vpxtool_source_sha256": vpxtool["source_sha256"],
        }, indent=2) + "\n", encoding="utf-8")
        expected = {p.relative_to(stage).as_posix(): sha(p)
                    for p in stage.rglob("*") if p.is_file()}
        if ext == ".zip":
            with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as z:
                for path in sorted(stage.rglob("*")):
                    if path.is_file():
                        z.write(path, path.relative_to(stage).as_posix())
            with zipfile.ZipFile(archive) as z:
                if set(z.namelist()) != set(expected):
                    raise ValueError("ZIP member mismatch")
                z.extractall(extracted)
        else:
            with tarfile.open(archive, "x:gz") as t:
                for path in sorted(stage.rglob("*")):
                    if path.is_file():
                        t.add(path, arcname=path.relative_to(stage).as_posix(), recursive=False)
            with tarfile.open(archive) as t:
                if {m.name for m in t.getmembers()} != set(expected) or not all(m.isfile() for m in t.getmembers()):
                    raise ValueError("Tar member mismatch")
                t.extractall(extracted, filter="data")
        actual = {p.relative_to(extracted).as_posix(): sha(p)
                  for p in extracted.rglob("*") if p.is_file()}
        if expected != actual:
            raise ValueError("Archive extraction changed packaged files")
    reported = subprocess.check_output([str((extracted / exe).resolve()), "--version"], text=True).strip()
    if reported != f"vpx-mcp {version}":
        raise ValueError(f"Packaged executable version mismatch: {reported}")
    (out / (archive.name + ".sha256")).write_text(f"{sha(archive)}  {archive.name}\n", encoding="ascii")
    print(archive)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--target", choices=TARGETS, required=True)
    p.add_argument("--version", required=True)
    p.add_argument("--revision", required=True)
    p.add_argument("--binary", required=True)
    p.add_argument("--notices", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--extracted", required=True)
    args = p.parse_args()
    package(**vars(args))


if __name__ == "__main__":
    main()
