"""Assemble and verify a new table candidate using vpx-mcp's embedded VPXTool."""
import argparse
import json
import pathlib
import re
import subprocess
import sys

from validate_manifest import load_manifest


def run(command, timeout):
    try:
        result = subprocess.run(
            command, capture_output=True, text=True, encoding="utf-8",
            timeout=timeout, check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise ValueError("VPXTool command could not complete") from exc
    if result.returncode:
        raise ValueError("VPXTool command failed; inspect local diagnostics")
    return result.stdout.strip()


def build(server):
    manifest, source, output = load_manifest()
    if not source.is_dir():
        raise ValueError("Extract a table into the source directory before building")
    tool = pathlib.Path(server).expanduser()
    if not tool.is_absolute() or not tool.is_file():
        raise ValueError("--server must be an absolute path to the vpx-mcp executable")
    version = run([str(tool), "--internal-vpxtool", "--version"], 30)
    expected = manifest["toolchain"]["vpxtool"]
    if not re.search(rf"(?<![0-9])v?{re.escape(expected)}(?![0-9])", version):
        raise ValueError(f"Embedded VPXTool version does not match the manifest pin {expected}")
    if output.exists():
        raise FileExistsError("Refusing to overwrite an existing build output")
    output.parent.mkdir(parents=True, exist_ok=True)
    run([str(tool), "assemble", str(source), str(output)], 120)
    try:
        reports = json.loads(run([str(tool), "verify", "--json", str(output)], 120))
    except json.JSONDecodeError as exc:
        raise ValueError("VPXTool did not return a verification report") from exc
    if (
        not isinstance(reports, list)
        or len(reports) != 1
        or not isinstance(reports[0], dict)
        or reports[0].get("valid") is not True
    ):
        raise ValueError("VPXTool did not verify the candidate")
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, help="Absolute path to vpx-mcp")
    args = parser.parse_args()
    try:
        output = build(args.server)
    except (OSError, ValueError) as exc:
        print(f"Build failed: {exc}", file=sys.stderr)
        return 1
    print(f"Verified candidate: {output.relative_to(pathlib.Path(__file__).resolve().parents[1])}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
