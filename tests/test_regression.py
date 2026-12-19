"""Unit tests for the regression runner; no licensed fixtures needed."""
import pathlib
import tempfile
import unittest
from regression import collect_files, extract_version, page_check, RegressionFailure


class MockClient:
    def __init__(self, pages):
        self.pages = iter(pages)
        self.arguments = []

    def call(self, tool, args):
        self.arguments.append(args)
        return next(self.pages)


def page(count, rows, next_index):
    return {'schema_version': 1, 'total_entries': count,
            'entries': rows, 'next_index': next_index}


class RegressionTests(unittest.TestCase):
    def test_extracts_only_version_token_from_command_output(self):
        self.assertEqual(extract_version(r'C:\Tools\vpxtool.exe version 0.40.6'), '0.40.6')
        self.assertEqual(extract_version('vpx-mcp 0.1.0-beta.1'), '0.1.0-beta.1')
        self.assertIsNone(extract_version('version unavailable'))

    def test_cursor_progress_and_partial_coverage(self):
        client = MockClient([page(3, [1, 2], 2), page(3, [3], None)])
        result = page_check(client, 'catalog', 'fixture.vpx', {'limit': 2},
                            'total_entries', 'entries', 'next_index', 'start_index', 2)
        self.assertEqual(result, {'count': 3, 'pages': 2, 'complete': True})
        self.assertEqual(client.arguments[1]['query']['start_index'], 2)
        client = MockClient([page(3, [1, 2], 2)])
        result = page_check(client, 'catalog', 'fixture.vpx', {'limit': 2},
                            'total_entries', 'entries', 'next_index', 'start_index', 1)
        self.assertFalse(result['complete'])

    def test_bad_cursor_and_incomplete_final_page(self):
        for pages in [[page(2, [1], 0), page(2, [2], 0)], [page(2, [1], None)]]:
            with self.assertRaises(RegressionFailure):
                page_check(MockClient(pages), 'catalog', 'fixture.vpx', {'limit': 1},
                           'total_entries', 'entries', 'next_index', 'start_index', 3)

    def test_duplicate_and_outside_paths(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d).resolve()
            inside = root / 'table.vpx'
            inside.touch()
            self.assertEqual(collect_files(root, ['table.vpx']), [inside])
            for paths in [['table.vpx', './table.vpx'], [str(inside)]]:
                with self.assertRaises(ValueError):
                    collect_files(root, paths)
            with tempfile.TemporaryDirectory() as other:
                outside = pathlib.Path(other) / 'outside.vpx'
                outside.touch()
                import os
                try:
                    relative = os.path.relpath(outside, root)
                except ValueError:  # Windows volumes may differ.
                    return
                with self.assertRaises(ValueError):
                    collect_files(root, [relative])


if __name__ == '__main__':
    unittest.main()
