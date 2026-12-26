"""Tests for scripts/vpinball_docs.py and the pinned Visual Pinball reference."""
import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPT = ROOT / 'scripts' / 'vpinball_docs.py'

REFERENCE = """# Script API Reference

## Table of Content
- [Globals](#globals)
- [Ball](#ball)

## Globals

### Variables

| Name | Type | Description |
| ---- | ---- | ----------- |
| *GameTime | int | game time |
| DMDWidth | int | dmd width |
| | | |

### Methods
- `Nudge(float Angle, float Force)`
- `UpdateMaterial(string, float wrapLighting,
               float scatterAngle)` - some upstream description that must not leak
- `StopSound(string)`

## Ball

### Variables
| Name | Type | Description |
| ---- | ---- | ----------- |
| *Name | string | |
| Radius | float | |

### Methods
- `Kick()` - kicks the ball

## Changelog

- `SomethingNew()` - must be ignored
"""


def load():
    spec = importlib.util.spec_from_file_location('vpinball_docs', SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ApiIndexTests(unittest.TestCase):
    def test_sections_carry_names_types_and_signatures_only(self):
        module = load()
        sections = module.api_sections(REFERENCE)
        self.assertEqual([name for name, _, _ in sections], ['Globals', 'Ball'])
        globals_section = sections[0]
        self.assertEqual(globals_section[1], [('*GameTime', 'int'), ('DMDWidth', 'int')])
        # The wrapped signature is joined and the upstream description is dropped.
        self.assertEqual(globals_section[2], [
            'Nudge(float Angle, float Force)',
            'UpdateMaterial(string, float wrapLighting, float scatterAngle)',
            'StopSound(string)',
        ])
        self.assertEqual(sections[1][2], ['Kick()'])

    def test_rendered_api_marks_read_only_properties_and_drops_the_changelog(self):
        module = load()
        rendered = module.render_api(REFERENCE)
        self.assertIn('## Globals', rendered)
        self.assertIn('| GameTime | int | read-only |', rendered)
        self.assertIn('| DMDWidth | int | read/write |', rendered)
        self.assertIn('| Radius | float | read/write |', rendered)
        self.assertIn('- `Kick()`', rendered)
        self.assertNotIn('SomethingNew', rendered)
        self.assertNotIn('some upstream description', rendered)
        self.assertIn(module.UPSTREAM_COMMIT, rendered)
        self.assertTrue(rendered.endswith('\n'))

    def test_upstream_manifest_lists_every_entry_with_its_blob_id(self):
        module = load()
        manifest = json.loads(module.render_upstream())
        self.assertEqual(manifest['schema_version'], 1)
        self.assertEqual(manifest['upstream_commit'], module.UPSTREAM_COMMIT)
        self.assertEqual(manifest['upstream_repository'], module.UPSTREAM_REPO)
        self.assertEqual(len(manifest['files']), len(module.UPSTREAM_ENTRIES))
        reference = manifest['api_reference']
        self.assertEqual(reference['file'], 'docs/Script API Reference.md')
        self.assertEqual(len(reference['blob_sha']), 40)
        kinds = {entry['kind'] for entry in manifest['files']}
        self.assertTrue({'markdown', 'text', 'directory'} <= kinds)
        for entry in manifest['files']:
            self.assertIn(module.UPSTREAM_COMMIT, entry['url'])

    def test_write_and_check_round_trip(self):
        module = load()
        with tempfile.TemporaryDirectory() as directory:
            repo = pathlib.Path(directory)
            source = repo / 'source'
            source.mkdir()
            (source / 'Script API Reference.md').write_text(REFERENCE, encoding='utf-8')
            module.ROOT = repo
            module.OUT = repo / 'docs' / 'vpinball'
            module.API_FILE = module.OUT / 'api.md'
            module.UPSTREAM_FILE = module.OUT / 'upstream.json'
            argv = sys.argv
            try:
                sys.argv = ['vpinball_docs.py', '--source', str(source), '--write']
                self.assertEqual(module.main(), 0)
                self.assertTrue(module.API_FILE.exists())
                self.assertTrue(module.UPSTREAM_FILE.exists())
                sys.argv = ['vpinball_docs.py', '--source', str(source), '--check']
                self.assertEqual(module.main(), 0)
                module.API_FILE.write_text('tampered\n', encoding='utf-8')
                self.assertEqual(module.main(), 1)
            finally:
                sys.argv = argv


class PinnedReferenceTests(unittest.TestCase):
    """The checked-in reference, the generator and the Rust module agree on the pin."""

    def test_checked_in_files_exist_and_match_the_pin(self):
        module = load()
        manifest = json.loads((ROOT / 'docs' / 'vpinball' / 'upstream.json').read_text(encoding='utf-8'))
        self.assertEqual(manifest['upstream_commit'], module.UPSTREAM_COMMIT)
        api = (ROOT / 'docs' / 'vpinball' / 'api.md').read_text(encoding='utf-8')
        self.assertIn(module.UPSTREAM_COMMIT, api)
        self.assertIn('## Globals', api)
        self.assertIn('## Wall', api)
        rust = (ROOT / 'src' / 'vpinball_docs.rs').read_text(encoding='utf-8')
        self.assertIn('UPSTREAM_COMMIT: &str = "%s"' % module.UPSTREAM_COMMIT, rust)
        for chapter in ('overview', 'physics', 'rendering', 'scripting', 'api', 'formats', 'changelog'):
            path = ROOT / 'docs' / 'vpinball' / ('%s.md' % chapter)
            self.assertTrue(path.exists(), chapter)
            self.assertIn('include_str!("../docs/vpinball/%s.md")' % chapter, rust)
            text = path.read_text(encoding='utf-8')
            self.assertTrue(text.startswith('# '), chapter)
            self.assertIn('vpinball/vpinball', text, chapter)


if __name__ == '__main__':
    unittest.main()
