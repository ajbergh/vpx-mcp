"""Generate and check the pinned Visual Pinball reference data in docs/vpinball.

Two generated files live next to the hand-written chapters:

* docs/vpinball/api.md       the script API surface (elements, property names and
                             types, method signatures) parsed from the upstream
                             `docs/Script API Reference.md` at the pinned commit
* docs/vpinball/upstream.json the upstream `docs/` listing at the same commit
                             (name, kind, size and git blob sha of every entry)

Only factual data is carried over: names, type and parameter lists, sizes and
git object ids. The upstream prose is not copied, because the Visual Pinball
documentation is not published under a licence this repository can adopt (see
docs/vpinball/README.md).

Usage:
    python scripts/vpinball_docs.py --source <dir> --write     # regenerate from a local docs/ copy
    python scripts/vpinball_docs.py --source <dir> --check     # fail when the checked-in files differ
    python scripts/vpinball_docs.py --write                    # download the pinned files first
    python scripts/vpinball_docs.py --check                    # download, then check
"""
import argparse
import json
import pathlib
import re
import sys
import urllib.parse
import urllib.request

UPSTREAM_REPO = 'https://github.com/vpinball/vpinball'
UPSTREAM_COMMIT = 'e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779'
UPSTREAM_DATE = '2026-12-25'
UPSTREAM_REFERENCE = 'Script API Reference.md'

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = ROOT / 'docs' / 'vpinball'
API_FILE = OUT / 'api.md'
UPSTREAM_FILE = OUT / 'upstream.json'

# The upstream listing of docs/ at UPSTREAM_COMMIT: (name, kind, size, blob sha).
UPSTREAM_ENTRIES = [
("Accelerometer Velocity Input Tech Note.md", "markdown", 22926, "ce68d21a1156386d75085cfb6e887c9a76bea9ad"),
    ("Accelerometer Velocity Input User Guide.md", "markdown", 3487, "8e99c7d07157c3c01b269d0798d30b47add9ab9d"),
    ("Build Differences.md", "markdown", 3823, "349c3a6963344dc4f5c222dd5a32da9d27898c6f"),
    ("Changelog.txt", "text", 198682, "2b3ba2a5ef8d0352b2501779a08041fbcd271d87"),
    ("Changelog_Scripts.txt", "text", 28853, "1be4efc8fcd605f539f9523506cbdb9cf0cd2ef8"),
    ("Command Line.md", "markdown", 5193, "4e9ceb096b349151293dcfa688c567dd8a7a5847"),
    ("CommandLineParameters.txt", "text", 2256, "35ae372cef97461228a8b72d44b346eda302288f"),
    ("CommandReference.txt", "text", 56074, "f1f7cfbd1b28afb37a07b98b840424069f156abd"),
    ("FileLayout.md", "markdown", 13807, "f7160969a967d319fd0a19f255ab2611ee7eb1cb"),
    ("Frontend.md", "markdown", 27612, "2e7bf5820229ca69c781306c18077a15f740f63f"),
    ("Hotkeys.txt", "text", 2334, "72e261740a68f3fc5da6ebddd08a6108d5dc5a1c"),
    ("JP's VPX Physics 2026 EM Materials.mat", "other", 1848, "d1fb7cacdb1a8a9ac5abce7b15538a360ad24b87"),
    ("JP's VPX Physics 2026 EM Table physics.vpp", "other", 913, "2d38eb24c3aeacd40a302b22717967a0d4a1d480"),
    ("JP's VPX Physics 2026 SS Materials.mat", "other", 1848, "c8fbdadd24e344fe415e120f44d3ef8ec091cf20"),
    ("JP's VPX Physics 2026 SS Table physics.vpp", "other", 913, "6b5ce5f10ca040d9fb0073b4214487bd26aeeba8"),
    ("JP's VPX Physics 2026.pdf", "pdf", 758158, "23d57e66f56b8e2a8bdf9ce0447f21c6b260c441"),
    ("Latency.md", "markdown", 9373, "f473c64f6590825d3fd075cddb9ce26136c4ec28"),
    ("Lights.md", "markdown", 2474, "5f3e5c93b86b341132cccba81f9d5cd523d20560"),
    ("LiveUI.md", "markdown", 12254, "f284a013f577302c22d6afd86dd4629be45b2e2d"),
    ("Mobile.md", "markdown", 17387, "dd7940a92e1839854776cae8df55bca5a47f1e0e"),
    ("New Plunger Documentation.pdf", "pdf", 555960, "f908dc6eb4cb71f2c88e4bceda40e633dd02947d"),
    ("Nudge Test and Calibration.vpx", "table", 4747264, "ec07fac17618749adc5bb0852b33b39ab42fd705"),
    ("Open Pinball Device User Guide.md", "markdown", 5796, "701929ff58d669497b8b7b9e4d356a6e0cbe82a8"),
    ("PhysicValues.txt", "text", 4234, "38052c0c0ab10111dcb38b8e2c1a513d13bfc9e1"),
    ("PhysicsPM5.txt", "text", 9270, "fde3f1b5644a354bf4dea9ac73aade7b882e978a"),
    ("Plunger Velocity Input Tech Note.md", "markdown", 7365, "c778498d15744d63c8e9322cd57759d15f93f264"),
    ("Plunger Velocity Input User Guide.md", "markdown", 2270, "447da269a326261412d93a9d5268952539df7592"),
    ("README.md", "markdown", 1237, "e1dd919c61497a50f717c59441ac740167c14fff"),
    ("RegistryKeys.txt", "text", 1130, "8b58e7eb74bbc3c0693add5096ebb56bd333739d"),
    ("Screen Size Calibration.vpx", "table", 512000, "2a459ef1a67a542e85c72d8ec852d800145c2e12"),
    ("Script API Reference.md", "markdown", 59959, "b4581a3cb8d9edce63b730c0cd50612bcc872d09"),
    ("Scripts.txt", "text", 19101, "6a99592e87e529eba958c93dbeb6b1eb8173459a"),
    ("Stereo.md", "markdown", 9144, "0f7f0d73850a1b6b4bcc4e03b876f06ee747f9a9"),
    ("Upgrading Table 10.8.md", "markdown", 8900, "e7f627e38b8f6bab3964d053d010144978c1ff8f"),
    ("Upgrading Table 10.9.0.md", "markdown", 16279, "38bf4cb6149d2b2ed18faf348988e96e86106679"),
    ("VPZ File Format.md", "markdown", 7162, "a660694aba6979bbb4a47cb87269119372ba23d7"),
    ("VR.md", "markdown", 11870, "bdf426f54011188d64afc807dc63453ddaca5c05"),
    ("View Setup.md", "markdown", 3599, "98929694ed0c59555e2ce9955caf1f0a52276553"),
    ("img", "directory", 0, "561f4fca54731402ff57e099ea9546f0533a1a29"),
    ("license.txt", "text", 16039, "ed9b745ceb312712bce032a6c57b799bdd55e92f"),
]


def download_pinned(source):
    """Fetches the pinned text documents of the upstream docs/ folder."""
    source = pathlib.Path(source)
    source.mkdir(parents=True, exist_ok=True)
    for name, kind, _size, _sha in UPSTREAM_ENTRIES:
        if kind not in ('markdown', 'text'):
            continue
        target = source / name
        if target.exists():
            continue
        url = '%s/raw/%s/docs/%s' % (UPSTREAM_REPO, UPSTREAM_COMMIT,
                                     urllib.parse.quote(name))
        with urllib.request.urlopen(url, timeout=60) as response:
            target.write_bytes(response.read())
    return source


API_PREAMBLE = """# Visual Pinball 10.9 script API surface (generated)

Generated by `scripts/vpinball_docs.py` from the upstream
`docs/Script API Reference.md` at commit `{commit}`. It is a factual index of
the API surface — element names, property names and types, method signatures —
not a copy of the upstream prose; the descriptions and notes stay in the
upstream reference:

{url}

Conventions carried over from the upstream reference:

- a property marked `read-only` is written with a leading `*` upstream: the
  script cannot change it (it may often still be read);
- every other property can be written from the script;
- the *Globals* section holds the table-wide variables and methods; the other
  sections hold the properties of that element type and their methods.

"""


def api_sections(reference_text):
    """Parses the upstream reference into [(element, properties, methods)]."""
    sections = []
    element = None
    mode = None
    pending = None
    for line in reference_text.splitlines():
        if pending is not None:
            pending += ' ' + line.strip()
            if '`' in line:
                element[2].append(pending.split('`')[0].strip())
                pending = None
            continue
        heading = re.match(r'^## (.+?)\s*$', line)
        if heading:
            name = heading.group(1).strip()
            if name == 'Changelog':
                break
            element = None
            if name != 'Table of Content':
                element = (name, [], [])
                sections.append(element)
            mode = None
            continue
        if element is None:
            continue
        if line.startswith('### Variables'):
            mode = 'properties'
            continue
        if line.startswith('### Methods'):
            mode = 'methods'
            continue
        if line.startswith('### '):
            mode = None
            continue
        if mode == 'properties' and line.startswith('|'):
            cells = [cell.strip() for cell in line.strip('|').split('|')]
            name = cells[0] if cells else ''
            if len(cells) < 2 or not name or name == 'Name' or set(name) <= set('-: '):
                continue
            element[1].append((name, cells[1]))
        elif mode == 'methods' and line.startswith('- '):
            method = re.match(r'^-\s*`(.+)$', line)
            if method:
                text = method.group(1)
                if '`' in text:
                    element[2].append(text.split('`')[0].strip())
                else:
                    pending = text.strip()
    if pending is not None and element is not None:
        element[2].append(pending)
    return sections


def render_api(reference_text):
    parts = [API_PREAMBLE.format(
        commit=UPSTREAM_COMMIT,
        url='%s/blob/%s/docs/%s' % (UPSTREAM_REPO, UPSTREAM_COMMIT,
                                    urllib.parse.quote(UPSTREAM_REFERENCE)))]
    for name, properties, methods in api_sections(reference_text):
        parts.append('## %s\n' % name)
        if properties:
            parts.append('| Property | Type | Access |\n| --- | --- | --- |')
            for property_name, property_type in properties:
                read_only = property_name.startswith('*')
                parts.append('| %s | %s | %s |' % (
                    property_name.lstrip('*'), property_type or '?',
                    'read-only' if read_only else 'read/write'))
            parts.append('')
        if methods:
            parts.append('Methods:\n')
            for method in methods:
                parts.append('- `%s`' % method)
            parts.append('')
    return '\n'.join(parts).rstrip('\n') + '\n'


def render_upstream():
    reference_sha = next(sha for name, _kind, _size, sha in UPSTREAM_ENTRIES
                         if name == UPSTREAM_REFERENCE)
    files = [{
        'name': name,
        'kind': kind,
        'size': size,
        'blob_sha': sha,
        'url': '%s/blob/%s/docs/%s' % (UPSTREAM_REPO, UPSTREAM_COMMIT,
                                       urllib.parse.quote(name)),
    } for name, kind, size, sha in UPSTREAM_ENTRIES]
    return json.dumps({
        'schema_version': 1,
        'upstream_repository': UPSTREAM_REPO,
        'upstream_commit': UPSTREAM_COMMIT,
        'upstream_commit_date': UPSTREAM_DATE,
        'api_reference': {
            'file': 'docs/' + UPSTREAM_REFERENCE,
            'blob_sha': reference_sha,
            'url': '%s/blob/%s/docs/%s' % (UPSTREAM_REPO, UPSTREAM_COMMIT,
                                           urllib.parse.quote(UPSTREAM_REFERENCE)),
        },
        'files': files,
        'note': ('Listing of the upstream docs/ folder at the pinned commit. '
                 'Only factual metadata is recorded (names, kinds, sizes and git '
                 'blob ids); the upstream text is not copied, see docs/vpinball/README.md.'),
    }, indent=2) + '\n'


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--source',
                        help='local copy of the upstream docs/ folder; downloaded at '
                             'the pinned commit when omitted')
    parser.add_argument('--write', action='store_true',
                        help='write docs/vpinball/api.md and docs/vpinball/upstream.json')
    parser.add_argument('--check', action='store_true',
                        help='fail when the checked-in generated files differ')
    args = parser.parse_args()
    if not args.write and not args.check:
        parser.error('give --write, --check or both')
    source = args.source
    if not source:
        import tempfile
        source = download_pinned(pathlib.Path(tempfile.mkdtemp(prefix='vpinball-docs-')))
    reference = (pathlib.Path(source) / UPSTREAM_REFERENCE).read_text(encoding='utf-8')
    generated = ((API_FILE, render_api(reference)), (UPSTREAM_FILE, render_upstream()))
    problems = []
    for path, content in generated:
        if args.write:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding='utf-8', newline='\n')
        if args.check:
            current = path.read_text(encoding='utf-8') if path.exists() else None
            if current != content:
                problems.append(str(path.relative_to(ROOT)))
    for problem in problems:
        print('VPINBALL_DOCS_MISMATCH: %s differs from the pinned generation' % problem,
              file=sys.stderr)
    return 1 if problems else 0


if __name__ == '__main__':
    raise SystemExit(main())
