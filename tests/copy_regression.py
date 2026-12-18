"""Opt-in copy-edit regression for trusted licensed/user-owned VPX tables.

Only private temporary copies are edited. No runtime is launched. Reports
contain fixture ordinals and aggregate outcomes, never filenames or scripts.
"""
import argparse
import json
import os
import pathlib
import platform
import shutil
import subprocess
import tempfile

from smoke import Client, digest, EXPECTED
from regression import collect_files, extract_version, require, RegressionFailure


def connect(server, env):
    c = Client(server, env)
    try:
        init = c.request('initialize', {'protocolVersion': '2025-11-25', 'capabilities': {},
                'clientInfo': {'name': 'copy-regression', 'version': '1'}})
        require('result' in init, 'MCP initialization failed')
        c.send({'method': 'notifications/initialized'})
        tools = c.request('tools/list', {})['result']['tools']
        require({t['name'] for t in tools} == EXPECTED, 'Tool registry mismatch')
        server_version = subprocess.run([server, '--version'], capture_output=True, text=True,
                                        encoding='utf-8', timeout=10)
        require(server_version.returncode == 0, 'VPX MCP version probe failed')
        vpx_mcp_version = extract_version(server_version.stdout)
        require(vpx_mcp_version is not None, 'VPX MCP version could not be parsed')
        vpxtool = c.call('vpx_version', {})
        require(vpxtool['exit_success'], 'VPXTool version probe failed')
        vpxtool_version = extract_version(vpxtool['stdout'])
        require(vpxtool_version is not None, 'VPXTool version could not be parsed')
        evidence = {
            'vpx_mcp_version': vpx_mcp_version,
            'vpxtool_version': vpxtool_version,
            'tool_inventory': sorted(t['name'] for t in tools),
            'host_os': platform.system(),
            'host_arch': platform.machine(),
        }
        return c, evidence
    except Exception:
        c.close()
        raise


def global_copy_check(server, vpxtool, original):
    """Exercise one conservative stored-friction edit, then independently read back.
    
    Inputs that cannot be edited under strict policy are nonpassing, not skipped.
    The temporary output is never reused, launched, or copied into the library.
    """
    before = digest(original)
    with tempfile.TemporaryDirectory(prefix='vpx-copy-regression-') as directory:
        base = pathlib.Path(directory)
        root, output = base / 'source', base / 'output'
        root.mkdir()
        output.mkdir()
        table = root / 'fixture.vpx'
        shutil.copyfile(original, table)
        require(digest(table) == before, 'Temporary source differs')
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPX_OUTPUT_ROOT': str(output),
               'VPXTOOL_PATH': vpxtool, 'VPX_TOOL_PROFILES': 'full'}
        env.pop('VPX_ENABLE_WRITES', None)
        client, identity = connect(server, env)
        try:
            settings = client.call('vpx_get_table_settings', {'path': table.name})
            old = settings['friction']
            require(type(old) in (int, float) and 0 <= old <= 1, 'Unsupported stored friction')
            new = 0.25 if old != 0.25 else 0.5
            p = client.call('vpx_plan_table_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'property': 'friction',
                'expected_value': old, 'new_value': new}})
            require(not p['apply_enabled'], 'Unexpected MCP write capability')
            validated = client.call('vpx_validate_table_property_plan', {'path': table.name, 'plan': p})
            require(validated['plan_id'] == p['plan_id'], 'Preview mismatch')
        finally:
            client.close()
        manifest = base / 'reviewed.json'
        manifest.write_text(json.dumps(p), encoding='utf-8')
        command = [server, '--approve-reviewed-plan', str(manifest), 'edited.vpx', p['plan_id'], '600']
        def run(args, e):
            return subprocess.run(args, env=e, capture_output=True, text=True, encoding='utf-8',
                                  timeout=180)
        require(run(command, env).returncode != 0, 'Missing opt-in was accepted')
        allowed = {**env, 'VPX_ENABLE_WRITES': '1'}
        approved = run(command, allowed)
        require(approved.returncode == 0, 'Local approval failed')
        txn = json.loads(approved.stdout)['transaction_id']
        apply_command = [server, '--apply-transaction', txn]
        applied = run(apply_command, allowed)
        require(applied.returncode == 0, 'Copy publication failed')
        record = json.loads(applied.stdout)
        require(record['status'] == 'published', 'Unexpected transaction status')
        receipt = record['receipt']
        target = output / 'edited.vpx'
        require(receipt['mac_verified'] and receipt['source_unchanged'] and receipt['script_unchanged'],
                'Receipt integrity checks failed')
        require(receipt['source']['sha256'] == before and receipt['output']['sha256'] == digest(target),
                'Receipt fingerprints differ')
        require(not receipt['runtime_tested'], 'Unexpected runtime claim')
        inspected = run([server, '--inspect-transaction', txn], env)
        require(inspected.returncode == 0, 'Recovery inspection failed')
        recovery_evidence = json.loads(inspected.stdout)
        require(all(recovery_evidence.get(k) is True for k in ('table_property_matches_plan',
                'matches_recorded_receipt', 'matches_prepublication_candidate', 'mac_verified',
                'source_matches_approved')), 'Recovery evidence mismatch')
        require(run(apply_command, allowed).returncode != 0, 'Replay accepted')
        require(digest(target) == receipt['output']['sha256'], 'Replay changed output')
        verifier, _ = connect(server, {**env, 'VPX_TABLES_ROOT': str(output)})
        try:
            actual = verifier.call('vpx_get_table_settings', {'path': target.name})
            require(actual['friction'] == new, 'Independent property readback mismatch')
        finally:
            verifier.close()
        require(set(root.iterdir()) == {table} and digest(table) == before, 'Temporary source modified')
        require(set(output.iterdir()) == {target, output / '.vpx-mcp-transactions'}, 'Unexpected output files')
    require(digest(original) == before, 'Original library file changed')
    return {**identity, 'status': 'passed', 'source_unchanged': True, 'mac_verified': True,
            'script_unchanged': True, 'property_readback': True, 'replay_rejected': True,
            'runtime_tested': False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tables-root', required=True, type=pathlib.Path)
    parser.add_argument('--table', action='append', required=True)
    parser.add_argument('--server', required=True, type=pathlib.Path)
    parser.add_argument('--vpxtool', default=shutil.which('vpxtool'))
    parser.add_argument('--report', required=True, type=pathlib.Path)
    parser.add_argument('--allow-copy-edits', action='store_true',
                        help='Explicitly authorize temporary-copy modifications, never source edits')
    a = parser.parse_args()
    if not a.allow_copy_edits or not a.vpxtool or len(a.table) < 3:
        parser.error('Require --allow-copy-edits, VPXTool, and at least three distinct tables')
    try:
        root = a.tables_root.resolve(strict=True)
        tables = collect_files(root, a.table)
        server = str(a.server.resolve(strict=True))
        vpxtool = str(pathlib.Path(a.vpxtool).resolve(strict=True))
        report = a.report.resolve()
        if report.exists() or report.is_relative_to(root):
            raise ValueError('Report must be a new path outside source root')
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    results = []
    for ordinal, table in enumerate(tables, 1):
        try:
            before = digest(table)
            try:
                result = global_copy_check(server, vpxtool, table)
            except RegressionFailure as exc:
                result = {'status': 'failed', 'reason': str(exc)}
            except Exception as exc:
                result = {'status': 'failed', 'reason': type(exc).__name__}
            result['source_unchanged'] = digest(table) == before
            if not result['source_unchanged']:
                result['status'] = 'failed'
        except Exception as exc:
            result = {'status': 'failed', 'reason': type(exc).__name__, 'source_unchanged': None}
        result['fixture'] = ordinal
        results.append(result)
        print(f"Fixture {ordinal}: {result['status']}", flush=True)
    passed = all(r['status'] == 'passed' for r in results)
    with report.open('x', encoding='utf-8') as f:
        json.dump({'schema_version': 2, 'passed': passed, 'results': results}, f, indent=2)
        f.write('\n')
    return 0 if passed else 1


if __name__ == '__main__':
    raise SystemExit(main())
