"""Validate the starter project's manifest and root-relative directory layout."""
import pathlib
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "vpx-project.toml"
PINNED_VPXTOOL = "0.40.6"


def safe_relative(value, label):
    if not isinstance(value, str) or not value:
        raise ValueError(f"{label} must be a non-empty relative path")
    path = pathlib.PurePath(value)
    if path.is_absolute() or path.drive or any(part in {"", ".", ".."} for part in path.parts):
        raise ValueError(f"{label} must not be absolute or traverse its project root")
    return path


def load_manifest():
    manifest = tomllib.loads(MANIFEST.read_text(encoding="utf-8"))
    project = manifest["project"]
    source = manifest["source"]
    build = manifest["build"]
    toolchain = manifest["toolchain"]
    safety = manifest["safety"]
    if project["schema_version"] != 1:
        raise ValueError("Only manifest schema version 1 is supported")
    if source["format"] != "vpxtool":
        raise ValueError("source.format must be vpxtool")
    if toolchain["vpxtool"] != PINNED_VPXTOOL:
        raise ValueError(f"VPXTool must be pinned to {PINNED_VPXTOOL}")
    if safety["allow_source_overwrite"] is not False or safety["require_backup"] is not True:
        raise ValueError("Manifest safety settings must preserve host write safeguards")

    source_dir = safe_relative(source["directory"], "source.directory")
    build_dir = safe_relative(build["directory"], "build.directory")
    filename = build["filename"]
    if not isinstance(filename, str) or not filename.lower().endswith(".vpx"):
        raise ValueError("build.filename must be a .vpx filename")
    if pathlib.PurePath(filename).name != filename or filename in {".", ".."}:
        raise ValueError("build.filename must be a single filename")
    if source_dir == build_dir or source_dir in build_dir.parents or build_dir in source_dir.parents:
        raise ValueError("Source and build directories must be disjoint")
    source_path = ROOT.joinpath(*source_dir.parts)
    build_path = ROOT.joinpath(*build_dir.parts)
    for candidate in (source_path, build_path):
        current = ROOT
        for part in candidate.relative_to(ROOT).parts:
            current = current / part
            if current.is_symlink():
                raise ValueError("Project paths must not traverse symlinks")
            if current.exists() and not current.is_dir():
                raise ValueError("Project paths must be directories")
    return manifest, source_path, build_path / filename


if __name__ == "__main__":
    load_manifest()
    print("Manifest and project paths are valid.")
