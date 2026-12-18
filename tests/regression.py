"""Local, opt-in real-table regression. Never uploads tables, scripts or findings."""
import argparse
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import tempfile
import time

from smoke import Client, EXPECTED, digest

VERSION_PATTERN = re.compile(r'(?<![A-Za-z0-9])v?(\d+\.\d+(?:\.\d+)?(?:[-+][A-Za-z0-9.-]+)?)(?![A-Za-z0-9])')


class RegressionFailure(Exception):
    pass


def extract_version(text):
    match = VERSION_PATTERN.search(text)
    return match.group(1) if match else None


def require(condition, reason):
    if not condition:
        raise RegressionFailure(reason)


def collect_files(root, paths):
    selected = []
    seen = set()
    for name in paths:
        supplied = pathlib.Path(name)
        if supplied.is_absolute():
            raise ValueError('Use paths relative to --tables-root')
        file = (root / supplied).resolve(strict=True)
        if not file.is_relative_to(root) or not file.is_file() or file.suffix.lower() != '.vpx':
            raise ValueError('Each table must be a regular .vpx file inside --tables-root')
        if file in seen:
            raise ValueError('Duplicate table path')
        seen.add(file)
        selected.append(file)
    return selected


def page_check(client, tool, path, query, count_key, rows_key, cursor_key, start_key, max_pages):
    """Check deterministic cursor progress and count invariants, not runtime correctness."""
    cursor = None
    total = None
    seen = 0
    for page_no in range(max_pages):
        args = dict(query)
        if cursor is not None:
            args[start_key] = cursor
        page = client.call(tool, {'path': path, 'query': args})
        require(page['schema_version'] == 1, 'Unexpected schema version')
        count = page[count_key]
        rows = page[rows_key]
        require(type(count) is int and count >= 0, 'Invalid count')
        if total is None:
            total = count
        require(count == total, 'Page count changed')
        require(len(rows) <= args['limit'], 'Page exceeds requested limit')
        seen += len(rows)
        require(seen <= total, 'More rows than total')
        nxt = page[cursor_key]
        if nxt is None:
            require(seen == total, 'Final page count mismatch')
            return {'count': total, 'pages': page_no + 1, 'complete': True}
        require(type(nxt) is int and nxt > (cursor if cursor is not None else -1),
                'Non-advancing cursor')
        require(bool(rows), 'Empty non-final page')
        cursor = nxt
    return {'count': total, 'pages': max_pages, 'complete': False}


def exercise(client, table, max_pages):
    path = table.name
    summary = client.call('vpx_table_summary', {'path': path})
    require(summary['schema_version'] == 1, 'Invalid summary schema')
    require(type(summary['script_lines']) is int, 'Invalid script line count')
    page = client.call('vpx_read_script_page', {'path': path, 'limit': 1})
    require(page['total_lines'] == summary['script_lines'], 'Script count mismatch')
    settings = client.call('vpx_get_table_settings', {'path': path})
    require(settings['schema_version'] == 1, 'Invalid settings schema')
    counts = {}
    for tool, expected in [
        ('vpx_image_catalog', summary['stored_images']),
        ('vpx_sound_catalog', summary['stored_sounds']),
    ]:
        result = page_check(client, tool, path, {'limit': 100}, 'total_entries',
                            'entries', 'next_index', 'start_index', max_pages)
        require(result['count'] == expected, 'Stored asset count differs from parsed catalog')
        counts[tool] = result

    # These counts are parsed counts; a mismatch against the stored header is evidence
    # worth reporting separately from a parser error.
    items = client.call('vpx_find_game_items', {'path': path, 'query': {'limit': 25}})
    require(items['total_items'] == summary['stored_game_items'], 'Stored game-item count mismatch')
    if items['items']:
        index = items['items'][0]['index']
        item = client.call('vpx_get_game_item', {'path': path, 'index': index})
        require(item['item']['index'] == index, 'Object identity mismatch')
        props = client.call('vpx_get_object_properties', {'path': path, 'index': index})
        require(props['index'] == index and props['schema_version'] == 1, 'Object properties mismatch')
    collections = client.call('vpx_collection_catalog', {'path': path, 'limit': 1})
    require(collections['total_collections'] == summary['stored_collections'], 'Collection count mismatch')
    if collections['collections']:
        c = collections['collections'][0]
        members = client.call('vpx_get_collection_members', {'path': path,
                              'collection_index': c['index'], 'limit': 1})
        require(members['collection']['index'] == c['index'], 'Collection identity mismatch')
    for tool in ['vpx_material_catalog', 'vpx_physics_material_catalog']:
        counts[tool] = page_check(client, tool, path, {'limit': 100}, 'total_entries',
                                  'entries', 'next_index', 'start_index', max_pages)

    graph = client.call('vpx_get_dependency_graph', {'path': path, 'query': {'limit': 1}})
    unified = client.call('vpx_get_unified_dependency_graph', {'path': path, 'query': {'limit': 1}})
    require(unified['stored_edges'] == graph['total_edges'], 'Static/unified graph disagreement')
    require(unified['total_edges'] == unified['stored_edges'] + unified['lexical_edges'],
            'Unified edge count mismatch')
    for tool in ['vpx_list_script_functions', 'vpx_analyze_event_handlers',
                 'vpx_analyze_script_dependencies']:
        result = client.call(tool, {'path': path, 'query': {'limit': 1}})
        require(result['total_matches'] >= len(result['entries']), 'Invalid lexical count')
    audit = client.call('vpx_audit_structured', {'path': path, 'query': {'limit': 1}})
    require(sum(audit['total_counts'].values()) == audit['total_findings'], 'Audit count mismatch')
    # Findings (including parse diagnostics) are recorded, not treated as a clean audit.
    return {'catalogs': counts, 'stored_game_items': items['total_items'],
            'stored_collections': collections['total_collections'],
            'stored_edges': graph['total_edges'], 'lexical_edges': unified['lexical_edges'],
            'script_parse_status': audit['script_parse_status'],
            'audit_counts': audit['total_counts']}


def run_one(server, vpxtool, original, ordinal, max_pages):
    """Copy the input to a private temporary workspace; never expose original path to MCP."""
    result = {'fixture': ordinal, 'status': 'failed'}
    started = time.monotonic()
    result['host_os'] = platform.system()
    result['host_arch'] = platform.machine()
    server_info = subprocess.run([server, '--version'], capture_output=True, text=True,
                                 encoding='utf-8', timeout=10)
    require(server_info.returncode == 0, 'VPX MCP version probe failed')
    result['vpx_mcp_version'] = extract_version(server_info.stdout)
    require(result['vpx_mcp_version'] is not None, 'VPX MCP version could not be parsed')
    before = digest(original)
    with tempfile.TemporaryDirectory(prefix='vpx-mcp-regression-') as directory:
        root = pathlib.Path(directory)
        table = root / 'fixture.vpx'
        shutil.copyfile(original, table)
        require(digest(table) == before, 'Copy fingerprint mismatch')
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPXTOOL_PATH': vpxtool,
               'VPX_TOOL_PROFILES': 'full'}
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'regression', 'version': '1'}})
            require('result' in init, 'MCP initialization failed')
            client.send({'method': 'notifications/initialized'})
            listed = client.request('tools/list', {})['result']['tools']
            tool_inventory = sorted(tool['name'] for tool in listed)
            require(set(tool_inventory) == EXPECTED, 'Tool registry mismatch')
            result['tool_inventory'] = tool_inventory
            version = client.call('vpx_version', {})
            require(version['exit_success'], 'VPXTool version probe failed')
            result['vpxtool_version'] = extract_version(version['stdout'])
            require(result['vpxtool_version'] is not None, 'VPXTool version could not be parsed')
            result.update(exercise(client, table, max_pages))
            result['status'] = ('passed' if all(c['complete'] for c in result['catalogs'].values())
                                else 'partial')
        except RegressionFailure as exc:
            result['reason'] = str(exc)
        except Exception as exc:
            # Avoid storing tool responses, script bodies or arbitrary private paths.
            result['reason'] = type(exc).__name__
        finally:
            client.close()
        result['copy_unchanged'] = table.is_file() and digest(table) == before
        result['no_sidecars'] = set(root.iterdir()) == {table}
    result['original_unchanged'] = original.is_file() and digest(original) == before
    if not all(result[k] for k in ('copy_unchanged', 'no_sidecars', 'original_unchanged')):
        result['status'] = 'failed'
        result['reason'] = 'Read-only integrity check failed'
    result['elapsed_seconds'] = round(time.monotonic() - started, 2)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tables-root', required=True, type=pathlib.Path)
    parser.add_argument('--table', action='append', required=True,
                        help='Repeat for each trusted, licensed/user-owned VPX path relative to root')
    parser.add_argument('--server', required=True, type=pathlib.Path)
    parser.add_argument('--vpxtool', default=shutil.which('vpxtool'))
    parser.add_argument('--max-pages', type=int, default=3, choices=range(1, 21),
                        help='Bound catalog scans per fixture; partial coverage is nonpassing')
    parser.add_argument('--report', required=True, type=pathlib.Path,
                        help='New local JSON report outside the table root')
    args = parser.parse_args()
    if not args.vpxtool:
        parser.error('Supply a trusted --vpxtool executable')
    root = args.tables_root.resolve(strict=True)
    report = args.report.resolve()
    if report.is_relative_to(root) or report.exists():
        parser.error('Report must be a new path outside the input table root')
    if len(args.table) < 3:
        parser.error('Select at least three distinct tables for the real-table regression gate')
    try:
        tables = collect_files(root, args.table)
        server = str(args.server.resolve(strict=True))
        vpxtool = str(pathlib.Path(args.vpxtool).resolve(strict=True))
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    results = []
    for ordinal, table in enumerate(tables, 1):
        try:
            result = run_one(server, vpxtool, table, ordinal, args.max_pages)
        except Exception as exc:
            result = {'fixture': ordinal, 'status': 'failed', 'reason': type(exc).__name__}
        results.append(result)
        print(f"Fixture {ordinal}: {result['status']}", flush=True)
    payload = {'schema_version': 2, 'fixture_count': len(results), 'results': results,
               'passed': all(r['status'] == 'passed' for r in results)}
    with report.open('x', encoding='utf-8') as out:
        json.dump(payload, out, indent=2)
        out.write('\n')
    return 0 if payload['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
