"""Protocol smoke test; requires a built server and real VPXTool executable."""
import argparse
import hashlib
import json
import os
import pathlib
import queue
import re
import shutil
import subprocess
import tempfile
import threading
import time
import struct
import zlib
from studio_mcp_smoke import check_studio_mcp

EXPECTED = {
    'vpx_version', 'vpx_list_tables', 'vpx_get_table_info', 'vpx_get_script', 'vpx_extract_script',
    'vpx_get_game_data', 'vpx_list_game_items', 'vpx_list_images', 'vpx_list_sounds',
    'vpx_list_materials', 'vpx_list_collections', 'vpx_get_rom_name',
    'vpx_list_contents', 'vpx_list_streams', 'vpx_verify_table', 'vpx_audit_table',
    'vpx_compare_tables', 'vpx_optimize_preview', 'vpx_table_summary',
    'vpx_read_script_page', 'vpx_search_script', 'vpx_find_game_items',
    'vpx_read_vpinball_reference',
    'vpx_get_game_item', 'vpx_get_object_properties', 'vpx_collection_catalog', 'vpx_get_collection_members',
    'vpx_image_catalog', 'vpx_sound_catalog', 'vpx_material_catalog', 'vpx_physics_material_catalog', 'vpx_get_table_settings',
    'vpx_get_dependency_graph', 'vpx_find_asset_references', 'vpx_find_missing_references',
    'vpx_list_script_functions', 'vpx_analyze_event_handlers', 'vpx_analyze_script_dependencies', 'vpx_audit_structured',
    'vpx_get_unified_dependency_graph', 'vpx_find_script_references',
    'vpx_project_discover', 'vpx_project_open', 'vpx_project_check',
    'vpx_project_studio',
    'vpx_project_init', 'vpx_project_extract', 'vpx_project_assemble',
    'vpx_resolve_active_script', 'vpx_project_deployment_status',
    'vpx_project_roundtrip', 'vpx_project_review_editor_save',
    'vpx_project_create_working_copy', 'vpx_project_plan_import',
    'vpx_project_select_changes', 'vpx_project_export_changeset',
    'vpx_project_apply_import', 'vpx_project_verify_import',
    'vpx_project_reverse_import',
    'vpx_get_table_fingerprint', 'vpx_plan_script_edit', 'vpx_validate_change_plan',
    'vpx_plan_property_edit', 'vpx_validate_property_plan',
    'vpx_inspect_replacement_asset', 'vpx_plan_image_replacement', 'vpx_plan_sound_replacement', 'vpx_validate_asset_plan',
    'vpx_plan_table_property_edit', 'vpx_validate_table_property_plan',
    'vpx_plan_batch', 'vpx_validate_batch_plan', 'vpx_plan_group_transform',
    'vpx_audit_performance', 'vpx_audit_assets', 'vpx_analyze_lighting', 'vpx_analyze_physics', 'vpx_audit_timers', 'vpx_compare_screenshots',
    'vpx_compare_player_versions',
    'vpx_compare_compatibility_findings', 'vpx_analyze_compatibility', 'vpx_compare_table_compatibility', 'vpx_list_compatibility_rules',
    'vpx_audit_cabinet_dependencies',
    'vpx_describe_controller', 'vpx_extract_script_symbols', 'vpx_export_object_index', 'vpx_export_image',
    'vpx_query_nearby_objects', 'vpx_report_collisions',
    'vpx_audit_conversion', 'vpx_audit_script_dialect', 'vpx_audit_table_conventions', 'vpx_create_backup',
    'vpx_plan_script_replace', 'vpx_diff_script_structure',
    'vpx_plan_script_renumber',
    'vpx_plan_device_map', 'vpx_validate_device_map',
    'vpx_changeset_create', 'vpx_changeset_inspect', 'vpx_changeset_validate',
    'vpx_changeset_reverse', 'vpx_changeset_apply',
    'vpx_merge_analyze', 'vpx_merge_plan', 'vpx_merge_validate',
    'vpx_merge_apply', 'vpx_merge_validate_candidate',
    'vpx_get_write_capabilities', 'vpx_apply_source_edit', 'vpx_apply_assemble_tree', 'vpx_compare_native',
    'vpx_list_backups', 'vpx_inspect_backup', 'vpx_restore_backup',
    'vpx_compare_objects', 'vpx_compare_assets', 'vpx_get_editable_properties',
    'vpx_compare_object_fields', 'vpx_compare_coverage',
    'vpx_plan_create_game_item', 'vpx_validate_game_item_plan', 'vpx_plan_create_geometry', 'vpx_get_control_points',
    'vpx_plan_remove_game_item', 'vpx_validate_remove_game_item_plan', 'vpx_create_table', 'vpx_plan_insert_asset', 'vpx_validate_insert_asset_plan', 'vpx_plan_full_script', 'vpx_plan_duplicate_game_item', 'vpx_plan_assign_reference', 'vpx_validate_reference_plan', 'vpx_plan_create_material', 'vpx_validate_material_plan', 'vpx_plan_typed_property_edit', 'vpx_validate_typed_property_plan', 'vpx_plan_modern_material_edit', 'vpx_validate_modern_material_plan', 'vpx_plan_table_reference_edit', 'vpx_validate_table_reference_plan', 'vpx_plan_collection_edit', 'vpx_validate_collection_plan', 'vpx_plan_remove_catalog_entry', 'vpx_validate_remove_catalog_entry_plan', 'vpx_plan_rename_game_item', 'vpx_validate_rename_game_item_plan', 'vpx_plan_remove_asset', 'vpx_validate_remove_asset_plan', 'vpx_plan_control_point_edit', 'vpx_validate_control_point_plan', 'vpx_plan_control_point_topology', 'vpx_plan_authoring_sequence', 'vpx_validate_authoring_sequence', 'vpx_inspect_mesh_asset', 'vpx_plan_primitive_mesh', 'vpx_validate_primitive_mesh_plan', 'vpx_get_primitive_mesh', 'vpx_get_primitive_obj_page', 'vpx_audit_meshes', 'vpx_audit_table_consistency', 'vpx_preview_mesh_optimization',
}


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


class Client:
    def __init__(self, server, env):
        self.process = subprocess.Popen([server], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        text=True, encoding='utf-8', env=env, bufsize=1)
        self.incoming = queue.Queue()
        self.request_id = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.process.stdout:
            self.incoming.put(line)
        self.incoming.put(None)

    def send(self, message):
        self.process.stdin.write(json.dumps({'jsonrpc': '2.0', **message}) + '\n')
        self.process.stdin.flush()

    def request(self, method, params):
        self.request_id += 1
        self.send({'id': self.request_id, 'method': method, 'params': params})
        deadline = time.monotonic() + 140
        while True:
            line = self.incoming.get(timeout=max(0, deadline - time.monotonic()))
            if line is None:
                raise RuntimeError('MCP server exited before replying')
            message = json.loads(line)
            if message.get('id') == self.request_id:
                return message

    def call(self, name, arguments, expect_error=False):
        reply = self.request('tools/call', {'name': name, 'arguments': arguments})
        if expect_error:
            assert 'error' in reply or reply.get('result', {}).get('isError'), reply
            return
        assert 'error' not in reply, reply
        result = reply['result']
        assert not result.get('isError'), result
        if 'structuredContent' in result:
            return result['structuredContent']
        return json.loads(result['content'][0]['text'])

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.process.stdout.close()


def check_finding_diff_cli(server):
    """Run the snapshot diff CLI without MCP initialization or VPXTool."""
    env = {
        key: value for key, value in os.environ.items()
        if key not in {'VPX_TABLES_ROOT', 'VPX_TOOL_PROFILES'}
    }
    context = {
        'engine_sha256': 'e' * 64,
        'catalog_sha256': 'c' * 64,
        'analysis_config_sha256': 'd' * 64,
        'profile_id': 'historical-7328',
        'player_build': 7328,
        'platform': 'windows',
    }
    request = {
        'base': {
            'schema_version': 1,
            'source_sha256': 'a' * 64,
            'context': context,
            'checks': [{
                'check_id': 'script-apis',
                'version': '1',
                'status': 'complete',
                'reason_code': None,
            }],
            'findings': [{
                'check_id': 'script-apis',
                'rule_id': 'script-api-version',
                'finding_id': 'f' * 64,
                'severity': 'warning',
            }],
        },
        'candidate': {
            'schema_version': 1,
            'source_sha256': 'b' * 64,
            'context': context,
            'checks': [{
                'check_id': 'script-apis',
                'version': '1',
                'status': 'skipped',
                'reason_code': 'not-executed',
            }],
            'findings': [],
        },
    }
    command = [server, '--compare-compatibility-findings']
    result = subprocess.run(
        command, input=json.dumps(request).encode(), capture_output=True,
        env=env, timeout=10)
    assert result.returncode == 0 and not result.stderr, result
    report = json.loads(result.stdout)
    assert report['schema_version'] == 1
    assert report['counts']['unassessed'] == 1
    assert report['counts']['resolved'] == 0
    assert report['findings'][0]['status'] == 'unassessed'
    assert 'does not execute detectors' in report['markdown']

    invalid_context = json.loads(json.dumps(request))
    invalid_context['candidate']['context']['analysis_config_sha256'] = 'f' * 64
    invalid = subprocess.run(
        command, input=json.dumps(invalid_context).encode(), capture_output=True,
        env=env, timeout=10)
    assert invalid.returncode == 2 and not invalid.stdout, invalid
    assert invalid.stderr.startswith(b'VPX_COMPARE_INVALID_INPUT:'), invalid.stderr

    malformed = subprocess.run(
        command, input=b'{', capture_output=True, env=env, timeout=10)
    assert malformed.returncode == 2 and not malformed.stdout, malformed
    assert malformed.stderr.startswith(b'VPX_COMPARE_INVALID_INPUT:'), malformed.stderr

    extra_argument = subprocess.run(
        [*command, 'snapshot.json'], input=b'{}', capture_output=True,
        env=env, timeout=10)
    assert extra_argument.returncode == 2 and not extra_argument.stdout, extra_argument
    assert extra_argument.stderr.startswith(b'VPX_COMPARE_INVALID_INPUT:'), extra_argument.stderr

    oversized = subprocess.run(
        command, input=b' ' * (16 * 1024 * 1024 + 1), capture_output=True,
        env=env, timeout=10)
    assert oversized.returncode == 2 and not oversized.stdout, oversized
    assert oversized.stderr.startswith(b'VPX_COMPARE_INVALID_INPUT:'), oversized.stderr
    print('PASS: headless compatibility diff CLI, stable JSON and exit codes, no VPXTool/config required')


def check_tool_profiles(server, vpxtool):
    """Verify profile discovery and that hidden tools cannot be called."""
    with tempfile.TemporaryDirectory(prefix='vpx-profiles-smoke-') as directory:
        root = pathlib.Path(directory)
        base_env = {**os.environ, 'VPX_TABLES_ROOT': str(root)}
        base_env.pop('VPX_TOOL_PROFILES', None)
        cases = {
            'inspect': {'vpx_get_script', 'vpx_extract_script', 'vpx_resolve_active_script', 'vpx_read_vpinball_reference',
                        'vpx_list_streams', 'vpx_query_nearby_objects', 'vpx_report_collisions'},
            'audit': {'vpx_audit_table', 'vpx_get_dependency_graph', 'vpx_compare_screenshots',
                      'vpx_audit_assets', 'vpx_analyze_lighting', 'vpx_analyze_physics', 'vpx_audit_timers',
                      'vpx_compare_player_versions', 'vpx_compare_compatibility_findings', 'vpx_analyze_compatibility', 'vpx_compare_table_compatibility', 'vpx_list_compatibility_rules'},
            'author': {'vpx_plan_script_edit', 'vpx_apply_source_edit', 'vpx_changeset_create',
                       'vpx_changeset_reverse', 'vpx_changeset_apply', 'vpx_merge_analyze',
                       'vpx_merge_plan', 'vpx_merge_validate', 'vpx_merge_apply',
                       'vpx_merge_validate_candidate', 'vpx_plan_group_transform'},
            'optimize': {'vpx_preview_mesh_optimization', 'vpx_optimize_preview',
                         'vpx_audit_performance'},
            'project': {'vpx_project_discover', 'vpx_project_open', 'vpx_project_check',
                        'vpx_project_init', 'vpx_project_extract', 'vpx_project_assemble',
                        'vpx_project_roundtrip', 'vpx_project_review_editor_save',
                        'vpx_project_deployment_status',
                        'vpx_project_create_working_copy', 'vpx_project_plan_import',
                        'vpx_project_select_changes', 'vpx_project_export_changeset',
                        'vpx_project_apply_import', 'vpx_project_verify_import',
                        'vpx_project_reverse_import'},
            'cabinet': {'vpx_get_rom_name', 'vpx_get_unified_dependency_graph',
                        'vpx_analyze_script_dependencies', 'vpx_audit_table_consistency',
                        'vpx_audit_cabinet_dependencies'},
            'audit,author': {'vpx_audit_table', 'vpx_plan_script_edit'},
        }
        category_tools = {}
        for profile, required in cases.items():
            client = Client(server, {**base_env, 'VPX_TOOL_PROFILES': profile})
            try:
                init = client.request('initialize', {'protocolVersion': '2025-11-25',
                    'capabilities': {}, 'clientInfo': {'name': 'profile-smoke', 'version': '1'}})
                assert 'result' in init, init
                client.send({'method': 'notifications/initialized'})
                tools = client.request('tools/list', {})['result']['tools']
                names = {tool['name'] for tool in tools}
                if profile in {'inspect', 'audit', 'author', 'optimize', 'project', 'cabinet'}:
                    category_tools[profile] = names
                assert required <= names, (profile, required - names)
                assert all(tool['inputSchema']['type'] == 'object' for tool in tools), profile
                if profile == 'audit':
                    diff = client.call('vpx_compare_compatibility_findings', {
                        'base': {
                            'schema_version': 1,
                            'source_sha256': 'a' * 64,
                            'context': {
                                'engine_sha256': 'e' * 64,
                                'catalog_sha256': 'c' * 64,
                                'analysis_config_sha256': 'd' * 64,
                                'profile_id': 'historical-7328',
                                'player_build': 7328,
                                'platform': 'windows',
                            },
                            'checks': [{
                                'check_id': 'script-apis',
                                'version': '1',
                                'status': 'complete',
                                'reason_code': None,
                            }],
                            'findings': [{
                                'check_id': 'script-apis',
                                'rule_id': 'script-api-version',
                                'finding_id': 'f' * 64,
                                'severity': 'warning',
                            }],
                        },
                        'candidate': {
                            'schema_version': 1,
                            'source_sha256': 'b' * 64,
                            'context': {
                                'engine_sha256': 'e' * 64,
                                'catalog_sha256': 'c' * 64,
                                'analysis_config_sha256': 'd' * 64,
                                'profile_id': 'historical-7328',
                                'player_build': 7328,
                                'platform': 'windows',
                            },
                            'checks': [{
                                'check_id': 'script-apis',
                                'version': '1',
                                'status': 'skipped',
                                'reason_code': 'not-executed',
                            }],
                            'findings': [],
                        },
                    })
                    assert diff['comparison_only']
                    assert diff['counts']['unassessed'] == 1
                    assert diff['counts']['resolved'] == 0
                    assert diff['findings'][0]['status'] == 'unassessed'
                    assert 'does not execute detectors' in diff['markdown']
                    report = client.call('vpx_compare_player_versions', {
                        'profiles': [
                            {'profile_id': 'historical-2051', 'player_build': 2051, 'platform': 'windows'},
                            {'profile_id': 'historical-7328', 'player_build': 7328, 'platform': 'windows'},
                            {'profile_id': 'unassessed-9000', 'player_build': 9000, 'platform': 'windows'},
                            {'profile_id': 'unreviewed-platform', 'player_build': 7328, 'platform': 'linux'},
                        ],
                    })
                    assert report['schema_version'] == 1 and len(report['catalog_sha256']) == 64
                    assert not report['detectors_executed']
                    assert not report['runtime_tested']
                    assessments = {profile['profile_id']: profile for profile in report['profiles']}
                    def wav(profile):
                        return next(
                            rule for rule in assessments[profile]['rules']
                            if rule['rule_id'] == 'vpx-4687-wav-retrigger')
                    assert wav('historical-2051')['status'] == 'reported_unaffected'
                    assert wav('historical-7328')['status'] == 'source_reviewed_fix_present'
                    assert wav('unassessed-9000')['status'] == 'unknown'
                    assert 'd87989c88cbd481d83450bf5912237a5a3ea85db' in \
                        wav('historical-7328')['evidence_source_revisions']
                    disabled = client.call('vpx_compare_player_versions', {
                        'profiles': [
                            {'profile_id': 'affected-5436', 'player_build': 5436, 'platform': 'windows'},
                        ],
                        'disabled_rule_ids': ['vpx-4687-wav-retrigger'],
                    })
                    disabled_wav = next(
                        rule for rule in disabled['profiles'][0]['rules']
                        if rule['rule_id'] == 'vpx-4687-wav-retrigger')
                    assert disabled_wav['status'] == 'disabled'
                    assert disabled_wav['build_evidence'] == 'reported_affected'
                    client.call('vpx_compare_player_versions', {
                        'profiles': [
                            {'profile_id': 'affected-5436', 'player_build': 5436, 'platform': 'windows'},
                        ],
                        'disabled_rule_ids': ['unknown-rule'],
                    }, expect_error=True)
                if profile == 'inspect':
                    assert 'vpx_plan_script_edit' not in names
                    client.call('vpx_plan_script_edit', {}, expect_error=True)
                    assert 'vpx_project_discover' not in names
                    client.call('vpx_project_discover', {}, expect_error=True)
                    reference = client.call('vpx_read_vpinball_reference', {'chapter': 'physics', 'limit': 3})
                    assert reference['chapter'] == 'physics' and reference['total_lines'] > 30, reference
                    assert len(reference['entries']) == 3 and reference['next_line'], reference
                    hits = client.call('vpx_read_vpinball_reference', {'query': 'light radius'})
                    assert hits['total_matches'] >= 1 and hits['entries'][0]['heading'], hits
                    client.call('vpx_read_vpinball_reference', {'chapter': 'nope'}, expect_error=True)
                if profile == 'audit,author':
                    assert 'vpx_get_script' not in names
            finally:
                client.close()

        full = Client(server, base_env)
        try:
            init = full.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'profile-default', 'version': '1'}})
            assert 'result' in init, init
            full.send({'method': 'notifications/initialized'})
            assert {tool['name'] for tool in full.request('tools/list', {})['result']['tools']} == EXPECTED
        finally:
            full.close()
        categorized = set().union(*category_tools.values())
        assert categorized == EXPECTED, (sorted(EXPECTED - categorized),
                                         sorted(categorized - EXPECTED))

        invalid_env = {**base_env, 'VPX_TOOL_PROFILES': 'runtime'}
        invalid = subprocess.run([server], env=invalid_env, capture_output=True,
                                 text=True, encoding='utf-8', timeout=10)
        assert invalid.returncode != 0 and 'Unsupported VPX_TOOL_PROFILES' in invalid.stderr, invalid
    print('PASS: focused tool profiles, hidden-call denial, full default and invalid-profile refusal')


def check_project_tools(server, vpxtool):
    """Verify versioned project discovery and manifest path validation."""
    with tempfile.TemporaryDirectory(prefix='vpx-project-smoke-') as directory:
        root = pathlib.Path(directory)
        tables = root / 'tables'
        projects = root / 'projects'
        valid = projects / 'Example'
        invalid = projects / 'Invalid'
        tables.mkdir()
        valid.mkdir(parents=True)
        invalid.mkdir()
        base_table = tables / 'Review Base.vpx'
        edited_table = tables / 'Editor Save.vpx'
        subprocess.run([vpxtool, 'new', str(base_table)], check=True, timeout=120)
        shutil.copyfile(base_table, edited_table)
        manifest = '''[project]
name = "Example Table"
version = "1.0.0"
schema_version = 1

[source]
directory = "src/table"
format = "vpxtool"

[build]
directory = "build"
filename = "Example Table.vpx"

[toolchain]
vpxtool = "0.40.6"
vpx_target = "10.9"

[validation]
verify_structure = true
audit_references = true
check_missing_assets = true
check_script_dependencies = true

[safety]
allow_source_overwrite = false
require_backup = true
'''
        (valid / 'vpx-project.toml').write_text(manifest, encoding='utf-8')
        (invalid / 'vpx-project.toml').write_text(
            manifest.replace('src/table', '../outside'), encoding='utf-8')
        env = dict(os.environ)
        for key in ('VPX_ASSETS_ROOT', 'VPX_OUTPUT_ROOT', 'VPX_ENABLE_PROJECT_WRITES'):
            env.pop(key, None)
        env.update({'VPX_TABLES_ROOT': str(tables),
                    'VPX_PROJECTS_ROOT': str(projects),
                    'VPX_TOOL_PROFILES': 'project'})
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'project-smoke', 'version': '1'}})
            assert 'result' in init, init
            client.send({'method': 'notifications/initialized'})
            listing = client.call('vpx_project_discover', {'max_depth': 4, 'limit': 10})
            assert [entry['path'] for entry in listing['projects']] == ['Example'], listing
            assert [entry['path'] for entry in listing['invalid_projects']] == ['Invalid'], listing
            opened = client.call('vpx_project_open', {'path': 'Example'})
            assert opened['manifest']['project']['schema_version'] == 1, opened
            check = client.call('vpx_project_check', {'path': 'Example'})
            assert check['schema_version'] == 2 and check['status'] == 'incomplete', check
            assert check['runtime_tested'] is False, check
            assert 'Runtime tested: no' in check['markdown'], check
            assert any(row['code'] == 'build_missing' for row in check['checks']), check
            client.call('vpx_project_open', {'path': '../outside'}, expect_error=True)
            base_hash = hashlib.sha256(base_table.read_bytes()).hexdigest()
            review = client.call('vpx_project_review_editor_save', {
                'project': 'Example', 'base_table': base_table.name,
                'edited_table': edited_table.name, 'expected_base_sha256': base_hash,
                'scope': [{'kind': 'script'}]})
            assert review['review']['exact_file_match'] and review['review']['unmatched_scope'], review
            client.call('vpx_project_review_editor_save', {
                'project': 'Example', 'base_table': base_table.name,
                'edited_table': edited_table.name, 'expected_base_sha256': '0' * 64,
                'scope': [{'kind': 'script'}]}, expect_error=True)
            client.call('vpx_project_extract', {'project': 'Example', 'table': 'missing.vpx'},
                        expect_error=True)
            client.call('vpx_project_assemble', {'project': 'Example'}, expect_error=True)
            client.call('vpx_project_init', {'path': 'New', 'name': 'New', 'version': '1', 'confirm': True},
                        expect_error=True)
            check_studio_mcp(client, projects, pathlib.Path('fixtures/studio/practice'))
        finally:
            client.close()
        overlapping = Client(server, {**env, 'VPX_PROJECTS_ROOT': str(tables)})
        try:
            init = overlapping.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'project-boundary-smoke', 'version': '1'}})
            assert 'result' in init, init
            overlapping.send({'method': 'notifications/initialized'})
            overlapping.call('vpx_project_discover', {}, expect_error=True)
        finally:
            overlapping.close()
    print('PASS: project discovery, manifest confinement and default-denied project writes')


def check_project_integrity_and_deployment(server, vpxtool):
    with tempfile.TemporaryDirectory(prefix='vpx-project-integrity-') as directory:
        root = pathlib.Path(directory)
        tables, projects, app, preferences = (root / name for name in ('tables', 'projects', 'app', 'preferences'))
        for path in (tables, projects, app, preferences, app / 'scripts'):
            path.mkdir()
        original = tables / 'Clean.vpx'
        subprocess.run([vpxtool, 'new', str(original)], check=True, timeout=120)
        original_hash = digest(original)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(tables), 'VPX_PROJECTS_ROOT': str(projects),
               'VPX_ENABLE_PROJECT_WRITES': '1', 'VPX_TOOL_PROFILES': 'full',
               'VPX_SCRIPT_ROOTS': json.dumps({'app': str(app), 'preferences': str(preferences)})}
        for key in ('VPX_ASSETS_ROOT', 'VPX_OUTPUT_ROOT', 'VPX_CABINET_INSTALL_A_ROOT',
                    'VPX_CABINET_INSTALL_B_ROOT'):
            env.pop(key, None)
        client = Client(server, env)
        try:
            assert 'result' in client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'integrity-smoke', 'version': '1'}})
            client.send({'method': 'notifications/initialized'})
            rules = client.call('vpx_list_compatibility_rules', {})
            assert len(rules['rules']) == 41
            scan = {'schema_version': 1, 'path': original.name, 'profiles': [{
                'id': 'test', 'player_build': 7328, 'platform': 'windows',
                'application_root': 'app', 'preferences_root': 'preferences'}]}
            result = client.call('vpx_analyze_compatibility', scan)
            assert not result['runtime_tested']
            assert len(result['profiles'][0]['snapshot']['checks']) == 41
            assert result['profiles'][0]['snapshot']['source_sha256'] == original_hash
            cli = subprocess.run([server, '--analyze-compatibility'], input=json.dumps(scan).encode(),
                                 capture_output=True, env=env, timeout=140)
            assert cli.returncode in (0, 3) and json.loads(cli.stdout) == result, cli.stderr
            comparison = client.call('vpx_compare_table_compatibility',
                                     {'base_path': original.name, 'candidate': scan})
            counts = comparison['profiles'][0]['comparison']['counts']
            assert not counts['new'] and not counts['resolved']
            client.call('vpx_analyze_compatibility', {**scan, 'path': '../escape.vpx'}, expect_error=True)
            client.call('vpx_analyze_compatibility', {**scan, 'detectors': ['bogus']}, expect_error=True)
            init = {'path': 'New', 'name': 'Generated Table', 'version': '1.0', 'confirm': True}
            args = {'path': 'New'}
            assembly = {'project': 'New'}
            extraction = {**assembly, 'table': original.name}
            project = projects / 'New'
            source = project / 'src' / 'table'
            game = source / 'gamedata.json'
            manifest = project / 'vpx-project.toml'
            candidate = project / 'build' / 'Generated Table.vpx'
            receipt = candidate.with_name('provenance.json')

            def check(state, status=None):
                report = client.call('vpx_project_check', args)
                assert report['build_state'] == state, report
                if status:
                    assert report['status'] == status, report
                assert not report['runtime_tested']
                return report

            client.call('vpx_project_init', {**init, 'confirm': False}, expect_error=True)
            assert not project.exists()
            project.mkdir()
            keep = project / 'notes.txt'
            keep.write_bytes(b'keep')
            client.call('vpx_project_init', init)
            client.call('vpx_project_init', init, expect_error=True)
            assert not source.exists() and keep.read_bytes() == b'keep'
            assert check('missing_source', 'incomplete')['lifecycle'] == 'initialized'
            client.call('vpx_project_assemble', assembly, expect_error=True)
            source.mkdir(parents=True)
            blocked = source / 'keep.txt'
            blocked.write_bytes(b'keep')
            client.call('vpx_project_extract', extraction, expect_error=True)
            assert blocked.read_bytes() == b'keep'
            blocked.unlink()
            source.rmdir()
            client.call('vpx_project_extract', extraction)
            client.call('vpx_project_extract', extraction, expect_error=True)
            assert check('missing_build', 'incomplete')['lifecycle'] == 'extracted'
            roundtrip_args = {**extraction, 'repeat_assembly': True}
            roundtrip = client.call('vpx_project_roundtrip', roundtrip_args)
            assert roundtrip['schema_version'] == 2, roundtrip
            assert roundtrip['source_matches_fresh_extraction']['exact_match'], roundtrip
            assert roundtrip['reextraction_matches_source_snapshot']['exact_match'], roundtrip
            assert roundtrip['known_serialization_changes'] == [
                'vpxtool_0_40_6_1072_empty_custom_info_tags'], roundtrip
            assert roundtrip['unclassified_native_stream_changes_total'] == 0, roundtrip
            repeat = roundtrip['repeated_assembly']
            assert repeat['reextracted_trees']['exact_match'], repeat
            assert repeat['comparison']['native']['total_changed_streams'] == 0, repeat
            measured = repeat['comparison']['evidence']
            if not measured['exact_file_match']:
                assert measured['raw_container_encoding_unassessed'], measured
                assert any(row['categories'] == ['metadata'] and row['created_changed']
                           for row in measured['storage_changes']), measured
            assert not candidate.exists() and not receipt.exists()

            script = source / 'script.vbs'
            embedded_before = script.read_bytes()
            dropped = source / 'ignored-by-vpxtool.txt'
            script.write_bytes(b'Const GeneratedEvidence = 1\r\n')
            dropped.write_bytes(b'generated source-only file')
            try:
                changed = client.call('vpx_project_roundtrip', extraction)
                assert changed['semantic_drift_detected'], changed
                assert changed['preservation']['game_data']['semantic_tags'] == ['CODE'], changed
                tree = changed['reextraction_matches_source_snapshot']
                assert tree['removed_entries'] == 1, tree
                assert any(row['path'] == dropped.name and row['change'] == 'removed'
                           for row in tree['differences']), tree
                assert changed['repeated_assembly'] is None
                assert not list(project.glob('.vpx-project-roundtrip-*'))
            finally:
                script.write_bytes(embedded_before)
                dropped.unlink()
            valid_json = game.read_bytes()
            script_bytes = script.read_bytes()
            script.unlink()
            check('invalid_source', 'failed')
            script.write_bytes(script_bytes)
            game.write_bytes(b'{invalid')
            check('invalid_source', 'failed')
            client.call('vpx_project_assemble', assembly, expect_error=True)
            assert not receipt.exists() and not candidate.exists()
            assert not list(project.glob('.vpx-project-assemble-*'))
            game.write_bytes(valid_json)
            client.call('vpx_project_assemble', assembly)
            client.call('vpx_project_assemble', assembly, expect_error=True)
            check('verified', 'passed')
            build_bytes, receipt_bytes = candidate.read_bytes(), receipt.read_bytes()
            original_manifest = manifest.read_bytes()
            git_dir = project / '.git'
            git_dir.mkdir()
            head = git_dir / 'HEAD'
            head.write_text('a' * 40, encoding='ascii')
            assert 'git_revision_changed' in check('stale_build', 'failed')['provenance']['issues']
            head.unlink()
            git_dir.rmdir()

            game.write_bytes(b'{invalid')
            check('invalid_source', 'failed')
            game.write_bytes(valid_json + b' ')
            assert 'source_changed' in check('stale_build', 'failed')['provenance']['issues']
            game.write_bytes(valid_json)
            extra = source / 'new.txt'
            extra.touch()
            check('stale_build', 'failed')
            extra.unlink()
            game.unlink()
            check('invalid_source', 'failed')
            game.write_bytes(valid_json)
            manifest.write_bytes(original_manifest + b'\n# different bytes\n')
            assert 'manifest_changed' in check('stale_build', 'failed')['provenance']['issues']
            manifest.write_bytes(original_manifest)
            altered_receipt = json.loads(receipt_bytes)
            altered_receipt['evidence']['project_name'] = 'Edited'
            receipt.write_text(json.dumps(altered_receipt), encoding='utf-8')
            assert 'provenance_invalid' in check('unknown_provenance', 'failed')['provenance']['issues']
            receipt.unlink()
            assert 'provenance_missing' in check('unknown_provenance', 'failed')['provenance']['issues']
            receipt.write_bytes(receipt_bytes)
            candidate.write_bytes(b'invalid')
            assert 'output_changed' in check('invalid_build', 'failed')['provenance']['issues']
            candidate.write_bytes(build_bytes)
            check('verified', 'passed')

            deployed = tables / 'Installed' / 'Variant.vpx'
            deployed.parent.mkdir()
            deployed.write_bytes(build_bytes)
            profile = {'id': 'cabinet', 'player_build': 7328, 'platform': 'windows',
                       'application_root': 'app', 'preferences_root': 'preferences'}
            request = {**args, 'profile': profile, 'deployed_table': 'Installed/Variant.vpx'}

            def deployment(**kwargs):
                return client.call('vpx_project_deployment_status', {**request, **kwargs})

            initial = deployment()
            assert initial['status'] == 'recorded' and initial['record']['selected']['origin'] == 'embedded', initial
            expect = {'expected_deployment_sha256': initial['deployment_sha256']}
            assert deployment(**expect)['status'] == 'verified'
            folder = deployed.with_name('Installed.vbs')
            folder.write_bytes(b"' folder\r\n")
            folder_result = deployment(**expect)
            assert folder_result['status'] == 'stale' and folder_result['record']['selected']['origin'] == 'folder_name'
            reviewed_folder = {'expected_deployment_sha256': folder_result['deployment_sha256']}
            sibling = deployed.with_name('Other.vpx')
            sibling.write_bytes(build_bytes)
            shared = deployment(**reviewed_folder)
            assert shared['status'] == 'stale' and shared['scripts']['shared_folder_override'], shared
            assert shared['build_status'] == 'passed'
            sibling.unlink()
            assert deployment(**reviewed_folder)['status'] == 'verified'
            external = deployed.with_suffix('.vbs')
            external.write_bytes(b'PlaySound "example"\r\n')
            selected = deployment()
            assert selected['status'] == 'recorded' and selected['record']['selected']['origin'] == 'table_name'
            assert selected['scripts']['conflicting_overrides'] and selected['scripts']['embedded_shadowed']
            script_args = {'path': request['deployed_table']}
            prior = selected['scripts']
            previous = {'embedded_sha256': prior['embedded']['sha256'],
                        'inventory_sha256': prior['inventory_sha256'], 'selected': prior['selected']}
            legacy = client.call('vpx_resolve_active_script', {
                **script_args, 'profile': profile, 'previous': previous})['comparison']
            assert legacy['search_policy_changed'] is None and legacy['table_changed'] is None, legacy
            assert not legacy['inventory_changed'] and not legacy['effective_bytes_changed'], legacy
            previous.update(table_sha256=prior['table_fingerprint']['sha256'],
                            search_policy_sha256=prior['search_policy_sha256'])
            compared = client.call('vpx_resolve_active_script', {
                **script_args, 'profile': {**profile, 'id': 'alternate'}, 'previous': previous})['comparison']
            assert compared['search_policy_changed'] and not compared['table_changed'], compared
            assert not compared['effective_bytes_changed'], compared
            read = client.call('vpx_read_script_page', {**script_args, 'effective_profile': profile})
            assert read['lines'][0]['text'] == 'PlaySound "example"'
            assert client.call('vpx_read_script_page', script_args)['total_lines'] == 0
            dependencies = client.call('vpx_analyze_script_dependencies', {
                **script_args, 'effective_profile': profile})
            assert dependencies['entries'][0]['literal'] == 'example', dependencies
            external.write_bytes(b"' non-UTF-8: \x80")
            modified = deployment(expected_deployment_sha256=selected['deployment_sha256'])
            assert modified['status'] == 'stale' and not modified['record']['selected']['identity']['utf8']
            external.unlink()
            assert deployment()['record']['selected']['origin'] == 'folder_name'
            old = {**profile, 'player_build': 2051, 'preferences_root': None}
            assert deployment(profile=old)['record']['selected']['origin'] == 'embedded'
            configured = app / 'scripts' / external.name
            configured.write_bytes(b'')
            assert deployment(profile=old)['record']['selected']['identity']['bytes'] == 0
            configured.unlink()
            folder.unlink()
            assert deployment(**expect)['status'] == 'verified'
            assert deployment(profile={**profile, 'preferences_root': 'omitted'})['status'] == 'incomplete'
            assert deployment(profile={**profile, 'player_build': 9999})['status'] == 'incomplete'
            assert deployment(profile={**profile, 'id': 'alternate'}, **expect)['status'] == 'stale'
            unavailable = deployment(deployed_table='Installed/Missing.vpx')
            assert unavailable['status'] == 'incomplete' and 'deployment_table_unavailable' in unavailable['issues']
            renamed = deployed.with_name('Renamed.vpx')
            deployed.rename(renamed)
            assert deployment(deployed_table='Installed/Renamed.vpx', **expect)['status'] == 'stale'
            client.call('vpx_project_deployment_status', {**request, 'deployed_table': '../outside.vpx'},
                        expect_error=True)
            check_roundtrip_1080(client, vpxtool, tables, projects, source)
        finally:
            client.close()
        assert digest(original) == original_hash and receipt.read_bytes() == receipt_bytes
        assert candidate.read_bytes() == build_bytes
    print('PASS: project initialization, extraction, receipt drift, and separate effective script deployment')


def check_roundtrip_1080(client, vpxtool, tables, projects, generated_source):
    modern_source = tables.parent / 'generated-1080'
    shutil.copytree(generated_source, modern_source)
    (modern_source / 'version.txt').write_bytes(b'1080')
    table = tables / 'Generated 1080.vpx'
    subprocess.run([vpxtool, 'assemble', str(modern_source), str(table)], check=True, timeout=120)
    base = digest(table)
    client.call('vpx_project_init', {'path': 'Modern', 'name': 'Modern', 'version': '1', 'confirm': True})
    request = {'project': 'Modern', 'table': table.name}
    client.call('vpx_project_extract', request)
    report = client.call('vpx_project_roundtrip', {**request, 'repeat_assembly': True})
    assert report['native_comparison']['original_version'] == '10.8', report
    assert report['native_comparison']['total_changed_streams'] == 0, report
    assert report['known_serialization_changes'] == [], report
    assert report['reextraction_matches_source_snapshot']['exact_match'], report
    assert report['repeated_assembly']['reextracted_trees']['exact_match'], report
    assert report['vpxtool_executable']['sha256'] == digest(pathlib.Path(vpxtool)), report
    assert not (projects / 'Modern' / 'build').exists()
    assert digest(table) == base
    print('PASS: GT-04 repeated VPX assembly and preservation evidence for generated 1072 and 1080')


def check_environment_diagnostics(server):
    """Verify --doctor works before normal server startup and emits no paths."""
    with tempfile.TemporaryDirectory(prefix='vpx-doctor-smoke-') as directory:
        root = pathlib.Path(directory)
        env = dict(os.environ)
        for key in ('VPX_TABLES_ROOT', 'VPX_OUTPUT_ROOT',
                    'VPX_TOOL_PROFILES', 'VPX_ENABLE_MCP_WRITES', 'VPX_ENABLE_SOURCE_WRITES'):
            env.pop(key, None)
        env.update({'VPX_TABLES_ROOT': str(root), 'VPX_TOOL_PROFILES': 'full'})
        valid = subprocess.run([server, '--doctor'], env=env, capture_output=True,
                               text=True, encoding='utf-8', timeout=20)
        assert valid.returncode == 0, valid.stderr
        report = json.loads(valid.stdout)
        assert report['schema_version'] == 1 and report['ready_for_server'], report
        assert next(c for c in report['checks'] if c['name'] == 'VPXTOOL_EMBEDDED')['version']
        assert str(root) not in valid.stdout and server not in valid.stdout

        invalid_env = dict(env)
        invalid_env.pop('VPX_TABLES_ROOT')
        invalid_env['VPX_TOOL_PROFILES'] = 'runtime'
        invalid = subprocess.run([server, '--doctor'], env=invalid_env, capture_output=True,
                                 text=True, encoding='utf-8', timeout=20)
        assert invalid.returncode == 0, invalid.stderr
        report = json.loads(invalid.stdout)
        assert not report['ready_for_server'], report
        codes = {check['code'] for check in report['checks']}
        assert {'TABLE_ROOT_UNSET', 'TOOL_PROFILE_INVALID'} <= codes
        assert 'project' not in invalid.stdout

        missing_root_write_env = {**invalid_env, 'VPX_ENABLE_MCP_WRITES': '1',
                                 'VPX_ENABLE_SOURCE_WRITES': '1'}
        missing_root_writes = subprocess.run([server, '--doctor'], env=missing_root_write_env,
                                           capture_output=True, text=True, encoding='utf-8',
                                           timeout=20)
        report = json.loads(missing_root_writes.stdout)
        assert not report['source_writes_ready'] and any(
           c['code'] == 'TABLE_ROOT_REQUIRED_FOR_WRITES' for c in report['checks']), report

        write_env = {**env, 'VPX_ENABLE_MCP_WRITES': '1', 'VPX_ENABLE_SOURCE_WRITES': '1'}
        unavailable_backup = subprocess.run([server, '--doctor'], env=write_env,
                                            capture_output=True, text=True, encoding='utf-8',
                                            timeout=20)
        report = json.loads(unavailable_backup.stdout)
        assert report['ready_for_server'] and not report['source_writes_ready'], report
        assert any(c['code'] == 'BACKUP_ROOT_INVALID' for c in report['checks']), report
        extra = subprocess.run([server, '--doctor', 'extra'], env=env, capture_output=True,
                               text=True, encoding='utf-8', timeout=20)
        assert extra.returncode != 0 and not extra.stdout, extra
    print('PASS: startup-independent environment diagnostics, stable codes, path redaction and write readiness')


def check_local_apply(server, vpxtool):
    """Exercise the actual release executable, not only internal Rust functions."""
    with tempfile.TemporaryDirectory(prefix='vpx-edit-smoke-') as directory:
        base = pathlib.Path(directory)
        root = base / 'source'
        output = base / 'output'
        root.mkdir()
        output.mkdir()
        table = root / 'Fixture.vpx'
        script = table.with_suffix('.vbs')
        subprocess.run([vpxtool, 'new', str(table)], check=True, timeout=120)
        script.write_bytes(b'Option Explicit\r\nConst TestValue = 1\r\n')
        subprocess.run([vpxtool, 'importvbs', str(table)], check=True, timeout=120)
        script.unlink()
        before = digest(table)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPX_OUTPUT_ROOT': str(output),
               'VPX_TOOL_PROFILES': 'full'}
        env.pop('VPX_ENABLE_WRITES', None)
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'apply-smoke', 'version': '1'}})
            assert 'result' in init
            client.send({'method': 'notifications/initialized'})
            plan = client.call('vpx_plan_script_edit', {'path': table.name,
                'edit': {'expected_source_sha256': before,
                         'old_text': 'TestValue = 1', 'new_text': 'TestValue = 2'}})
            assert client.call('vpx_validate_change_plan', {'path': table.name,
                'plan': plan})['plan_id'] == plan['plan_id']
            bad = client.call('vpx_plan_script_edit', {'path': table.name,
                'edit': {'expected_source_sha256': before,
                         'old_text': 'Const TestValue = 1', 'new_text': 'Sub ('}})
            settings = client.call('vpx_get_table_settings', {'path': table.name})
            old_friction = settings['friction']
            new_friction = 0.25 if old_friction != 0.25 else 0.5
            physics = client.call('vpx_plan_table_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'property': 'friction',
                'expected_value': old_friction, 'new_value': new_friction}})
            operations = [{'kind': 'table_property', 'plan': physics},
                          {'kind': 'script', 'plan': plan}]
            batch = client.call('vpx_plan_batch', {'path': table.name, 'operations': operations})
            assert client.call('vpx_validate_batch_plan', {'path': table.name, 'plan': batch})['plan_id'] == batch['plan_id']
            changeset = client.call('vpx_changeset_create', {
                'path': table.name, 'description': 'Reviewed script and physics changes', 'plan': batch})
            summary = client.call('vpx_changeset_inspect', {'changeset': changeset})
            assert summary['changeset_id'] == changeset['changeset_id']
            assert summary['operations'] == ['table_property', 'script'] and not summary['apply_enabled']
            validation = client.call('vpx_changeset_validate', {'path': table.name, 'changeset': changeset})
            assert validation['status'] == 'matches_current_source_and_inputs_preview_only'
            old_elasticity = settings['elasticity']
            new_elasticity = 0.6 if old_elasticity != 0.6 else 0.7
            independent_physics = client.call('vpx_plan_table_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'property': 'elasticity',
                'expected_value': old_elasticity, 'new_value': new_elasticity}})
            independent_batch = client.call('vpx_plan_batch', {'path': table.name, 'operations': [
                {'kind': 'script', 'plan': plan},
                {'kind': 'table_property', 'plan': independent_physics}]})
            independent_changeset = client.call('vpx_changeset_create', {
                'path': table.name, 'description': 'Independent elasticity contribution',
                'plan': independent_batch})
            merge = client.call('vpx_merge_analyze', {
                'path': table.name, 'left_changeset': changeset,
                'right_changeset': independent_changeset})
            assert merge['status'] == 'compatible' and merge['conflict_count'] == 0, merge
            assert merge['deduplicated_operations'] == 1 and merge['combined_plan_id'], merge
            merge_plan = client.call('vpx_merge_plan', {
                'path': table.name, 'description': 'Reviewed combined contribution',
                'left_changeset': changeset, 'right_changeset': independent_changeset})
            merge_validation = client.call('vpx_merge_validate', {
                'path': table.name, 'merge_plan': merge_plan})
            assert merge_validation['status'] == 'matches_current_common_base_preview_only', merge_validation

            conflict_value = 0.5 if old_friction not in (0.5, new_friction) else 0.7
            conflicting_physics = client.call('vpx_plan_table_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'property': 'friction',
                'expected_value': old_friction, 'new_value': conflict_value}})
            conflicting_batch = client.call('vpx_plan_batch', {'path': table.name, 'operations': [
                {'kind': 'script', 'plan': plan},
                {'kind': 'table_property', 'plan': conflicting_physics}]})
            conflicting_changeset = client.call('vpx_changeset_create', {
                'path': table.name, 'description': 'Conflicting friction contribution',
                'plan': conflicting_batch})
            conflict_report = client.call('vpx_merge_analyze', {
                'path': table.name, 'left_changeset': changeset,
                'right_changeset': conflicting_changeset})
            assert conflict_report['status'] == 'blocked' and conflict_report['conflict_count'] == 1, conflict_report
            client.call('vpx_changeset_reverse', {'path': table.name, 'changeset': changeset}, expect_error=True)
            client.call('vpx_changeset_apply', {
                'path': table.name, 'output_name': 'Disabled.vpx', 'changeset': changeset,
                'expected_changeset_id': changeset['changeset_id'],
                'confirm_apply': True, 'ttl_seconds': 600,
            }, expect_error=True)
            tampered_changeset = {**changeset, 'description': 'Tampered description'}
            client.call('vpx_changeset_inspect', {'changeset': tampered_changeset}, expect_error=True)
            client.call('vpx_plan_batch', {'path': table.name, 'operations': [operations[0], operations[0]]}, expect_error=True)
            bad_batch = client.call('vpx_plan_batch', {'path': table.name, 'operations': [
                operations[0], {'kind': 'script', 'plan': bad}]})
        finally:
            client.close()
        manifest = base / 'reviewed.json'
        manifest.write_text(json.dumps(plan), encoding='utf-8')
        cmd = [server, '--approve-reviewed-plan', str(manifest), 'Edited.vpx', plan['plan_id'], '600']
        def run(command, environment):
            return subprocess.run(command, env=environment, capture_output=True,
                                  text=True, encoding='utf-8', timeout=140)
        denied = run(cmd, env)
        assert denied.returncode != 0 and not list(output.iterdir()), denied
        allowed = {**env, 'VPX_ENABLE_WRITES': '1'}
        wrong_id = run([*cmd[:-2], '0' * 64, '600'], allowed)
        assert wrong_id.returncode != 0 and not list(output.iterdir()), wrong_id
        approved = run(cmd, allowed)
        assert approved.returncode == 0, approved.stderr
        approval = json.loads(approved.stdout)
        txn = approval['transaction_id']
        assert approval['status'] == 'approved' and not (output / 'Edited.vpx').exists()
        apply_cmd = [server, '--apply-transaction', txn]
        denied = run(apply_cmd, env)
        assert denied.returncode != 0, denied
        successful = run(apply_cmd, allowed)
        assert successful.returncode == 0, successful.stderr
        published = json.loads(successful.stdout)
        assert published['status'] == 'published'
        receipt = published['receipt']
        target = output / 'Edited.vpx'
        assert receipt['source']['sha256'] == before and receipt['output']['sha256'] == digest(target)
        assert receipt['mac_verified'] and receipt['source_unchanged'] and not receipt['runtime_tested']
        assert receipt['script_parse_status'] == 'no_parser_error_reported'
        assert receipt['script_sha256'] == plan['proposed_script_sha256']
        status = run([server, '--transaction-status', txn], env)
        assert status.returncode == 0 and json.loads(status.stdout) == published, status
        inspected = run([server, '--inspect-transaction', txn], env)
        assert inspected.returncode == 0, inspected.stderr
        evidence = json.loads(inspected.stdout)
        assert evidence['recorded_status'] == 'published'
        assert evidence['matches_prepublication_candidate'] and evidence['matches_recorded_receipt']
        assert evidence['mac_verified'] and evidence['script_matches_plan'] and evidence['source_matches_approved']
        replay = run(apply_cmd, allowed)
        assert replay.returncode != 0 and digest(target) == receipt['output']['sha256'], replay
        collision = run(cmd, allowed)
        assert collision.returncode != 0, collision
        discard_cmd = [server, '--approve-reviewed-plan', str(manifest), 'Discard.vpx', plan['plan_id'], '600']
        approved = run(discard_cmd, allowed)
        assert approved.returncode == 0, approved.stderr
        discard_id = json.loads(approved.stdout)['transaction_id']
        discarded = run([server, '--discard-transaction', discard_id], allowed)
        assert discarded.returncode == 0 and json.loads(discarded.stdout)['status'] == 'discarded', discarded
        assert run([server, '--apply-transaction', discard_id], allowed).returncode != 0
        manifest.write_text(json.dumps(bad), encoding='utf-8')
        approved = run([server, '--approve-reviewed-plan', str(manifest), 'Invalid.vpx', bad['plan_id'], '600'], allowed)
        assert approved.returncode == 0, approved.stderr
        bad_id = json.loads(approved.stdout)['transaction_id']
        syntax = run([server, '--apply-transaction', bad_id], allowed)
        assert syntax.returncode != 0 and 'parser error' in syntax.stderr, syntax
        failed = run([server, '--transaction-status', bad_id], env)
        assert failed.returncode == 0 and json.loads(failed.stdout)['status'] == 'failed', failed
        # A later failing step must not publish an earlier successful change.
        manifest.write_text(json.dumps(bad_batch), encoding='utf-8')
        approved = run([server, '--approve-reviewed-plan', str(manifest), 'FailedBatch.vpx', bad_batch['plan_id'], '600'], allowed)
        assert approved.returncode == 0, approved.stderr
        failed_batch_id = json.loads(approved.stdout)['transaction_id']
        failed_batch = run([server, '--apply-transaction', failed_batch_id], allowed)
        assert failed_batch.returncode != 0 and 'parser error' in failed_batch.stderr, failed_batch
        assert not (output / 'FailedBatch.vpx').exists()
        assert set(output.iterdir()) == {target, output / '.vpx-mcp-transactions'}
        manifest.write_text(json.dumps(batch), encoding='utf-8')
        approved = run([server, '--approve-reviewed-plan', str(manifest), 'Batch.vpx', batch['plan_id'], '600'], allowed)
        assert approved.returncode == 0, approved.stderr
        batch_id = json.loads(approved.stdout)['transaction_id']
        applied_batch = run([server, '--apply-transaction', batch_id], allowed)
        assert applied_batch.returncode == 0, applied_batch.stderr
        batch_receipt = json.loads(applied_batch.stdout)['receipt']
        batch_target = output / 'Batch.vpx'
        assert batch_receipt['all_operations_readback'] and len(batch_receipt['steps']) == 2
        assert batch_receipt['output']['sha256'] == digest(batch_target)
        assert [step['reviewed_plan_id'] for step in batch_receipt['steps']] == [physics['plan_id'], plan['plan_id']]
        evidence = run([server, '--inspect-transaction', batch_id], env)
        assert evidence.returncode == 0 and json.loads(evidence.stdout)['batch_matches_plan']
        assert run([server, '--apply-transaction', batch_id], allowed).returncode != 0
        assert set(output.iterdir()) == {target, batch_target, output / '.vpx-mcp-transactions'}
        assert digest(table) == before and set(root.iterdir()) == {table}
        # Independently read the published script over the unchanged read-only MCP interface.
        verifier = Client(server, {**env, 'VPX_TABLES_ROOT': str(output)})
        try:
            init = verifier.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'verify-smoke', 'version': '1'}})
            assert 'result' in init
            verifier.send({'method': 'notifications/initialized'})
            result = verifier.call('vpx_read_script_page', {'path': target.name})
            assert any(row['text'] == 'Const TestValue = 2' for row in result['lines']), result
            result = verifier.call('vpx_read_script_page', {'path': batch_target.name})
            assert any(row['text'] == 'Const TestValue = 2' for row in result['lines']), result
            assert verifier.call('vpx_get_table_settings', {'path': batch_target.name})['friction'] == new_friction
        finally:
            verifier.close()
        changeset_output = base / 'changeset-output'
        reverse_output = base / 'reverse-output'
        changeset_output.mkdir()
        reverse_output.mkdir()
        apply_client = Client(server, {**env, 'VPX_ENABLE_WRITES': '1',
                                       'VPX_OUTPUT_ROOT': str(changeset_output)})
        try:
            init = apply_client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'changeset-apply-smoke', 'version': '1'}})
            assert 'result' in init
            apply_client.send({'method': 'notifications/initialized'})
            applied = apply_client.call('vpx_changeset_apply', {
                'path': table.name, 'output_name': table.name, 'changeset': changeset,
                'expected_changeset_id': changeset['changeset_id'],
                'confirm_apply': True, 'ttl_seconds': 600,
            })
            assert applied['status'] == 'published' and applied['receipt']['all_operations_readback'], applied
            candidate = changeset_output / table.name
            assert applied['receipt']['output']['sha256'] == digest(candidate)
            assert digest(table) == before
        finally:
            apply_client.close()
        reverse_client = Client(server, {**env, 'VPX_TABLES_ROOT': str(changeset_output),
                                         'VPX_OUTPUT_ROOT': str(reverse_output),
                                         'VPX_ENABLE_WRITES': '1'})
        try:
            init = reverse_client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'changeset-reverse-smoke', 'version': '1'}})
            assert 'result' in init
            reverse_client.send({'method': 'notifications/initialized'})
            inverse = reverse_client.call('vpx_changeset_reverse', {
                'path': table.name, 'changeset': changeset})
            inverse_validation = reverse_client.call('vpx_changeset_validate', {
                'path': table.name, 'changeset': inverse})
            assert inverse_validation['status'] == 'matches_current_source_and_inputs_preview_only'
            restored_status = reverse_client.call('vpx_changeset_apply', {
                'path': table.name, 'output_name': 'Restored.vpx', 'changeset': inverse,
                'expected_changeset_id': inverse['changeset_id'],
                'confirm_apply': True, 'ttl_seconds': 600,
            })
            assert restored_status['status'] == 'published', restored_status
            restored = reverse_output / 'Restored.vpx'
            assert restored_status['receipt']['output']['sha256'] == digest(restored)
        finally:
            reverse_client.close()
        restored_client = Client(server, {**env, 'VPX_TABLES_ROOT': str(reverse_output)})
        try:
            init = restored_client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'changeset-readback-smoke', 'version': '1'}})
            assert 'result' in init
            restored_client.send({'method': 'notifications/initialized'})
            result = restored_client.call('vpx_read_script_page', {'path': 'Restored.vpx'})
            assert any(row['text'] == 'Const TestValue = 1' for row in result['lines']), result
            assert restored_client.call('vpx_get_table_settings', {'path': 'Restored.vpx'})['friction'] == old_friction
        finally:
            restored_client.close()
        merge_output = base / 'merge-output'
        merge_output.mkdir()
        merge_client = Client(server, {**env, 'VPX_ENABLE_WRITES': '1',
                                       'VPX_OUTPUT_ROOT': str(merge_output)})
        try:
            init = merge_client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'merge-smoke', 'version': '1'}})
            assert 'result' in init
            merge_client.send({'method': 'notifications/initialized'})
            merge_client.call('vpx_merge_apply', {
                'path': table.name, 'output_name': 'Merged.vpx', 'merge_plan': merge_plan,
                'expected_merge_id': '0' * 64, 'confirm_apply': True, 'ttl_seconds': 600,
            }, expect_error=True)
            merged_status = merge_client.call('vpx_merge_apply', {
                'path': table.name, 'output_name': 'Merged.vpx', 'merge_plan': merge_plan,
                'expected_merge_id': merge_plan['merge_id'],
                'confirm_apply': True, 'ttl_seconds': 600,
            })
            assert merged_status['status'] == 'published', merged_status
            candidate_validation = merge_client.call('vpx_merge_validate_candidate', {
                'path': table.name, 'candidate_path': 'Merged.vpx', 'merge_plan': merge_plan})
            assert candidate_validation['matches_rebuilt_candidate'], candidate_validation
            assert candidate_validation['status'] == 'matches_independently_rebuilt_candidate'
            assert digest(table) == before
        finally:
            merge_client.close()
    print('PASS: local and changeset approvals, merge execution, candidate rebuild, verified reversal and recovery')


def check_external_asset_inspection(server, vpxtool):
    """Exercise the real worker with valid, malformed and out-of-root media."""
    with tempfile.TemporaryDirectory(prefix='vpx-asset-smoke-') as directory:
        base = pathlib.Path(directory)
        tables = base / 'tables'
        assets = base / 'assets'
        tables.mkdir()
        assets.mkdir()
        def chunk(tag, data):
            return (struct.pack('>I', len(data)) + tag + data
                    + struct.pack('>I', zlib.crc32(tag + data)))
        png = (b'\x89PNG\r\n\x1a\n'
               + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 1, 8, 2, 0, 0, 0))
               + chunk(b'IDAT', zlib.compress(b'\x00\xff\x00\x00\x00\xff\x00'))
               + chunk(b'IEND', b''))
        samples = b'\x01\x00\x02\x00'
        wav = (b'RIFF' + struct.pack('<I', 36 + len(samples)) + b'WAVEfmt '
               + struct.pack('<IHHIIHH', 16, 1, 1, 44100, 88200, 2, 16)
               + b'data' + struct.pack('<I', len(samples)) + samples)
        altered_png = (png[:8] + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 1, 8, 2, 0, 0, 0))
                       + chunk(b'IDAT', zlib.compress(bytes([0, 0, 255, 0, 0, 255, 0])))
                       + chunk(b'IEND', b''))
        files = {'image.png': png, 'same.png': png, 'altered.png': altered_png,
                 'sound.wav': wav,
                 'bad.png': png[:-5], 'wrong.jpg': png, 'bad.wav': wav[:-1]}
        for name, data in files.items():
            (assets / name).write_bytes(data)
        (base / 'outside.png').write_bytes(png)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(tables), 'VPX_ASSETS_ROOT': str(assets),
               'VPX_TOOL_PROFILES': 'full'}
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'asset-smoke', 'version': '1'}})
            assert 'result' in init, init
            client.send({'method': 'notifications/initialized'})
            image = client.call('vpx_inspect_replacement_asset', {'path': 'image.png'})
            assert image['fingerprint']['sha256'] == hashlib.sha256(png).hexdigest()
            assert image['media']['width'] == 2 and image['media']['height'] == 1
            assert image['media']['format'] == 'png' and not image['media']['transparent_pixels']
            capture = {'camera': 'top', 'render_settings': 'desktop', 'lighting_state': 'GI-on'}
            screenshot = client.call('vpx_compare_screenshots', {
                'original_path': 'image.png', 'modified_path': 'same.png',
                'original_metadata': capture, 'modified_metadata': capture})
            assert screenshot['status'] == 'compared' and screenshot['exact_pixel_match']
            changed = client.call('vpx_compare_screenshots', {
                'original_path': 'image.png', 'modified_path': 'altered.png',
                'original_metadata': capture, 'modified_metadata': capture})
            assert changed['status'] == 'compared' and not changed['exact_pixel_match']
            incomparable = client.call('vpx_compare_screenshots', {
                'original_path': 'image.png', 'modified_path': 'altered.png',
                'original_metadata': capture,
                'modified_metadata': {**capture, 'camera': 'different'}})
            assert incomparable['status'] == 'incomparable_metadata_mismatch'
            client.call('vpx_compare_screenshots', {
                'original_path': '../outside.png', 'modified_path': 'same.png',
                'original_metadata': capture, 'modified_metadata': capture}, expect_error=True)
            sound = client.call('vpx_inspect_replacement_asset', {'path': 'sound.wav'})
            assert sound['payload_sha256'] == hashlib.sha256(samples).hexdigest()
            assert sound['media']['format'] == 'pcm_wav' and sound['media']['sample_frames'] == 2
            for path in ('bad.png', 'wrong.jpg', 'bad.wav', '../outside.png', str(base / 'outside.png')):
                client.call('vpx_inspect_replacement_asset', {'path': path}, expect_error=True)
            assert {p.name: p.read_bytes() for p in assets.iterdir()} == files
            assert not list(tables.iterdir())
        finally:
            client.close()
        env.pop('VPX_ASSETS_ROOT')
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'asset-disabled', 'version': '1'}})
            assert 'result' in init
            client.send({'method': 'notifications/initialized'})
            client.call('vpx_inspect_replacement_asset', {'path': 'image.png'}, expect_error=True)
        finally:
            client.close()
    print('PASS: asset inspection, media validation, root confinement and unchanged files')


def check_source_write(server, vpxtool):
    """Exercise disabled-by-default and explicitly enabled source writes."""
    with tempfile.TemporaryDirectory(prefix='source-write-smoke-') as directory:
        base = pathlib.Path(directory)
        root = base / 'source'
        backups = base / 'backups'
        root.mkdir()
        backups.mkdir()
        table = root / 'Source.vpx'
        subprocess.run([vpxtool, 'new', str(table)], check=True, timeout=120)
        before = digest(table)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPX_OUTPUT_ROOT': str(backups),
               'VPX_TOOL_PROFILES': 'full'}
        for key in ('VPX_ENABLE_MCP_WRITES', 'VPX_ENABLE_SOURCE_WRITES'):
            env.pop(key, None)
        def connect(environment):
            c = Client(server, environment)
            init = c.request('initialize', {'protocolVersion': '2025-11-25',
                'capabilities': {}, 'clientInfo': {'name': 'source-write-smoke', 'version': '1'}})
            assert 'result' in init, init
            c.send({'method': 'notifications/initialized'})
            return c
        client = connect(env)
        try:
            assert not client.call('vpx_get_write_capabilities', {})['source_writes_enabled']
            tools = client.request('tools/list', {})['result']['tools']
            writer = next(t for t in tools if t['name'] == 'vpx_apply_source_edit')
            assert writer['annotations']['readOnlyHint'] is False
            assert writer['annotations']['destructiveHint'] is True
            old = client.call('vpx_get_table_settings', {'path': table.name})['friction']
            new = 0.25 if old != 0.25 else 0.5
            plan = client.call('vpx_plan_table_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'property': 'friction',
                'expected_value': old, 'new_value': new}})
            request = {'path': table.name, 'request': {'plan': plan,
                'reviewed_plan_id': plan['plan_id'], 'confirm_source_write': True}}
            client.call('vpx_apply_source_edit', request, expect_error=True)
            assert digest(table) == before and not list(backups.iterdir())
        finally:
            client.close()
        half_enabled = {**env, 'VPX_ENABLE_MCP_WRITES': '1'}
        client = connect(half_enabled)
        try:
            assert not client.call('vpx_get_write_capabilities', {})['source_writes_enabled']
            client.call('vpx_apply_source_edit', request, expect_error=True)
        finally:
            client.close()
        enabled = {**half_enabled, 'VPX_ENABLE_SOURCE_WRITES': '1'}
        client = connect(enabled)
        try:
            caps = client.call('vpx_get_write_capabilities', {})
            assert caps['source_writes_enabled'] and caps['backup_required']
            denied = {**request, 'request': {**request['request'], 'confirm_source_write': False}}
            client.call('vpx_apply_source_edit', denied, expect_error=True)
            wrong = {**request, 'request': {**request['request'], 'reviewed_plan_id': '0' * 64}}
            client.call('vpx_apply_source_edit', wrong, expect_error=True)
            assert digest(table) == before and not list(backups.iterdir())
            receipt = client.call('vpx_apply_source_edit', request)
            assert receipt['source_replaced'] and receipt['candidate_verified']
            assert receipt['original']['sha256'] == before and receipt['updated']['sha256'] == digest(table)
            backup = backups / receipt['backup_directory']
            assert digest(backup / 'original.vpx') == before
            assert digest(backup / 'candidate.vpx') == digest(table)
            assert (backup / 'prepublication.json').is_file()
            assert client.call('vpx_get_table_settings', {'path': table.name})['friction'] == new
            client.call('vpx_apply_source_edit', request, expect_error=True)
            assert digest(table) == receipt['updated']['sha256']
            assert set(root.iterdir()) == {table}
            assert set(backups.iterdir()) == {backup}
            page = client.call('vpx_list_backups', {'path': table.name, 'query': {'limit': 1}})
            assert page['total_matching'] == 1 and page['entries'][0]['root_bound']
            info = client.call('vpx_inspect_backup', {'path': table.name, 'backup_directory': backup.name})
            assert info['restore_eligible'] and info['current_relation'] == 'matches_candidate'
            assert info['original_mac_verified'] and info['candidate_mac_verified']
            client.call('vpx_inspect_backup', {'path': table.name, 'backup_directory': '../outside'}, expect_error=True)
            restore = {'path': table.name, 'request': {'backup_directory': backup.name,
                'expected_current_sha256': receipt['updated']['sha256'],
                'expected_backup_sha256': before, 'confirm_restore': True}}
            denied = {**restore, 'request': {**restore['request'], 'confirm_restore': False}}
            client.call('vpx_restore_backup', denied, expect_error=True)
            wrong = {**restore, 'request': {**restore['request'], 'expected_current_sha256': '0' * 64}}
            client.call('vpx_restore_backup', wrong, expect_error=True)
            assert digest(table) == receipt['updated']['sha256']
        finally:
            client.close()
        client = connect(env)
        try:
            assert client.call('vpx_inspect_backup', {'path': table.name, 'backup_directory': backup.name})['restore_eligible']
            client.call('vpx_restore_backup', restore, expect_error=True)
        finally:
            client.close()
        client = connect(enabled)
        try:
            recovered = client.call('vpx_restore_backup', restore)
            assert recovered['mac_verified'] and recovered['restored']['sha256'] == before == digest(table)
            assert client.call('vpx_get_table_settings', {'path': table.name})['friction'] == old
            client.call('vpx_restore_backup', restore, expect_error=True)
            undo_id = recovered['backup_directory']
            undo_info = client.call('vpx_inspect_backup', {'path': table.name, 'backup_directory': undo_id})
            assert undo_info['restore_eligible']
            redo = {'path': table.name, 'request': {'backup_directory': undo_id,
                'expected_current_sha256': before, 'expected_backup_sha256': receipt['updated']['sha256'],
                'confirm_restore': True}}
            redone = client.call('vpx_restore_backup', redo)
            assert redone['restored']['sha256'] == receipt['updated']['sha256'] == digest(table)
            page = client.call('vpx_list_backups', {'path': table.name, 'query': {'limit': 1}})
            assert page['total_matching'] == 3 and page['next_index'] == 1
            later = client.call('vpx_list_backups', {'path': table.name, 'query': {'start_index': 1, 'limit': 2}})
            assert len(later['entries']) == 2 and later['next_index'] is None
            assert len({page['entries'][0]['backup_directory'], *[e['backup_directory'] for e in later['entries']]}) == 3
            (backup / 'original.vpx').write_bytes(b'corrupt')
            invalid = client.call('vpx_inspect_backup', {'path': table.name, 'backup_directory': backup.name})
            assert not invalid['original_matches_record'] and not invalid['restore_eligible']
            client.call('vpx_restore_backup', restore, expect_error=True)
            assert digest(table) == receipt['updated']['sha256']
            assert set(root.iterdir()) == {table}
            assert len(list(backups.iterdir())) == 3
            before_append = digest(table)
            count = client.call('vpx_table_summary', {'path': table.name})['stored_game_items']
            create = client.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before_append, 'kind': 'flipper', 'name': 'NewFlipper',
                'x': 100.0, 'y': 200.0}})
            assert create['new_index'] == count and not create['apply_enabled']
            assert client.call('vpx_validate_game_item_plan', {'path': table.name, 'plan': create})['plan_id'] == create['plan_id']
            added = client.call('vpx_apply_source_edit', {'path': table.name, 'request': {
                'plan': create, 'reviewed_plan_id': create['plan_id'], 'confirm_source_write': True}})
            assert added['original']['sha256'] == before_append
            assert client.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == count + 1
            editable = client.call('vpx_get_editable_properties', {'path': table.name, 'index': count})
            assert editable['item_name'] == 'NewFlipper'
            assert {f['property'] for f in editable['fields']} == {
                'flipper_strength', 'flipper_mass', 'flipper_elasticity', 'flipper_friction',
                'flipper_start_angle', 'flipper_end_angle', 'flipper_height', 'flipper_return',
                'flipper_ramp_up', 'flipper_elasticity_falloff', 'center_x', 'center_y'}
            assert all(f['eligible_for_preview'] for f in editable['fields'])
            diff = client.call('vpx_compare_object_fields', {'original': table.name, 'modified': table.name,
                'name': 'NewFlipper'})
            assert diff['selected_fields_compared'] and not diff['raw_stream_changed'] and diff['total_changed_fields'] == 0
            client.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'kind': 'bumper', 'name': 'newflipper',
                'x': 100.0, 'y': 200.0}}, expect_error=True)
            recovered = client.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': added['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before_append, 'confirm_restore': True}})
            assert recovered['restored']['sha256'] == before_append == digest(table)
            assert client.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == count
        finally:
            client.close()
    print('PASS: source writes, backups, verified restore/redo, disabled writes, pagination and corrupt backup refusal')


def check_structural_authoring(server, vpxtool):
    """New table, multiple object kinds, source removal and reversible recovery."""
    with tempfile.TemporaryDirectory(prefix='structural-smoke-') as directory:
        base = pathlib.Path(directory)
        root, backups = base / 'tables', base / 'backups'
        root.mkdir()
        backups.mkdir()
        assets = base / 'assets'
        assets.mkdir()
        def chunk(tag, data):
            return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data))
        png = (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 1, 8, 2, 0, 0, 0))
               + chunk(b'IDAT', zlib.compress(b'\x00\xff\x00\x00\x00\xff\x00')) + chunk(b'IEND', b''))
        samples = b'\x01\x00\x02\x00'
        wav = (b'RIFF' + struct.pack('<I', 36 + len(samples)) + b'WAVEfmt '
               + struct.pack('<IHHIIHH', 16, 1, 1, 44100, 88200, 2, 16)
               + b'data' + struct.pack('<I', len(samples)) + samples)
        (assets / 'texture.png').write_bytes(png)
        (assets / 'bell.wav').write_bytes(wav)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPX_OUTPUT_ROOT': str(backups),
               'VPX_ASSETS_ROOT': str(assets)}
        env['VPX_TOOL_PROFILES'] = 'full'
        for key in ('VPX_ENABLE_MCP_WRITES', 'VPX_ENABLE_SOURCE_WRITES'):
            env.pop(key, None)
        def connect(e):
            c = Client(server, e)
            init = c.request('initialize', {'protocolVersion': '2025-11-25', 'capabilities': {},
                'clientInfo': {'name': 'structural-smoke', 'version': '1'}})
            assert 'result' in init, init
            c.send({'method': 'notifications/initialized'})
            return c
        req = {'path': 'Blank.vpx', 'request': {'confirm_create': True}}
        c = connect(env)
        try:
            c.call('vpx_create_table', req, expect_error=True)
            assert not list(root.iterdir())
        finally:
            c.close()
        c = connect({**env, 'VPX_ENABLE_MCP_WRITES': '1', 'VPX_ENABLE_SOURCE_WRITES': '1'})
        try:
            c.call('vpx_create_table', {'path': '../escape.vpx', 'request': {'confirm_create': True}}, expect_error=True)
            c.call('vpx_create_table', {'path': 'Blank.vpx', 'request': {'confirm_create': False}}, expect_error=True)
            receipt = c.call('vpx_create_table', req)
            table = root / 'Blank.vpx'
            assert receipt['mac_verified'] and receipt['game_items'] == 0
            assert receipt['output']['sha256'] == digest(table)
            c.call('vpx_create_table', req, expect_error=True)
            assert receipt['output']['sha256'] == digest(table)
            assert not list(backups.iterdir())
            def apply(plan):
                return c.call('vpx_apply_source_edit', {'path': table.name, 'request': {
                    'plan': plan, 'reviewed_plan_id': plan['plan_id'], 'confirm_source_write': True}})
            for index, kind in enumerate(('light', 'plunger', 'spinner', 'gate', 'primitive')):
                name = 'Item' + str(index)
                p = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                    'expected_source_sha256': digest(table), 'kind': kind, 'name': name,
                    'x': 100.0 + index * 20, 'y': 200.0}})
                assert p['new_index'] == index
                apply(p)
                assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == index + 1
            before = digest(table)
            c.call('vpx_plan_remove_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'index': 0, 'expected_name': 'Item0'}}, expect_error=True)
            p = c.call('vpx_plan_remove_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'index': 4, 'expected_name': 'Item4'}})
            assert c.call('vpx_validate_remove_game_item_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            removed = apply(p)
            assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == 4
            c.call('vpx_apply_source_edit', {'path': table.name, 'request': {
                'plan': p, 'reviewed_plan_id': p['plan_id'], 'confirm_source_write': True}}, expect_error=True)
            restored = c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': removed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before, 'confirm_restore': True}})
            assert restored['restored']['sha256'] == before == digest(table)
            assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == 5
            before_textbox = digest(table)
            textbox = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before_textbox, 'kind': 'text_box', 'name': 'SmokeTextBox',
                'x': 500.0, 'y': 500.0}})
            assert textbox['new_index'] == 5
            apply(textbox)
            textbox_properties = c.call('vpx_get_object_properties', {'path': table.name, 'index': 5})
            assert textbox_properties['properties_supported']
            assert textbox_properties['properties']['geometry']['first_corner_backdrop'] == [500.0, 500.0]
            assert textbox_properties['properties']['rendering']['alignment'] == 'left'
            editable = c.call('vpx_get_editable_properties', {'path': table.name, 'index': 5})
            typed = {field['field']: field['eligible_for_preview'] for field in editable['typed_fields']}
            assert all(typed.get(field) for field in (
                'text_box_transparent', 'text_box_font_color', 'text_box_back_color'))
            before_typed_edit = digest(table)
            transparency = next(field for field in editable['typed_fields']
                if field['field'] == 'text_box_transparent')
            typed_plan = c.call('vpx_plan_typed_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before_typed_edit, 'index': 5, 'expected_name': 'SmokeTextBox',
                'field': 'text_box_transparent', 'expected_value': transparency['stored_value'],
                'new_value': not transparency['stored_value']}})
            assert c.call('vpx_validate_typed_property_plan', {
                'path': table.name, 'plan': typed_plan})['plan_id'] == typed_plan['plan_id']
            typed_change = apply(typed_plan)
            assert c.call('vpx_get_object_properties', {'path': table.name, 'index': 5})[
                'properties']['flags']['transparent']
            restored_typed = c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': typed_change['backup_directory'],
                'expected_current_sha256': digest(table),
                'expected_backup_sha256': before_typed_edit, 'confirm_restore': True}})
            assert restored_typed['restored']['sha256'] == before_typed_edit == digest(table)
            duplicate = c.call('vpx_plan_duplicate_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'index': 5, 'expected_name': 'SmokeTextBox',
                'name': 'SmokeTextBoxClone', 'x': 650.0, 'y': 700.0}})
            assert duplicate['kind'] == 'text_box' and duplicate['new_index'] == 6
            apply(duplicate)
            for index, name in [(6, 'SmokeTextBoxClone'), (5, 'SmokeTextBox')]:
                removal = c.call('vpx_plan_remove_game_item', {'path': table.name, 'edit': {
                    'expected_source_sha256': digest(table), 'index': index, 'expected_name': name}})
                apply(removal)
            assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == 5
            for filename, name, kind in [('texture.png', 'Texture', 'image'), ('bell.wav', 'Bell', 'sound')]:
                asset = assets / filename
                before = digest(table)
                edit = {'expected_source_sha256': before, 'asset_name': name,
                    'asset_path': filename, 'expected_asset_sha256': digest(asset)}
                p = c.call('vpx_plan_insert_asset', {'path': table.name, 'edit': edit})
                assert p['asset_kind'] == kind and p['new_index'] == 0
                assert c.call('vpx_validate_insert_asset_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
                original_media = asset.read_bytes()
                asset.write_bytes(b'changed')
                c.call('vpx_validate_insert_asset_plan', {'path': table.name, 'plan': p}, expect_error=True)
                assert digest(table) == before
                asset.write_bytes(original_media)
                added = apply(p)
                assert added['original']['sha256'] == before and added['updated']['sha256'] == digest(table)
                c.call('vpx_plan_insert_asset', {'path': table.name, 'edit': {
                    **edit, 'expected_source_sha256': digest(table), 'asset_name': name.lower()}}, expect_error=True)
                assert digest(asset) == edit['expected_asset_sha256']
            # Bulk media insertion and item append share a reviewed source and
            # deterministic per-catalog offsets. Restore the single publication.
            before = digest(table)
            ops = []
            for filename, name in [('texture.png', 'ExtraTextureA'), ('texture.png', 'ExtraTextureB'), ('bell.wav', 'ExtraBell')]:
                p = c.call('vpx_plan_insert_asset', {'path': table.name, 'edit': {
                    'expected_source_sha256': before, 'asset_name': name, 'asset_path': filename,
                    'expected_asset_sha256': digest(assets / filename)}})
                ops.append({'kind': 'asset_append', 'plan': p})
            item = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'kind': 'kicker', 'name': 'MediaBatchKicker', 'x': 150.0, 'y': 250.0}})
            ops.append({'kind': 'item_append', 'plan': item})
            p = c.call('vpx_plan_batch', {'path': table.name, 'operations': ops})
            assert c.call('vpx_validate_batch_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            changed = apply(p)
            images = c.call('vpx_image_catalog', {'path': table.name})['entries']
            sounds = c.call('vpx_sound_catalog', {'path': table.name})['entries']
            assert [v['name'] for v in images][-2:] == ['ExtraTextureA', 'ExtraTextureB']
            assert sounds[-1]['name'] == 'ExtraBell'
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before, 'confirm_restore': True}})
            assert digest(table) == before
            # Mesh inspection and reviewed installation on an existing primitive.
            obj = assets / 'triangle.obj'
            obj.write_text('v 0 0 1\nv 1 0 1\nv 0 1 1\nvt 0 0\nvt 1 0\nvt 0 1\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\n', encoding='utf-8')
            mesh = c.call('vpx_inspect_mesh_asset', {'path': obj.name})
            assert mesh['fingerprint']['sha256'] == digest(obj)
            assert mesh['vertices'] == 3 and mesh['triangles'] == 1
            c.call('vpx_inspect_mesh_asset', {'path': '../triangle.obj'}, expect_error=True)
            before = digest(table)
            edit = {'expected_source_sha256': before, 'index': 4, 'expected_name': 'Item4',
                    'expected_use_3d_mesh': False, 'mesh_path': obj.name,
                    'expected_mesh_sha256': digest(obj)}
            p = c.call('vpx_plan_primitive_mesh', {'path': table.name, 'edit': edit})
            assert c.call('vpx_validate_primitive_mesh_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            assert digest(table) == before
            changed = apply(p)
            native = c.call('vpx_get_primitive_mesh', {'path': table.name, 'query': {
                'index': 4, 'expected_name': 'Item4', 'expected_source_sha256': digest(table), 'part': 'vertices', 'limit': 2}})
            assert native['summary']['vertex_bytes_sha256'] == mesh['vertex_bytes_sha256']
            assert native['summary']['index_bytes_sha256'] == mesh['index_bytes_sha256']
            assert native['next_start'] == 2 and len(native['vertices']) == 2
            mesh_audit = c.call('vpx_audit_meshes', {'path': table.name, 'query': {'start_index': 4, 'limit': 1, 'expected_source_sha256': digest(table)}})
            assert mesh_audit['page_totals']['inspected_meshes'] == 1 and mesh_audit['page_totals']['mesh_vertices'] == 3
            consistency = c.call('vpx_audit_table_consistency', {'path': table.name, 'query': {'mesh_start': 4, 'expected_source_sha256': digest(table)}})
            assert consistency['source']['sha256'] == digest(table)
            assert consistency['mesh']['page_totals']['inspected_meshes'] >= 1
            assert consistency['mac_verified'] and not consistency['runtime_tested']
            assert 'geometry' in consistency and 'references' in consistency and 'findings' in consistency
            optimization = c.call('vpx_preview_mesh_optimization', {'path': table.name, 'query': {'index': 4, 'expected_name': 'Item4', 'expected_source_sha256': digest(table)}})
            assert optimization['candidate_vertices'] == 3 and optimization['potential_decoded_bytes_saved'] == 0 and not optimization['apply_enabled']
            query = {'index': 4, 'expected_name': 'Item4', 'expected_source_sha256': digest(table), 'part': 'vertices', 'limit': 2}
            first_obj = c.call('vpx_get_primitive_obj_page', {'path': table.name, 'query': query})
            second_obj = c.call('vpx_get_primitive_obj_page', {'path': table.name, 'query': {**query, 'start': first_obj['next_start']}})
            faces_obj = c.call('vpx_get_primitive_obj_page', {'path': table.name, 'query': {**query, 'part': 'triangles'}})
            assert second_obj['next_start'] is None and faces_obj['next_start'] is None
            assert faces_obj['obj_text'].startswith('f ') and first_obj['obj_text'].count('\nv ') == 2
            exported = assets / 'exported.obj'
            exported.write_text(first_obj['obj_text'] + second_obj['obj_text'] + faces_obj['obj_text'], encoding='utf-8')
            assert c.call('vpx_inspect_mesh_asset', {'path': exported.name})['triangles'] == 1
            c.call('vpx_validate_primitive_mesh_plan', {'path': table.name, 'plan': p}, expect_error=True)
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before, 'confirm_restore': True}})
            assert digest(table) == before
            # Ordered authoring with dependencies: import texture, create a
            # material and object, bind both references and a collection.
            # The source is untouched until a single reviewed replacement.
            before = digest(table)
            index = c.call('vpx_table_summary', {'path': table.name})['stored_game_items']
            def step(kind, **edit):
                return {'kind': kind, 'edit': {'expected_source_sha256': before, **edit}}
            steps = [
                step('asset_append', asset_name='SequenceTexture', asset_path='texture.png',
                     expected_asset_sha256=digest(assets / 'texture.png')),
                step('material_append', material={'name': 'SequenceMaterial', 'base_rgb': 0x123456,
                     'is_metal': False, 'shininess': 0.4, 'friction': 0.3, 'elasticity': 0.5}),
                step('geometry_append', name='SequenceWall', geometry={'kind': 'wall', 'points': [
                     {'x': 100.0, 'y': 100.0}, {'x': 200.0, 'y': 100.0}, {'x': 200.0, 'y': 200.0}],
                     'height_bottom': 0.0, 'height_top': 50.0, 'collidable': True}),
                step('object_reference', index=index, expected_name='SequenceWall', field='wall_top_image',
                     expected_value='', new_value='SequenceTexture'),
                step('object_reference', index=index, expected_name='SequenceWall', field='wall_top_material',
                     expected_value='', new_value='SequenceMaterial'),
                step('collection', collection={'name': 'SequenceParts', 'items': ['SequenceWall'],
                     'fire_events': False, 'stop_single_events': False, 'group_elements': False}),
            ]
            edit = {'expected_source_sha256': before, 'steps': steps}
            p = c.call('vpx_plan_authoring_sequence', {'path': table.name, 'edit': edit})
            assert len(p['evidence']) == len(steps) and not p['apply_enabled']
            assert all(a['after_state_sha256'] == b['before_state_sha256'] for a, b in zip(p['evidence'], p['evidence'][1:]))
            assert p['evidence'][-1]['after_state_sha256'] == p['final_state_sha256']
            assert c.call('vpx_validate_authoring_sequence', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            c.call('vpx_plan_authoring_sequence', {'path': table.name, 'edit': {
                **edit, 'steps': [steps[3], *steps[:3], *steps[4:]]}}, expect_error=True)
            tampered = {**p, 'final_state_sha256': '0' * 64}
            c.call('vpx_validate_authoring_sequence', {'path': table.name, 'plan': tampered}, expect_error=True)
            assert digest(table) == before
            changed = apply(p)
            assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == index + 1
            images = c.call('vpx_image_catalog', {'path': table.name})['entries']
            assert images[-1]['name'] == 'SequenceTexture'
            c.call('vpx_validate_authoring_sequence', {'path': table.name, 'plan': p}, expect_error=True)
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before, 'confirm_restore': True}})
            assert digest(table) == before
            # Ordered timer creation and typed interval configuration, followed by reviewed rename.
            before = digest(table)
            index = c.call('vpx_table_summary', {'path': table.name})['stored_game_items']
            steps = [
                {'kind': 'item_append', 'edit': {'expected_source_sha256': before, 'kind': 'timer',
                    'name': 'RoadmapClockUnique', 'x': 100.0, 'y': 200.0}},
                step('typed_property', index=index, expected_name='RoadmapClockUnique',
                     field='timer_interval', expected_value=100, new_value=250),
            ]
            timer_plan = c.call('vpx_plan_authoring_sequence', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'steps': steps}})
            timer_receipt = apply(timer_plan)
            timer_hash = digest(table)
            assert c.call('vpx_get_object_properties', {'path': table.name, 'index': index})['properties']['timer']['interval_ms'] == 250
            rename = c.call('vpx_plan_rename_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': timer_hash, 'index': index, 'expected_name': 'RoadmapClockUnique',
                'new_name': 'RoadmapClockRenamed'}})
            assert c.call('vpx_validate_rename_game_item_plan', {'path': table.name, 'plan': rename})['plan_id'] == rename['plan_id']
            renamed = apply(rename)
            props = c.call('vpx_get_object_properties', {'path': table.name, 'index': index})
            assert props['properties']['timer']['interval_ms'] == 250
            assert props['name'] == 'RoadmapClockRenamed'
            detail = c.call('vpx_get_game_item', {'path': table.name, 'index': index})
            assert detail['item']['index'] == index
            assert detail['item']['name'] == 'RoadmapClockRenamed'
            for receipt, expected in [(renamed, timer_hash), (timer_receipt, before)]:
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': receipt['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': expected, 'confirm_restore': True}})
                assert digest(table) == expected
            # Tail asset removal uses reviewed source backups and exact restoration.
            for kind, name in [('image', 'Texture'), ('sound', 'Bell')]:
                before = digest(table)
                edit = {'expected_source_sha256': before, 'asset_kind': kind, 'index': 0, 'expected_name': name}
                p = c.call('vpx_plan_remove_asset', {'path': table.name, 'edit': edit})
                assert c.call('vpx_validate_remove_asset_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
                removed = apply(p)
                c.call('vpx_validate_remove_asset_plan', {'path': table.name, 'plan': p}, expect_error=True)
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': removed['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': before, 'confirm_restore': True}})
                assert digest(table) == before
            # Assign the imported image to the existing primitive.
            edit = {'expected_source_sha256': digest(table), 'index': 4, 'expected_name': 'Item4',
                'field': 'primitive_image', 'expected_value': '', 'new_value': 'Texture'}
            c.call('vpx_plan_assign_reference', {'path': table.name, 'edit': {
                **edit, 'new_value': 'NoSuchImage'}}, expect_error=True)
            assignment = c.call('vpx_plan_assign_reference', {'path': table.name, 'edit': edit})
            assert c.call('vpx_validate_reference_plan', {'path': table.name, 'plan': assignment})['plan_id'] == assignment['plan_id']
            assigned = apply(assignment)
            assert assigned['updated']['sha256'] == digest(table)
            c.call('vpx_plan_remove_asset', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'asset_kind': 'image', 'index': 0,
                'expected_name': 'Texture'}}, expect_error=True)
            c.call('vpx_validate_reference_plan', {'path': table.name, 'plan': assignment}, expect_error=True)
            # Modern authoring must not silently upgrade the native 1072 template.
            modern = {'name': 'Glass', 'base_rgb': 0x123456, 'glossy_rgb': 0, 'clearcoat_rgb': 0,
                'refraction_tint_rgb': 0xffffff, 'is_metal': False, 'wrap_lighting': 0.2, 'shininess': 0.5,
                'glossy_image_lerp': 1.0, 'thickness': 0.05, 'edge': 1.0, 'edge_alpha': 1.0,
                'opacity': 0.5, 'opacity_active': True, 'elasticity': 0.8,
                'elasticity_falloff': 0.0, 'friction': 0.3, 'scatter_angle': 0.0}
            before = digest(table)
            c.call('vpx_plan_modern_material_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'material': modern}}, expect_error=True)
            assert digest(table) == before
            # Create a legacy material and assign it to the existing primitive.
            before_material = digest(table)
            material = {'name': 'PlayfieldMaterial', 'base_rgb': 0x334455,
                'is_metal': False, 'shininess': 0.5, 'friction': 0.3, 'elasticity': 0.8}
            edit = {'expected_source_sha256': before_material, 'material': material}
            p = c.call('vpx_plan_create_material', {'path': table.name, 'edit': edit})
            assert c.call('vpx_validate_material_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            apply(p)
            c.call('vpx_plan_create_material', {'path': table.name, 'edit': {
                **edit, 'expected_source_sha256': digest(table)}}, expect_error=True)
            materials = c.call('vpx_material_catalog', {'path': table.name})['entries']
            assert any(m['name'] == material['name'] for m in materials)
            assignment = c.call('vpx_plan_assign_reference', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'index': 4, 'expected_name': 'Item4',
                'field': 'primitive_material', 'expected_value': '', 'new_value': material['name']}})
            apply(assignment)
            # Table-level references preserve the asset catalog and reuse source backups.
            for field, name in [('playfield_image', 'Texture'), ('playfield_material', material['name'])]:
                settings = c.call('vpx_get_table_settings', {'path': table.name})
                before = digest(table)
                edit = {'expected_source_sha256': before, 'field': field,
                    'expected_value': settings[field], 'new_value': name}
                c.call('vpx_plan_table_reference_edit', {'path': table.name, 'edit': {
                    **edit, 'new_value': 'NoSuchAsset'}}, expect_error=True)
                p = c.call('vpx_plan_table_reference_edit', {'path': table.name, 'edit': edit})
                assert c.call('vpx_validate_table_reference_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
                changed = apply(p)
                assert c.call('vpx_get_table_settings', {'path': table.name})[field] == name
                c.call('vpx_validate_table_reference_plan', {'path': table.name, 'plan': p}, expect_error=True)
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': before, 'confirm_restore': True}})
                assert digest(table) == before
            # Structural batch: same original revision, two appended objects,
            # one distinct stored property, one public source replacement.
            before = digest(table)
            row = next(f for f in c.call('vpx_get_editable_properties', {'path': table.name, 'index': 1})['fields']
                if f['property'] == 'plunger_stroke')
            value = row['policy_min'] if row['stored_value'] != row['policy_min'] else row['policy_max']
            property_plan = c.call('vpx_plan_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'index': 1, 'expected_name': 'Item1',
                'property': 'plunger_stroke', 'expected_value': row['stored_value'], 'new_value': value}})
            append_plan = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'kind': 'kicker', 'name': 'BatchKicker', 'x': 150.0, 'y': 250.0}})
            other_append = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'kind': 'bumper', 'name': 'BatchBumper', 'x': 200.0, 'y': 250.0}})
            ops = [{'kind': 'item_append', 'plan': append_plan}, {'kind': 'object_property', 'plan': property_plan}]
            c.call('vpx_plan_batch', {'path': table.name, 'operations': [ops[0], ops[0]]}, expect_error=True)
            ops.append({'kind': 'item_append', 'plan': other_append})
            p = c.call('vpx_plan_batch', {'path': table.name, 'operations': ops})
            assert c.call('vpx_validate_batch_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            changed = apply(p)
            assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == append_plan['new_index'] + 2
            fields = c.call('vpx_get_editable_properties', {'path': table.name, 'index': 1})['fields']
            assert abs(next(f['stored_value'] for f in fields if f['property'] == 'plunger_stroke') - value) < 0.0001
            c.call('vpx_validate_batch_plan', {'path': table.name, 'plan': p}, expect_error=True)
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before, 'confirm_restore': True}})
            assert digest(table) == before
            # Geometry append uses the existing reviewed item plan and backup path.
            points = [{'x': 100.0, 'y': 100.0}, {'x': 200.0, 'y': 100.0},
                {'x': 200.0, 'y': 200.0}, {'x': 100.0, 'y': 200.0}]
            shapes = [
                {'kind': 'wall', 'points': points, 'height_bottom': 0.0, 'height_top': 50.0, 'collidable': True},
                {'kind': 'ramp', 'points': points[:3], 'height_bottom': 0.0, 'height_top': 80.0,
                    'width_bottom': 80.0, 'width_top': 60.0, 'left_wall_height': 20.0,
                    'right_wall_height': 30.0, 'smooth': True, 'collidable': True},
                {'kind': 'rubber', 'points': points, 'height': 25.0, 'thickness': 8, 'smooth': True, 'collidable': True},
                {'kind': 'trigger', 'points': points, 'hit_height': 50.0, 'enabled': True}]
            for shape in shapes:
                before = digest(table)
                edit = {'expected_source_sha256': before, 'name': 'Geometry' + shape['kind'], 'geometry': shape}
                p = c.call('vpx_plan_create_geometry', {'path': table.name, 'edit': edit})
                assert c.call('vpx_validate_game_item_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
                changed = apply(p)
                assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == p['new_index'] + 1
                if shape['kind'] == 'rubber':
                    properties = c.call('vpx_get_object_properties', {
                        'path': table.name, 'index': p['new_index']})
                    assert properties['properties_supported'], properties
                    assert properties['properties']['geometry']['height'] == 25.0, properties
                    assert properties['properties']['physics'], properties
                page = c.call('vpx_get_control_points', {'path': table.name, 'index': p['new_index'], 'limit': 2})
                assert page['total_points'] == len(shape['points'])
                assert page['next_start'] == 2 and page['points'][0]['x'] == shape['points'][0]['x']
                tail = c.call('vpx_get_control_points', {'path': table.name, 'index': p['new_index'], 'start': 2})
                assert tail['next_start'] is None
                if shape['kind'] in ('wall', 'ramp', 'rubber', 'trigger'):
                    geometry_before = digest(table)
                    old = {k: page['points'][0][k] for k in ('x', 'y', 'z', 'smooth')}
                    new = {**old, 'x': old['x'] + 10.0, 'smooth': not old['smooth']}
                    if shape['kind'] == 'ramp':
                        new['z'] = 5.0
                    ep = c.call('vpx_plan_control_point_edit', {'path': table.name, 'edit': {
                        'expected_source_sha256': geometry_before, 'index': p['new_index'],
                        'expected_name': p['item_name'], 'changes': [{'point_index': 0, 'expected': old, 'proposed': new}]}})
                    assert c.call('vpx_validate_control_point_plan', {'path': table.name, 'plan': ep})['plan_id'] == ep['plan_id']
                    edited = apply(ep)
                    row = c.call('vpx_get_control_points', {'path': table.name, 'index': p['new_index'], 'limit': 1})['points'][0]
                    assert all(row[k] == v for k, v in new.items())
                    c.call('vpx_restore_backup', {'path': table.name, 'request': {
                        'backup_directory': edited['backup_directory'], 'expected_current_sha256': digest(table),
                        'expected_backup_sha256': geometry_before, 'confirm_restore': True}})
                    assert digest(table) == geometry_before
                    if shape['kind'] == 'wall':
                        a, b = page['points'][0], page['points'][1]
                        point = {'x': (a['x'] + b['x']) / 2, 'y': (a['y'] + b['y']) / 2, 'z': 0.0, 'smooth': False}
                        topology = c.call('vpx_plan_control_point_topology', {'path': table.name, 'edit': {
                            'expected_source_sha256': geometry_before, 'index': p['new_index'],
                            'expected_name': p['item_name'], 'topology': {'action': 'insert', 'before_index': 1,
                                'expected_count': len(shape['points']), 'point': point}}})
                        assert c.call('vpx_validate_control_point_plan', {'path': table.name, 'plan': topology})['plan_id'] == topology['plan_id']
                        inserted = apply(topology)
                        new_page = c.call('vpx_get_control_points', {'path': table.name, 'index': p['new_index']})
                        assert new_page['total_points'] == len(shape['points']) + 1
                        assert all(new_page['points'][1][k] == v for k, v in point.items())
                        c.call('vpx_restore_backup', {'path': table.name, 'request': {
                            'backup_directory': inserted['backup_directory'], 'expected_current_sha256': digest(table),
                            'expected_backup_sha256': geometry_before, 'confirm_restore': True}})
                        assert digest(table) == geometry_before
                    duplicate = c.call('vpx_plan_duplicate_game_item', {'path': table.name, 'edit': {
                        'expected_source_sha256': geometry_before, 'index': p['new_index'],
                        'expected_name': p['item_name'], 'name': 'CloneGeometry' + shape['kind'],
                        'x': 300.0, 'y': 400.0}})
                    cloned = apply(duplicate)
                    clone_page = c.call('vpx_get_control_points', {'path': table.name, 'index': duplicate['new_index']})
                    assert clone_page['total_points'] == len(shape['points'])
                    if shape['kind'] == 'trigger':
                        assert clone_page['points'][0]['x'] == 250.0 and clone_page['points'][0]['y'] == 350.0
                    else:
                        assert clone_page['points'][0]['x'] == 300.0 and clone_page['points'][0]['y'] == 400.0
                    c.call('vpx_restore_backup', {'path': table.name, 'request': {
                        'backup_directory': cloned['backup_directory'], 'expected_current_sha256': digest(table),
                        'expected_backup_sha256': geometry_before, 'confirm_restore': True}})
                    assert digest(table) == geometry_before
                c.call('vpx_validate_game_item_plan', {'path': table.name, 'plan': p}, expect_error=True)
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': before, 'confirm_restore': True}})
                assert digest(table) == before
            # Numeric authoring on newly supported object types, then RGB source editing.
            for index, field in [(1, 'plunger_stroke'), (2, 'spinner_length'), (3, 'gate_friction')]:
                fields = c.call('vpx_get_editable_properties', {'path': table.name, 'index': index})
                f = next(f for f in fields['fields'] if f['property'] == field)
                assert f['eligible_for_preview']
                value = f['policy_min'] if f['stored_value'] != f['policy_min'] else f['policy_max']
                p = c.call('vpx_plan_property_edit', {'path': table.name, 'edit': {
                    'expected_source_sha256': digest(table), 'index': index, 'expected_name': 'Item' + str(index),
                    'property': field, 'expected_value': f['stored_value'], 'new_value': value}})
                apply(p)
                updated = c.call('vpx_get_editable_properties', {'path': table.name, 'index': index})
                assert abs(next(f['stored_value'] for f in updated['fields'] if f['property'] == field) - value) < 0.0001
            fields = c.call('vpx_get_editable_properties', {'path': table.name, 'index': 0})
            rgb = next(f for f in fields['typed_fields'] if f['field'] == 'light_color')
            assert rgb['eligible_for_preview']
            value = [1, 2, 3] if rgb['stored_value'] != [1, 2, 3] else [4, 5, 6]
            edit = {'expected_source_sha256': digest(table), 'index': 0, 'expected_name': 'Item0',
                'field': 'light_color', 'expected_value': rgb['stored_value'], 'new_value': value}
            c.call('vpx_plan_typed_property_edit', {'path': table.name, 'edit': {**edit, 'new_value': True}}, expect_error=True)
            p = c.call('vpx_plan_typed_property_edit', {'path': table.name, 'edit': edit})
            apply(p)
            assert c.call('vpx_get_object_properties', {'path': table.name, 'index': 0})['properties']['rendering']['color_rgb'] == value
            # Typed flags reuse the approved source-write and recovery path.
            props = c.call('vpx_get_object_properties', {'path': table.name, 'index': 4})
            visible = props['properties']['flags']['is_visible']
            before_flag = digest(table)
            edit = {'expected_source_sha256': before_flag, 'index': 4, 'expected_name': 'Item4',
                'field': 'primitive_visible', 'expected_value': visible, 'new_value': not visible}
            flag = c.call('vpx_plan_typed_property_edit', {'path': table.name, 'edit': edit})
            assert c.call('vpx_validate_typed_property_plan', {'path': table.name, 'plan': flag})['plan_id'] == flag['plan_id']
            assert digest(table) == before_flag
            changed = apply(flag)
            assert c.call('vpx_get_object_properties', {'path': table.name, 'index': 4})['properties']['flags']['is_visible'] == (not visible)
            c.call('vpx_validate_typed_property_plan', {'path': table.name, 'plan': flag}, expect_error=True)
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': before_flag, 'confirm_restore': True}})
            assert digest(table) == before_flag
            # Collection append and canonical membership replacement with rollback.
            before = digest(table)
            spec = {'name': 'TestGroup', 'items': ['Item0', 'Item1'], 'fire_events': False,
                'stop_single_events': False, 'group_elements': False}
            edit = {'expected_source_sha256': before, 'collection': spec}
            c.call('vpx_plan_collection_edit', {'path': table.name, 'edit': {
                **edit, 'collection': {**spec, 'items': ['Missing']}}}, expect_error=True)
            plan = c.call('vpx_plan_collection_edit', {'path': table.name, 'edit': edit})
            assert c.call('vpx_validate_collection_plan', {'path': table.name, 'plan': plan})['plan_id'] == plan['plan_id']
            row = next(f for f in c.call('vpx_get_editable_properties', {'path': table.name, 'index': 1})['fields']
                if f['property'] == 'plunger_stroke')
            value = row['policy_min'] if row['stored_value'] != row['policy_min'] else row['policy_max']
            property_plan = c.call('vpx_plan_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': before, 'index': 1, 'expected_name': 'Item1',
                'property': 'plunger_stroke', 'expected_value': row['stored_value'], 'new_value': value}})
            batch = c.call('vpx_plan_batch', {'path': table.name, 'operations': [
                {'kind': 'object_property', 'plan': property_plan}, {'kind': 'collection', 'plan': plan}]})
            added = apply(batch)
            first = digest(table)
            updated = {**spec, 'items': ['Item2', 'Item0'], 'fire_events': True}
            p = c.call('vpx_plan_collection_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': first, 'expected_collection': spec, 'collection': updated}})
            changed = apply(p)
            members = c.call('vpx_get_collection_members', {'path': table.name, 'collection_index': plan['index']})
            assert [m['name'] for m in members['members']] == updated['items']
            assert members['collection']['fire_events']
            updated_hash = digest(table)
            removed = c.call('vpx_plan_remove_catalog_entry', {'path': table.name, 'edit': {
                'expected_source_sha256': updated_hash, 'kind': 'collection', 'index': plan['index'], 'expected_name': spec['name']}})
            assert c.call('vpx_validate_remove_catalog_entry_plan', {'path': table.name, 'plan': removed})['plan_id'] == removed['plan_id']
            deletion = apply(removed)
            c.call('vpx_get_collection_members', {'path': table.name, 'collection_index': plan['index']}, expect_error=True)
            c.call('vpx_restore_backup', {'path': table.name, 'request': {
                'backup_directory': deletion['backup_directory'], 'expected_current_sha256': digest(table),
                'expected_backup_sha256': updated_hash, 'confirm_restore': True}})
            assert digest(table) == updated_hash
            for receipt, expected in [(changed, first), (added, before)]:
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': receipt['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': expected, 'confirm_restore': True}})
                assert digest(table) == expected
            # Expanded duplication retains the configured original and supports rollback.
            for index, kind in [(1, 'plunger'), (2, 'spinner'), (3, 'gate')]:
                before = digest(table)
                p = c.call('vpx_plan_duplicate_game_item', {'path': table.name, 'edit': {
                    'expected_source_sha256': before, 'index': index, 'expected_name': 'Item' + str(index),
                    'name': 'Clone' + kind, 'x': 250.0, 'y': 300.0}})
                assert p['kind'] == kind and p['duplicate_origin']['index'] == index
                assert c.call('vpx_validate_game_item_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
                changed = apply(p)
                assert c.call('vpx_table_summary', {'path': table.name})['stored_game_items'] == p['new_index'] + 1
                c.call('vpx_restore_backup', {'path': table.name, 'request': {
                    'backup_directory': changed['backup_directory'], 'expected_current_sha256': digest(table),
                    'expected_backup_sha256': before, 'confirm_restore': True}})
                assert digest(table) == before
            # Clone a configured item while the script is still empty.
            count = c.call('vpx_table_summary', {'path': table.name})['stored_game_items']
            original = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'kind': 'flipper', 'name': 'OriginalFlipper',
                'x': 250.0, 'y': 300.0}})
            apply(original)
            fields = c.call('vpx_get_editable_properties', {'path': table.name, 'index': count})
            strength = next(f for f in fields['fields'] if f['property'] == 'flipper_strength')['stored_value']
            updated_strength = 2700.0 if strength != 2700.0 else 2800.0
            tune = c.call('vpx_plan_property_edit', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'index': count, 'expected_name': 'OriginalFlipper',
                'property': 'flipper_strength', 'expected_value': strength, 'new_value': updated_strength}})
            apply(tune)
            before_clone = digest(table)
            duplicate = c.call('vpx_plan_duplicate_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before_clone, 'index': count, 'expected_name': 'OriginalFlipper',
                'name': 'ClonedFlipper', 'x': 400.0, 'y': 350.0}})
            assert duplicate['duplicate_origin']['index'] == count and duplicate['new_index'] == count + 1
            assert c.call('vpx_validate_game_item_plan', {'path': table.name, 'plan': duplicate})['plan_id'] == duplicate['plan_id']
            apply(duplicate)
            fields = c.call('vpx_get_editable_properties', {'path': table.name, 'index': count + 1})
            assert next(f for f in fields['fields'] if f['property'] == 'flipper_strength')['stored_value'] == updated_strength
            c.call('vpx_apply_source_edit', {'path': table.name, 'request': {
                'plan': duplicate, 'reviewed_plan_id': duplicate['plan_id'], 'confirm_source_write': True}}, expect_error=True)
            # Initialize the script only after the conservative empty-script structural workflow.
            script = 'Option Explicit\r\nConst NewValue = 7\r\n'
            p = c.call('vpx_plan_full_script', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'expected_script_sha256': hashlib.sha256(b'').hexdigest(),
                'new_text': script}})
            assert p['old_text'] == '' and p['operation'] == 'exact_full_script_replace'
            assert c.call('vpx_validate_change_plan', {'path': table.name, 'plan': p})['plan_id'] == p['plan_id']
            apply(p)
            lines = c.call('vpx_read_script_page', {'path': table.name})['lines']
            assert any(row['text'] == 'Const NewValue = 7' for row in lines)
            c.call('vpx_plan_remove_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': digest(table), 'index': 4, 'expected_name': 'Item4'}}, expect_error=True)
            before_target = digest(table)
            target = c.call('vpx_plan_create_game_item', {'path': table.name, 'edit': {
                'expected_source_sha256': before_target, 'kind': 'hit_target',
                'name': 'GroupTarget', 'x': 400.0, 'y': 500.0}})
            assert target['new_index'] == 7
            apply(target)
            before_group_preview = digest(table)
            group = c.call('vpx_plan_group_transform', {'path': table.name, 'edit': {
                'expected_source_sha256': before_group_preview,
                'selection': [
                    {'index': 4, 'expected_name': 'Item4'},
                    {'index': 7, 'expected_name': 'GroupTarget'},
                ],
                'transform': {'kind': 'translate', 'delta_x': 10.0, 'delta_y': 20.0},
            }})
            assert len(group['edit']['steps']) == 4, group
            assert {step['edit']['property'] for step in group['edit']['steps']
                    if step['kind'] == 'object_property'} == {
                        'primitive_position_x', 'primitive_position_y',
                        'hit_target_position_x', 'hit_target_position_y'}
            assert c.call('vpx_validate_authoring_sequence', {
                'path': table.name, 'plan': group})['plan_id'] == group['plan_id']
            assert digest(table) == before_group_preview
            assert set(root.iterdir()) == {table}
        finally:
            c.close()
    print('PASS: native table, objects, group-center preview, tail removal, restore, media insertion and full-script initialization')


def check_embedded_cli(server):
    help_result = subprocess.run(
        [server, 'help', 'verify'], check=True, capture_output=True, text=True, timeout=30
    )
    assert 'Usage:' in help_result.stdout and '--json' in help_result.stdout, help_result
    for option in ('-v', '--verbose'):
        verbose = subprocess.run([server, option], capture_output=True, text=True, timeout=30)
        assert verbose.returncode == 2 and 'Usage:' in verbose.stderr, verbose

    with tempfile.TemporaryDirectory(prefix='vpx-cli-smoke-') as directory:
        root = pathlib.Path(directory)
        subprocess.run([server, 'new', str(root / 'Test-1.vpx')], check=True, timeout=30)
        shutil.copyfile(root / 'Test-1.vpx', root / 'Test-2.vpx')
        args = ['Test-*.vpx'] if os.name == 'nt' else ['Test-1.vpx', 'Test-2.vpx']
        result = subprocess.run(
            [server, '--verbose', 'verify', '--json', *args],
            cwd=root, check=True, capture_output=True, text=True, timeout=30,
        )
        reports = json.loads(result.stdout)
        assert {report['path'] for report in reports if report['valid']} == {
            'Test-1.vpx', 'Test-2.vpx'
        }, reports
        missing = subprocess.run(
            [server, 'verify', 'Missing.vpx'],
            cwd=root, capture_output=True, text=True, timeout=30,
        )
        assert missing.returncode == 4 and 'Missing.vpx' in missing.stderr, missing
        mixed = subprocess.run(
            [server, 'verify', '--json', 'Test-1.vpx', 'Missing.vpx'],
            cwd=root, capture_output=True, text=True, timeout=30,
        )
        assert mixed.returncode == 4, mixed
        assert [report['valid'] for report in json.loads(mixed.stdout)] == [True, False], mixed
        verdict = subprocess.run(
            [server, 'verify', 'Test-1.vpx'],
            cwd=root, check=True, capture_output=True, text=True, timeout=30,
        )
        assert verdict.stdout.strip() == '[verify] Test-1.vpx ok mac=valid', verdict
        capabilities = subprocess.run(
            [server, '--capabilities', '--json'],
            check=True, capture_output=True, text=True, timeout=30,
        )
        assert len(json.loads(capabilities.stdout)['surfaces']) == 3, capabilities
    print('PASS: embedded VPXTool help, global flags and batch verification')


def main():
    parser = argparse.ArgumentParser()
    binary = 'vpx-mcp.exe' if os.name == 'nt' else 'vpx-mcp'
    parser.add_argument('--server', default=str(pathlib.Path('target/debug') / binary))
    parser.add_argument('--vpxtool')
    args = parser.parse_args()
    server = str(pathlib.Path(args.server).resolve(strict=True))
    vpxtool = str(pathlib.Path(args.vpxtool or server).resolve(strict=True))
    check_embedded_cli(server)
    check_environment_diagnostics(server)
    check_finding_diff_cli(server)
    check_tool_profiles(server, vpxtool)
    check_project_tools(server, vpxtool)
    check_project_integrity_and_deployment(server, vpxtool)
    with tempfile.TemporaryDirectory() as directory:
        root = pathlib.Path(directory)
        original = root / 'Test Table.vpx'
        modified = root / 'Copy.vpx'
        subprocess.run([vpxtool, 'new', str(original)], check=True, timeout=120)
        shutil.copyfile(original, modified)
        hashes = {p: digest(p) for p in (original, modified)}
        output_temp = tempfile.TemporaryDirectory(prefix='vpx-output-smoke-')
        output = pathlib.Path(output_temp.name)
        env = {**os.environ, 'VPX_TABLES_ROOT': str(root), 'VPX_OUTPUT_ROOT': str(output),
               'VPX_TOOL_PROFILES': 'full'}
        # The worker is an internal one-shot JSON protocol, never an MCP endpoint.
        def worker(request):
            return subprocess.run([server, '--native-worker'], input=request, capture_output=True,
                                  env=env, timeout=140)
        valid = worker(json.dumps({'path': original.name, 'op': {'operation': 'summary'}}).encode())
        assert valid.returncode == 0, valid.stderr
        assert json.loads(valid.stdout)['schema_version'] == 1
        for path in ('../outside.vpx', str(original)):
            invalid = worker(json.dumps({'path': path, 'op': {'operation': 'summary'}}).encode())
            assert invalid.returncode != 0 and not invalid.stdout, invalid
        invalid = worker(b'{"path":"Test Table.vpx","op":{"operation":"write"}}')
        assert invalid.returncode != 0 and not invalid.stdout, invalid
        invalid = worker(b' ' * (64 * 1024 + 1))
        assert invalid.returncode != 0 and not invalid.stdout, invalid
        client = Client(server, env)
        try:
            init = client.request('initialize', {'protocolVersion': '2025-11-25', 'capabilities': {},
                                                'clientInfo': {'name': 'smoke', 'version': '0.1'}})
            assert 'result' in init, init
            cargo = (pathlib.Path(__file__).resolve().parents[1] / 'Cargo.toml').read_text(encoding='utf-8')
            project_version = re.search(r'^version = "([^"]+)"$', cargo, re.M).group(1)
            info = init['result']['serverInfo']
            assert info['name'] == 'vpx-mcp' and info['version'] == project_version, info
            client.send({'method': 'notifications/initialized'})
            listed = client.request('tools/list', {})['result']['tools']
            assert {tool['name'] for tool in listed} == EXPECTED, listed
            assert all(tool['inputSchema']['type'] == 'object' for tool in listed), listed
            assert client.call('vpx_version', {})['exit_success']
            tables = client.call('vpx_list_tables', {'limit': 10})['tables']
            assert {t['path'] for t in tables} == {original.name, modified.name}, tables
            structured_tools = {
                'vpx_version', 'vpx_list_tables', 'vpx_compare_tables', 'vpx_table_summary',
                'vpx_export_image', 'vpx_describe_controller', 'vpx_extract_script_symbols', 'vpx_get_script', 'vpx_extract_script',
                'vpx_export_object_index', 'vpx_audit_conversion', 'vpx_audit_script_dialect', 'vpx_audit_table_conventions', 'vpx_create_backup',
                'vpx_query_nearby_objects', 'vpx_report_collisions',
                'vpx_plan_script_replace', 'vpx_diff_script_structure',
                'vpx_plan_script_renumber',
                'vpx_plan_device_map', 'vpx_validate_device_map',
                'vpx_read_script_page', 'vpx_search_script', 'vpx_find_game_items', 'vpx_get_game_item',
                'vpx_read_vpinball_reference',
                'vpx_get_object_properties', 'vpx_collection_catalog', 'vpx_get_collection_members',
                'vpx_image_catalog', 'vpx_sound_catalog', 'vpx_material_catalog', 'vpx_physics_material_catalog',
                'vpx_get_table_settings', 'vpx_get_dependency_graph', 'vpx_find_asset_references',
                'vpx_find_missing_references', 'vpx_list_script_functions', 'vpx_analyze_event_handlers',
                'vpx_analyze_script_dependencies', 'vpx_audit_structured', 'vpx_get_unified_dependency_graph',
                'vpx_find_script_references', 'vpx_get_table_fingerprint', 'vpx_list_streams', 'vpx_plan_script_edit',
                'vpx_validate_change_plan', 'vpx_plan_property_edit', 'vpx_validate_property_plan',
                'vpx_inspect_replacement_asset', 'vpx_plan_image_replacement', 'vpx_plan_sound_replacement',
                'vpx_validate_asset_plan', 'vpx_plan_table_property_edit', 'vpx_validate_table_property_plan',
                'vpx_plan_batch', 'vpx_validate_batch_plan', 'vpx_plan_group_transform',
                'vpx_audit_performance', 'vpx_audit_assets', 'vpx_analyze_lighting', 'vpx_analyze_physics', 'vpx_audit_timers', 'vpx_compare_screenshots',
                'vpx_audit_cabinet_dependencies',
                'vpx_changeset_create',
                'vpx_changeset_inspect', 'vpx_changeset_validate', 'vpx_changeset_reverse',
                'vpx_changeset_apply', 'vpx_merge_analyze', 'vpx_merge_plan',
                'vpx_merge_validate', 'vpx_merge_apply', 'vpx_merge_validate_candidate',
                'vpx_get_write_capabilities',
                'vpx_apply_source_edit', 'vpx_compare_native', 'vpx_list_backups', 'vpx_inspect_backup',
                'vpx_restore_backup', 'vpx_compare_objects', 'vpx_compare_assets', 'vpx_get_editable_properties',
                'vpx_compare_object_fields', 'vpx_compare_coverage', 'vpx_project_discover', 'vpx_project_open',
                'vpx_project_check', 'vpx_project_studio', 'vpx_project_deployment_status', 'vpx_resolve_active_script',
                'vpx_project_init', 'vpx_project_extract', 'vpx_project_assemble', 'vpx_project_roundtrip',
                'vpx_project_review_editor_save', 'vpx_project_create_working_copy',
                'vpx_project_plan_import', 'vpx_project_select_changes',
                'vpx_project_export_changeset', 'vpx_project_apply_import',
                'vpx_project_verify_import', 'vpx_project_reverse_import',
                'vpx_plan_create_game_item', 'vpx_validate_game_item_plan',
                'vpx_plan_create_geometry', 'vpx_get_control_points', 'vpx_plan_remove_game_item',
                'vpx_validate_remove_game_item_plan', 'vpx_create_table', 'vpx_plan_insert_asset',
                'vpx_validate_insert_asset_plan', 'vpx_plan_full_script', 'vpx_plan_duplicate_game_item',
                'vpx_plan_assign_reference', 'vpx_validate_reference_plan', 'vpx_plan_create_material',
                'vpx_validate_material_plan', 'vpx_plan_typed_property_edit', 'vpx_validate_typed_property_plan',
                'vpx_plan_modern_material_edit', 'vpx_validate_modern_material_plan',
                'vpx_plan_table_reference_edit', 'vpx_validate_table_reference_plan',
                'vpx_plan_collection_edit', 'vpx_validate_collection_plan', 'vpx_plan_remove_catalog_entry',
                'vpx_validate_remove_catalog_entry_plan', 'vpx_plan_rename_game_item',
                'vpx_validate_rename_game_item_plan', 'vpx_plan_remove_asset', 'vpx_validate_remove_asset_plan',
                'vpx_plan_control_point_edit', 'vpx_validate_control_point_plan',
                'vpx_plan_control_point_topology', 'vpx_plan_authoring_sequence',
                'vpx_validate_authoring_sequence', 'vpx_inspect_mesh_asset', 'vpx_plan_primitive_mesh',
                'vpx_validate_primitive_mesh_plan', 'vpx_get_primitive_mesh', 'vpx_get_primitive_obj_page',
                'vpx_audit_meshes', 'vpx_audit_table_consistency', 'vpx_preview_mesh_optimization',
                'vpx_compare_screenshots',
                'vpx_compare_player_versions',
                'vpx_compare_compatibility_findings', 'vpx_analyze_compatibility', 'vpx_compare_table_compatibility', 'vpx_list_compatibility_rules',
                'vpx_audit_cabinet_dependencies',
                'vpx_verify_table', 'vpx_get_table_info', 'vpx_apply_assemble_tree',
            }
            for tool in sorted(EXPECTED - structured_tools):
                if tool == 'vpx_get_rom_name':
                    # Structured: the ROM constant and the detected controller.
                    rom = client.call(tool, {'path': original.name})
                    assert set(rom) == {'rom', 'source', 'controller', 'pinmame'}, rom
                    assert rom['rom'] is None and rom['controller'] == 'none', rom
                    continue
                report = client.call(tool, {'path': original.name})
                assert not report['truncated'], report
                # A fresh minimal table may lack a ROM and may contain audit findings.
                if tool == 'vpx_audit_table':
                    assert report['exit_code'] in {0, 1, 3}, report
                    assert 'unrecognized subcommand' not in report['stderr'].lower(), report
                    assert 'unexpected argument' not in report['stderr'].lower(), report
                else:
                    assert report['exit_success'], report
            summary = client.call('vpx_table_summary', {'path': original.name})
            assert summary['schema_version'] == 1 and 'stored_game_items' in summary, summary
            assert summary['warnings'] == [], summary
            verify = client.call('vpx_verify_table', {'path': original.name})
            assert verify['schema_version'] == 1, verify
            assert verify['mac_state'] in {'valid', 'absent'}, verify
            assert verify['runtime_tested'] is False, verify
            assert verify['file_sha256'] == hashes[original], verify
            assert verify['script_lint']['available'] is True, verify
            assert verify['script_lint']['findings_count'] == 0, verify
            table_info = client.call('vpx_get_table_info', {'path': original.name})
            assert table_info['schema_version'] == 1, table_info
            assert table_info['fingerprint']['sha256'] == hashes[original], table_info
            assert table_info['stored_game_items'] == summary['stored_game_items'], table_info
            assert table_info['format_version_number'] == 1072, table_info
            streams = client.call('vpx_list_streams', {'path': original.name})
            assert streams['schema_version'] == 1, streams
            assert not streams['truncated'] and streams['truncation_reason'] is None, streams
            assert streams['total_streams'] == streams['returned_streams'] == len(streams['streams']), streams
            assert not streams['path_truncated'], streams
            paths = [row['path'] for row in streams['streams']]
            assert paths == sorted(paths), paths
            assert '/GameStg/GameData' in paths and '/GameStg/Version' in paths, paths
            assert all(row['stored_bytes'] >= 0 and len(row['sha256']) == 64
                       and not row['path_truncated'] for row in streams['streams']), streams
            assert streams['limits']['max_streams'] == 4096, streams['limits']
            client.call('vpx_list_streams', {'path': '../outside.vpx'}, expect_error=True)
            # Conversion read-side tools answer for a minimal table.
            controller = client.call('vpx_describe_controller', {'path': original.name})
            assert controller['schema_version'] == 1 and controller['controller'] == 'none', controller
            symbols = client.call('vpx_extract_script_symbols', {'path': original.name})
            assert symbols['schema_version'] == 1 and symbols['total_sites'] == 0, symbols
            index = client.call('vpx_export_object_index', {'path': original.name})
            assert index['counts']['total'] == summary['stored_game_items'], index['counts']
            nearby = client.call('vpx_query_nearby_objects', {'path': original.name, 'x': 100.0, 'y': 100.0, 'radius': 50.0})
            assert nearby['schema_version'] == 1 and nearby['runtime_tested'] is False, nearby
            collisions = client.call('vpx_report_collisions', {'path': original.name, 'ball_size': 50.0})
            assert collisions['schema_version'] == 1 and collisions['runtime_tested'] is False, collisions
            client.call('vpx_query_nearby_objects', {'path': original.name, 'x': 100.0, 'y': 100.0, 'radius': 0}, expect_error=True)
            client.call('vpx_report_collisions', {'path': original.name, 'ball_size': 0}, expect_error=True)
            client.call('vpx_query_nearby_objects', {'path': '../outside.vpx', 'x': 0.0, 'y': 0.0, 'radius': 10.0}, expect_error=True)
            audit = client.call('vpx_audit_conversion', {'path': original.name})
            assert audit['schema_version'] == 1 and audit['findings'] == [], audit
            assert {item['rule'] for item in audit['rules_not_run']} == {
                'device-range', 'rest-switch', 'signature-note', 'device-unmapped'}, audit
            dialect = client.call('vpx_audit_script_dialect', {'path': original.name})
            assert dialect['schema_version'] == 1 and dialect['findings'] == [], dialect
            assert dialect['summary']['total'] == 0, dialect
            assert {item['rule'] for item in dialect['rules_not_run']} == {
                'script.globalplugin-collision', 'script.core-vbs-collision',
                'script.solcallback-builtin-collision'}, dialect
            script_chunk = client.call('vpx_get_script', {'path': original.name})
            assert script_chunk['schema_version'] == 1 and script_chunk['complete'], script_chunk
            assert script_chunk['metadata']['decoded_sha256'] and script_chunk['metadata']['encoding'] == 'utf-8', script_chunk
            exported = client.call('vpx_extract_script', {'path': original.name, 'out': 'exported.vbs'})
            assert exported['bytes'] == 0 and exported['metadata']['decoded_bytes'] == 0, exported
            conventions = client.call('vpx_audit_table_conventions', {'path': original.name})
            assert conventions['schema_version'] == 1 and conventions['findings'] == [], conventions
            assert {item['rule'] for item in conventions['rules_not_run']} == {
                'layer.timer-outside-timer-layer', 'naming.flasher-solenoid'}, conventions
            page = client.call('vpx_read_script_page', {'path': original.name, 'limit': 1})
            assert page['total_lines'] == summary['script_lines'], page
            search = client.call('vpx_search_script', {'path': original.name, 'query': 'unlikely_very_unique_token'})
            assert search['lines'] == [] and search['next_line'] is None, search
            client.call('vpx_table_summary', {'path': '../outside.vpx'}, expect_error=True)
            client.call('vpx_read_script_page', {'path': original.name, 'start_line': 0}, expect_error=True)
            client.call('vpx_search_script', {'path': original.name, 'query': ''}, expect_error=True)
            items = client.call('vpx_find_game_items', {'path': original.name})
            assert items['schema_version'] == 1 and items['total_items'] == summary['stored_game_items'], items
            collections = client.call('vpx_collection_catalog', {'path': original.name})
            assert collections['total_collections'] == summary['stored_collections'], collections
            client.call('vpx_get_game_item', {'path': original.name, 'index': items['total_items']}, expect_error=True)
            client.call('vpx_get_object_properties', {'path': original.name, 'index': items['total_items']}, expect_error=True)
            client.call('vpx_get_editable_properties', {'path': original.name, 'index': items['total_items']}, expect_error=True)
            if items['total_items']:
                editable = client.call('vpx_get_editable_properties', {'path': original.name, 'index': 0})
                assert editable['index'] == 0 and editable['source']['sha256'] == hashes[original]
                assert all(not row['eligible_for_preview'] or row['explicit_record_verified'] for row in editable['fields'])
                props = client.call('vpx_get_object_properties', {'path': original.name, 'index': 0})
                assert props['schema_version'] == 1 and props['index'] == 0, props
            client.call('vpx_get_object_properties', {'path': '../outside.vpx', 'index': 0}, expect_error=True)
            client.call('vpx_get_collection_members', {'path': original.name, 'collection_index': collections['total_collections']}, expect_error=True)
            client.call('vpx_find_game_items', {'path': original.name, 'query': {'limit': 26}}, expect_error=True)
            client.call('vpx_collection_catalog', {'path': '../outside.vpx'}, expect_error=True)
            for tool, expected_count in [('vpx_image_catalog', summary['stored_images']),
                                         ('vpx_sound_catalog', summary['stored_sounds'])]:
                result = client.call(tool, {'path': original.name})
                assert result['schema_version'] == 1 and result['total_entries'] == expected_count, result
            for tool in ('vpx_material_catalog', 'vpx_physics_material_catalog'):
                result = client.call(tool, {'path': original.name})
                assert result['schema_version'] == 1 and 'source' in result, result
            settings = client.call('vpx_get_table_settings', {'path': original.name})
            assert settings['schema_version'] == 1 and 'override_physics' in settings, settings
            client.call('vpx_image_catalog', {'path': original.name, 'query': {'limit': 101}}, expect_error=True)
            client.call('vpx_sound_catalog', {'path': '../outside.vpx'}, expect_error=True)
            graph = client.call('vpx_get_dependency_graph', {'path': original.name})
            assert graph['schema_version'] == 1 and graph['matching_edges'] == graph['total_edges'], graph
            missing = client.call('vpx_find_missing_references', {'path': original.name})
            assert all(e['resolution'] == 'not_found_in_catalog' for e in missing['edges']), missing
            reverse = client.call('vpx_find_asset_references', {'path': original.name, 'query': {'target_name': 'unlikely_very_unique_token'}})
            assert reverse['matching_edges'] == 0 and reverse['next_index'] is None, reverse
            client.call('vpx_find_asset_references', {'path': original.name}, expect_error=True)
            client.call('vpx_get_dependency_graph', {'path': '../outside.vpx'}, expect_error=True)
            for tool in ('vpx_list_script_functions', 'vpx_analyze_event_handlers', 'vpx_analyze_script_dependencies'):
                result = client.call(tool, {'path': original.name})
                assert result['schema_version'] == 1 and result['analysis_mode'] == 'lexical_candidates', result
                assert result['total_matches'] >= len(result['entries']), result
            client.call('vpx_analyze_script_dependencies', {'path': original.name, 'query': {'limit': 101}}, expect_error=True)
            client.call('vpx_analyze_event_handlers', {'path': '../outside.vpx'}, expect_error=True)
            audit = client.call('vpx_audit_structured', {'path': original.name})
            assert audit['schema_version'] == 1 and audit['audit_engine'] == 'vpin-0.42.0+script-audit', audit
            assert sum(audit['total_counts'].values()) == audit['total_findings'], audit
            script_audit = client.call('vpx_audit_structured', {'path': original.name, 'query': {'scope': 'ast_script', 'limit': 1}})
            assert all(e['ast_script_check'] for e in script_audit['entries']), script_audit
            assert sum(script_audit['matching_counts'].values()) == script_audit['matching_findings'], script_audit
            client.call('vpx_audit_structured', {'path': original.name, 'query': {'limit': 101}}, expect_error=True)
            client.call('vpx_audit_structured', {'path': '../outside.vpx'}, expect_error=True)
            unified = client.call('vpx_get_unified_dependency_graph', {'path': original.name})
            assert unified['total_edges'] == unified['stored_edges'] + unified['lexical_edges'], unified
            assert unified['stored_edges'] == graph['total_edges'], unified
            script_refs = client.call('vpx_find_script_references', {'path': original.name, 'query': {'target_name': 'unlikely_very_unique_token'}})
            assert script_refs['matching_edges'] == 0, script_refs
            client.call('vpx_find_script_references', {'path': original.name}, expect_error=True)
            client.call('vpx_get_unified_dependency_graph', {'path': '../outside.vpx'}, expect_error=True)
            fingerprint = client.call('vpx_get_table_fingerprint', {'path': original.name})
            assert fingerprint['sha256'] == hashes[original] and fingerprint['bytes'] == original.stat().st_size, fingerprint
            performance = client.call('vpx_audit_performance', {
                'path': original.name,
                'query': {'expected_source_sha256': fingerprint['sha256']},
            })
            assert performance['schema_version'] == 3 and performance['mesh_coverage'] == 'complete', performance
            assert [row['domain'] for row in performance['resource_tradeoffs']] == ['mesh', 'image', 'sound'], performance
            assert all(row['stored_payload_bytes'] == 0 for row in performance['resource_tradeoffs']), performance
            assert not performance['mesh_optimization_candidates'], performance
            assert performance['image_count'] == 0 and performance['sound_count'] == 0, performance
            asset_audit = client.call('vpx_audit_assets', {'path': original.name})
            assert asset_audit['schema_version'] == 3, asset_audit
            assert asset_audit['source']['sha256'] == fingerprint['sha256'], asset_audit
            assert asset_audit['image_content']['encoded_payloads'] == 0, asset_audit
            assert asset_audit['image_content']['validated_payloads'] == 0, asset_audit
            assert asset_audit['image_content']['unvalidated_payloads'] == 0, asset_audit
            assert asset_audit['sound_content']['nonempty_payloads'] == 0, asset_audit
            assert asset_audit['sound_content']['validated_pcm_payloads'] == 0, asset_audit
            assert asset_audit['sound_content']['not_validated_by_pcm_policy'] == 0, asset_audit
            assert not asset_audit['duplicate_payload_groups'], asset_audit
            assert not asset_audit['potentially_unreferenced_images'], asset_audit
            assert asset_audit['image_storage']['images_with_inline_payload'] == 0, asset_audit
            assert asset_audit['sound_storage']['total_payload_bytes'] == 0, asset_audit
            assert asset_audit['sound_storage']['min_payload_bytes'] is None, asset_audit
            assert asset_audit['sound_storage']['max_payload_bytes'] is None, asset_audit
            assert not asset_audit['sound_format_profiles'], asset_audit
            assert asset_audit['sound_references']['script_analysis_status'] == 'complete', asset_audit
            assert asset_audit['sound_references']['candidate_assessment_status'] == 'literal_scan_complete', asset_audit
            assert not asset_audit['potentially_unreferenced_sounds'], asset_audit
            assert not asset_audit['asset_observations'] and asset_audit['asset_observations_total'] == 0, asset_audit
            assert not asset_audit['asset_observations_truncated'], asset_audit
            lighting = client.call('vpx_analyze_lighting', {'path': original.name})
            assert lighting['schema_version'] == 4, lighting
            assert lighting['source']['sha256'] == fingerprint['sha256'], lighting
            assert lighting['target_profile'] == 'VPX 10.8 desktop', lighting
            assert lighting['desktop_heuristic_unvalidated'], lighting
            assert lighting['inventory']['lights'] == 0, lighting
            missing_refs = lighting['missing_rendering_references']
            assert missing_refs['images'] == 0 and missing_refs['materials'] == 0, lighting
            assert not missing_refs['image_groups'] and not missing_refs['material_groups'], lighting
            assert not lighting['desktop_role_profiles'], lighting
            physics = client.call('vpx_analyze_physics', {'path': original.name})
            assert physics['schema_version'] == 1, physics
            assert physics['source']['sha256'] == fingerprint['sha256'], physics
            assert physics['items_total'] == 0 and physics['items_with_physics_properties'] == 0, physics
            assert physics['physics_materials']['count'] == 0, physics
            assert not physics['framework_candidates'], physics
            timer_audit = client.call('vpx_audit_timers', {'path': original.name})
            assert timer_audit['schema_version'] == 1, timer_audit
            assert timer_audit['source']['sha256'] == fingerprint['sha256'], timer_audit
            assert timer_audit['total_timers'] == 0, timer_audit
            client.call('vpx_audit_performance', {
                'path': original.name,
                'query': {'expected_source_sha256': '0' * 64},
            }, expect_error=True)
            cabinet = client.call('vpx_audit_cabinet_dependencies', {'path': original.name})
            assert cabinet['schema_version'] == 1
            assert cabinet['configuration_status'] in {
                'no_installations_configured', 'one_installation_configured',
                'two_installations_compared'}
            client.call('vpx_plan_script_edit', {'path': original.name, 'edit': {'expected_source_sha256': '0' * 64, 'old_text': 'a', 'new_text': 'b'}}, expect_error=True)
            client.call('vpx_plan_script_edit', {'path': original.name, 'edit': {'expected_source_sha256': fingerprint['sha256'], 'old_text': 'unlikely_very_unique_token', 'new_text': 'b'}}, expect_error=True)
            client.call('vpx_validate_change_plan', {'path': original.name, 'plan': {}}, expect_error=True)
            client.call('vpx_get_table_fingerprint', {'path': '../outside.vpx'}, expect_error=True)
            client.call('vpx_plan_property_edit', {'path': original.name, 'edit': {
                'expected_source_sha256': fingerprint['sha256'], 'index': items['total_items'],
                'expected_name': 'Missing', 'property': 'flipper_strength',
                'expected_value': 1, 'new_value': 2}}, expect_error=True)
            client.call('vpx_validate_property_plan', {'path': original.name, 'plan': {}}, expect_error=True)
            client.call('vpx_inspect_replacement_asset', {'path': '../outside.png'}, expect_error=True)
            client.call('vpx_validate_asset_plan', {'path': original.name, 'plan': {}}, expect_error=True)
            for tool in ('vpx_plan_image_replacement', 'vpx_plan_sound_replacement'):
                client.call(tool, {'path': original.name, 'edit': {
                    'expected_source_sha256': fingerprint['sha256'], 'index': 0, 'expected_name': 'Missing',
                    'replacement_path': '../outside.wav', 'expected_replacement_sha256': '0' * 64}}, expect_error=True)
            global_settings = client.call('vpx_get_table_settings', {'path': original.name})
            old = global_settings['friction']
            new = 0.25 if old != 0.25 else 0.5
            global_plan = client.call('vpx_plan_table_property_edit', {'path': original.name, 'edit': {
                'expected_source_sha256': hashes[original], 'property': 'friction',
                'expected_value': old, 'new_value': new}})
            assert global_plan['old_value'] == old and global_plan['new_value'] == new
            assert not global_plan['apply_enabled']
            validated = client.call('vpx_validate_table_property_plan', {'path': original.name, 'plan': global_plan})
            assert validated['plan_id'] == global_plan['plan_id']
            global_plan['new_value'] = 0.75
            client.call('vpx_validate_table_property_plan', {'path': original.name, 'plan': global_plan}, expect_error=True)
            client.call('vpx_plan_batch', {'path': original.name, 'operations': []}, expect_error=True)
            client.call('vpx_validate_batch_plan', {'path': original.name, 'plan': {}}, expect_error=True)
            identical = client.call('vpx_compare_native', {'original': original.name, 'modified': original.name})
            assert identical['exact_file_match'] and identical['total_changed_streams'] == 0
            coverage = client.call('vpx_compare_coverage', {
                'original': original.name, 'modified': original.name})
            assert coverage['exact_file_match'] and coverage['outcome'] == 'exact_file_match'
            assert coverage['uncovered_areas'], coverage
            diff = client.call('vpx_compare_native', {'original': original.name, 'modified': modified.name, 'query': {'limit': 1}})
            assert diff['original']['sha256'] == hashes[original] and diff['modified']['sha256'] == hashes[modified]
            assert diff['total_changed_streams'] == diff['added_streams'] + diff['removed_streams'] + diff['modified_streams']
            assert len(diff['changes']) <= 1
            coverage = client.call('vpx_compare_coverage', {
                'original': original.name, 'modified': modified.name, 'query': {'limit': 1}})
            assert coverage['exact_file_match'] and coverage['outcome'] == 'exact_file_match'
            assert coverage['named_objects']['counts']['modified'] == 0
            client.call('vpx_compare_native', {'original': original.name, 'modified': '../outside.vpx'}, expect_error=True)
            for tool in ('vpx_compare_objects', 'vpx_compare_assets'):
                equal = client.call(tool, {'original': original.name, 'modified': original.name})
                assert equal['counts']['modified'] == equal['counts']['added'] == equal['counts']['removed'] == 0
                paged = client.call(tool, {'original': original.name, 'modified': modified.name,
                    'query': {'include_unchanged': True, 'limit': 1}})
                assert len(paged['rows']) <= 1
                assert paged['original']['sha256'] == hashes[original]
                client.call(tool, {'original': original.name, 'modified': '../outside.vpx'}, expect_error=True)
            client.call('vpx_compare_object_fields', {'original': original.name, 'modified': original.name,
                'name': ''}, expect_error=True)
            client.call('vpx_compare_object_fields', {'original': original.name, 'modified': '../outside.vpx',
                'name': 'LeftFlipper'}, expect_error=True)
            comparison = client.call('vpx_compare_tables', {'original': original.name, 'modified': modified.name})
            assert comparison['exit_success'], comparison
            client.call('vpx_get_script', {'path': '../outside.vpx'}, expect_error=True)
            client.call('vpx_get_script', {'path': str(original)}, expect_error=True)
            client.call('vpx_get_script', {'path': 'missing.vpx'}, expect_error=True)
            # A parser failure in a child must not terminate the MCP server.
            broken = root / 'Malformed.vpx'
            broken.write_bytes(b'not a compound VPX file')
            try:
                verification = client.call('vpx_verify_table', {'path': broken.name})
                # Structured unreadable-table result: invalid/unreadable fields,
                # never a raw CommandReport.
                assert verification['valid'] is False, verification
                assert verification['mac_state'] == 'unreadable', verification
                assert verification['error'], verification
                assert verification['runtime_tested'] is False, verification
                assert verification['script_lint']['available'] is False, verification
                client.call('vpx_table_summary', {'path': broken.name}, expect_error=True)
                client.call('vpx_list_streams', {'path': broken.name}, expect_error=True)
                assert client.call('vpx_table_summary', {'path': original.name})['schema_version'] == 1
                assert broken.read_bytes() == b'not a compound VPX file'
            finally:
                broken.unlink()
            assert all(digest(p) == before for p, before in hashes.items()), 'Table changed during read-only smoke test'
            assert set(root.iterdir()) == set(hashes), 'Unexpected sidecar files'
        finally:
            client.close()
    print(f'PASS: MCP handshake, {len(EXPECTED)} tools, path checks, worker failure recovery, and unchanged fixture hashes')
    check_local_apply(server, vpxtool)
    check_external_asset_inspection(server, vpxtool)
    check_source_write(server, vpxtool)
    check_structural_authoring(server, vpxtool)
    from copy_regression import global_copy_check
    with tempfile.TemporaryDirectory(prefix='global-copy-smoke-') as directory:
        fixture = pathlib.Path(directory) / 'source.vpx'
        subprocess.run([vpxtool, 'new', str(fixture)], check=True, timeout=120)
        result = global_copy_check(server, vpxtool, fixture)
        assert result['status'] == 'passed', result
    print('PASS: global property copy regression, independent readback and replay rejection')


if __name__ == '__main__':
    main()
