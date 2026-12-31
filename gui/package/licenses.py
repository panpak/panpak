#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The licenses of the crates that are compiled into the Panpak app: `licenses.py` prints the file that its package carries. Made from gui/Cargo.lock and from the sources of the
crates, so there is no list to keep by hand; a crate without the text of its license stops it."""
import json
from pathlib import Path
import subprocess
import sys

GUI = Path(__file__).resolve().parents[1]
NAME = 'THIRD-PARTY-LICENSES'
TEXTS = ('LICENSE', 'LICENCE', 'COPYING', 'COPYRIGHT', 'NOTICE', 'UNLICENSE')
# x86_64 is what is built today (PANPAK-FORMAT.md); aarch64 can only add names.
TARGETS = ('x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu')


def crates():
    """The crates that the app is compiled from, without the ones that only its tests or a build script need: a macro counts, because its output is in the program."""
    found = {}
    for target in TARGETS:
        out = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', target, '--manifest-path', GUI / 'Cargo.toml'], check=True, stdout=subprocess.PIPE).stdout
        meta = json.loads(out)
        packages = {p['id']: p for p in meta['packages']}
        nodes = {n['id']: n for n in meta['resolve']['nodes']}
        todo, seen = [meta['resolve']['root']], set()
        while todo:
            one = todo.pop()
            if one not in seen:
                seen.add(one)
                todo += [d['pkg'] for d in nodes[one]['deps'] if any(k['kind'] is None for k in d['dep_kinds'])]
        found |= {(packages[i]['name'], packages[i]['version']): packages[i] for i in seen - {meta['resolve']['root']}}
    return [found[k] for k in sorted(found)]


def title(crate):
    return f'  - {crate["name"]} {crate["version"]}  [{crate["license"]}]'


def text(of=None):
    """The file: each text once, after the crates that have it."""
    texts = {}
    for c in crates() if of is None else of:
        folder = Path(c['manifest_path']).parent
        files = sorted(p for p in folder.iterdir() if p.is_file() and p.name.upper().startswith(TEXTS))
        if not files or not c['license']:
            sys.exit(f'{c["name"]} {c["version"]} does not say its license, or has no text of it')
        for p in files:
            texts.setdefault(p.read_text().strip('\n'), []).append(title(c))
    out = ['THIRD-PARTY LICENSES', '', 'The Panpak app includes the crates listed below. Each text follows the crates that carry it.']
    for body, who in sorted(texts.items(), key=lambda t: (t[1], t[0])):
        out += ['', '=' * 80, 'Used by:', *who, '', body]
    return '\n'.join(out) + '\n'


if __name__ == '__main__':
    sys.stdout.write(text())
