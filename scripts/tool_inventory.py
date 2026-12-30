"""Generate the MCP tool inventory from a live tools/list and check the docs.

The published counts in README, CAPABILITIES and TOOL_REFERENCE are derived
from this inventory rather than typed by hand. The script starts the server
with the full tool profile, lists tools and exits non-zero when a document
disagrees with the verified inventory or when a registered tool is missing
from the profile categories.
"""
import argparse
import json
import os
import pathlib
import queue
import re
import subprocess
import sys
import tempfile
import threading

DOCUMENTS = {
    'readme': 'README.md',
    'capabilities': 'docs/CAPABILITIES.md',
    'tool_reference': 'docs/TOOL_REFERENCE.md',
}


class Client:
    def __init__(self, server, env):
        self.process = subprocess.Popen([server], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        text=True, encoding='utf-8', env=env, bufsize=1)
        self.incoming = queue.Queue()
        self.request_id = 0
        threading.Thread(target=self._read, daemon=True).start()
        self.request('initialize', {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'tool-inventory', 'version': '1'}})

    def _read(self):
        for line in self.process.stdout:
            self.incoming.put(line)
        self.incoming.put(None)

    def request(self, method, params):
        self.request_id += 1
        self.process.stdin.write(json.dumps(
            {'jsonrpc': '2.0', 'id': self.request_id, 'method': method, 'params': params}) + '\n')
        self.process.stdin.flush()
        while True:
            line = self.incoming.get(timeout=120)
            if line is None:
                raise RuntimeError('MCP server exited before replying')
            message = json.loads(line)
            if message.get('id') == self.request_id:
                return message

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.process.stdout.close()


def inventory(server, profiles):
    """Lists every tool with the full profile and with each single profile."""
    base = {key: value for key, value in os.environ.items()
            if key not in {'VPX_TOOL_PROFILES', 'VPX_TABLES_ROOT'}}
    # Tool discovery needs a readable root; an empty temporary directory keeps
    # the inventory independent of any local table collection.
    with tempfile.TemporaryDirectory() as root:
        base['VPX_TABLES_ROOT'] = root
        return _inventory(server, profiles, base)


def _inventory(server, profiles, base):
    client = Client(server, base)
    try:
        tools = client.request('tools/list', {})['result']['tools']
    finally:
        client.close()
    names = sorted(tool['name'] for tool in tools)
    read_only = sorted(tool['name'] for tool in tools
                       if tool.get('annotations', {}).get('readOnlyHint'))
    category = {}
    for profile in profiles:
        scoped = dict(base)
        scoped['VPX_TOOL_PROFILES'] = profile
        client = Client(server, scoped)
        try:
            listed = client.request('tools/list', {})['result']['tools']
        finally:
            client.close()
        category[profile] = sorted(tool['name'] for tool in listed)
    return {
        'schema_version': 1,
        'tool_count': len(names),
        'read_only_count': len(read_only),
        'write_capable_count': len(names) - len(read_only),
        'write_capable': [name for name in names if name not in set(read_only)],
        'names': names,
        'profiles': category,
    }


def word(count):
    words = {0: 'zero', 1: 'one', 2: 'two', 3: 'three', 4: 'four', 5: 'five', 6: 'six',
             7: 'seven', 8: 'eight', 9: 'nine', 10: 'ten', 11: 'eleven'}
    return words.get(count, str(count))


def doc_counts(repo):
    """Extracts the published tool totals and the read/write split."""
    patterns = {
        'readme': [
            re.compile(r'\*\*(\d+) MCP tools, including (\d+) read-only and (\w+) write-capable'),
            re.compile(r'All (\d+) tools and input conventions'),
        ],
        'capabilities': [
            re.compile(r'exposes (\d+) MCP tools, including (\d+) read-only and (\w+) write-capable'),
        ],
        'tool_reference': [
            re.compile(r'registers \*\*(\d+) tools\*\*'),
        ],
    }
    found = {}
    for key, relative in DOCUMENTS.items():
        text = (repo / relative).read_text(encoding='utf-8')
        counts = []
        for pattern in patterns[key]:
            match = pattern.search(text)
            counts.extend(match.groups() if match else [None] * pattern.groups)
        found[key] = counts
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', required=True, help='Path to a built vpx-mcp executable')
    parser.add_argument('--report', help='Write the inventory JSON to this path')
    parser.add_argument('--repo', default='.', help='Repository root holding the documentation')
    args = parser.parse_args()
    server = pathlib.Path(args.server).resolve(strict=True)
    repo = pathlib.Path(args.repo).resolve(strict=True)
    data = inventory(str(server), ['inspect', 'audit', 'author', 'optimize', 'project', 'cabinet'])
    covered = set()
    for names in data['profiles'].values():
        covered.update(names)
    uncovered = sorted(set(data['names']) - covered)
    counts = doc_counts(repo)
    problems = []
    if uncovered:
        problems.append(f'tools not covered by any profile: {uncovered}')
    expected = {
        'readme': [str(data['tool_count']), str(data['read_only_count']),
                   word(data['write_capable_count']), str(data['tool_count'])],
        'capabilities': [str(data['tool_count']), str(data['read_only_count']),
                         word(data['write_capable_count'])],
        'tool_reference': [str(data['tool_count'])],
    }
    for key, values in expected.items():
        if counts[key] != values:
            problems.append(f'{DOCUMENTS[key]} publishes {counts[key]} but the inventory is {values}')
    data['documented'] = counts
    if args.report:
        report = pathlib.Path(args.report)
        if report.exists():
            print(f'INVENTORY_OUTPUT_ERROR: {report} already exists', file=sys.stderr)
            return 4
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(json.dumps(data, indent=2) + '\n', encoding='utf-8')
    print(json.dumps({key: value for key, value in data.items() if key != 'names'}, indent=2))
    for problem in problems:
        print(f'TOOL_INVENTORY_MISMATCH: {problem}', file=sys.stderr)
    return 1 if problems else 0


if __name__ == '__main__':
    raise SystemExit(main())
