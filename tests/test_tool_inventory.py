"""Documentation count reconciliation used by scripts/tool_inventory.py."""
import importlib.util
import pathlib
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / 'scripts' / 'tool_inventory.py'


def load():
    spec = importlib.util.spec_from_file_location('tool_inventory', SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class DocumentationCountTests(unittest.TestCase):
    def test_write_capable_counts_are_spelled_out_as_words(self):
        module = load()
        self.assertEqual(module.word(8), 'eight')
        self.assertEqual(module.word(10), 'ten')
        self.assertEqual(module.word(11), 'eleven')
        self.assertEqual(module.word(12), '12')

    def test_document_reader_extracts_every_published_count(self):
        module = load()
        with tempfile.TemporaryDirectory() as directory:
            repo = pathlib.Path(directory)
            (repo / 'docs').mkdir()
            (repo / 'README.md').write_text(
                'exposes **144 MCP tools, including 134 read-only and ten write-capable tools**.\n'
                '| [Tool reference](docs/TOOL_REFERENCE.md) | All 144 tools and input conventions |\n',
                encoding='utf-8')
            (repo / 'docs' / 'CAPABILITIES.md').write_text(
                'The server exposes 144 MCP tools, including 134 read-only and ten write-capable tools.\n',
                encoding='utf-8')
            (repo / 'docs' / 'TOOL_REFERENCE.md').write_text(
                'The current working tree registers **144 tools**.\n', encoding='utf-8')
            counts = module.doc_counts(repo)
        self.assertEqual(counts['readme'], ['144', '134', 'ten', '144'])
        self.assertEqual(counts['capabilities'], ['144', '134', 'ten'])
        self.assertEqual(counts['tool_reference'], ['144'])

    def test_missing_statements_are_reported_as_none(self):
        module = load()
        with tempfile.TemporaryDirectory() as directory:
            repo = pathlib.Path(directory)
            (repo / 'docs').mkdir()
            for relative in ('README.md', 'docs/CAPABILITIES.md', 'docs/TOOL_REFERENCE.md'):
                (repo / relative).write_text('no counts here\n', encoding='utf-8')
            counts = module.doc_counts(repo)
        self.assertEqual(counts['readme'], [None, None, None, None])
        self.assertEqual(counts['capabilities'], [None, None, None])
        self.assertEqual(counts['tool_reference'], [None])


if __name__ == '__main__':
    unittest.main()
