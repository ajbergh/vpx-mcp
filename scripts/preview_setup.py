"""Preview VPX MCP configuration for Codex CLI or VS Code without writing files."""
import argparse
import json
import os
import pathlib
import subprocess
import sys
import tomllib


def existing_path(value, label, directory=False):
    path = pathlib.Path(value).expanduser()
    if not path.is_absolute():
        raise ValueError(f"{label} must be an absolute path")
    path = path.resolve(strict=True)
    if directory and not path.is_dir():
        raise ValueError(f"{label} must point to a directory")
    if not directory and not path.is_file():
        raise ValueError(f"{label} must point to a file")
    if not directory and os.name == "nt" and path.suffix.lower() != ".exe":
        raise ValueError(f"{label} must point to a native .exe")
    return path


def inspect_existing_config(client, config):
    if config is None:
        return "not supplied"
    path = pathlib.Path(config).expanduser()
    if not path.is_absolute() or not path.is_file():
        raise ValueError("config must be an absolute path to an existing file")
    raw = path.read_bytes()
    if client == "codex":
        value = tomllib.loads(raw.decode("utf-8"))
        servers = value.get("mcp_servers", {})
    else:
        value = json.loads(raw)
        servers = value.get("servers", {})
    if not isinstance(value, dict) or not isinstance(servers, dict):
        raise ValueError("config root and MCP server section must be objects")
    return "present" if "vpx" in servers else "absent"


def toml_string(value):
    return json.dumps(str(value), ensure_ascii=False)


def render_codex(server, tables_root, vpxtool):
    return "\n".join((
        "[mcp_servers.vpx]",
        f"command = {toml_string(server)}",
        "args = []",
        "",
        "[mcp_servers.vpx.env]",
        f"VPX_TABLES_ROOT = {toml_string(tables_root)}",
        f"VPXTOOL_PATH = {toml_string(vpxtool)}",
    ))


def render_vscode(server, tables_root, vpxtool):
    return json.dumps({
        "servers": {
            "vpx": {
                "type": "stdio",
                "command": str(server),
                "args": [],
                "env": {
                    "VPX_TABLES_ROOT": str(tables_root),
                    "VPXTOOL_PATH": str(vpxtool),
                },
            },
        },
    }, indent=2, ensure_ascii=False)


def verify_server(server, tables_root, vpxtool):
    env = {
        **os.environ,
        "VPX_TABLES_ROOT": str(tables_root),
        "VPXTOOL_PATH": str(vpxtool),
    }
    try:
        result = subprocess.run(
            [str(server), "--doctor"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=30,
            check=False,
            env=env,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise ValueError("server doctor check could not complete") from exc
    try:
        diagnostic = json.loads(result.stdout)
    except json.JSONDecodeError as exc:
        raise ValueError("server doctor returned an invalid readiness report") from exc
    if result.returncode != 0 or diagnostic.get("schema_version") != 1:
        raise ValueError("server doctor reported an invalid readiness result")
    codes = [item["code"] for item in diagnostic.get("checks", [])
             if item.get("status") in {"failed", "warning"}]
    return bool(diagnostic.get("ready_for_server")), codes


def preview(client, server, tables_root, vpxtool, config=None):
    server = existing_path(server, "server")
    tables_root = existing_path(tables_root, "VPX_TABLES_ROOT", directory=True)
    vpxtool = existing_path(vpxtool, "VPXTOOL_PATH")
    config_status = inspect_existing_config(client, config)
    snippet = (
        render_codex(server, tables_root, vpxtool)
        if client == "codex"
        else render_vscode(server, tables_root, vpxtool)
    )
    return server, tables_root, vpxtool, config_status, snippet


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--client", choices=("codex", "vscode"), required=True)
    parser.add_argument("--server", required=True, help="Absolute path to the vpx-mcp executable")
    parser.add_argument("--tables-root", required=True, help="Absolute table workspace root")
    parser.add_argument("--vpxtool", required=True, help="Absolute path to the VPXTool executable")
    parser.add_argument("--config", help="Optional existing TOML (Codex) or JSON (VS Code) config to inspect")
    parser.add_argument("--verify-server", action="store_true",
                        help="Run the server's read-only --doctor readiness check")
    args = parser.parse_args()
    try:
        server, tables_root, vpxtool, config_status, snippet = preview(
            args.client, args.server, args.tables_root, args.vpxtool, args.config)
        print(f"Existing VPX entry: {config_status}. No configuration was written.")
        if args.verify_server:
            ready, codes = verify_server(server, tables_root, vpxtool)
            print(f"Server readiness: {'ready' if ready else 'not ready'}")
            if codes:
                print("Readiness codes: " + ", ".join(codes))
            if not ready:
                return 1
        print("\nProposed configuration preview:\n")
        print(snippet)
        return 0
    except (OSError, ValueError, tomllib.TOMLDecodeError, json.JSONDecodeError) as exc:
        print(f"Setup preview failed: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
