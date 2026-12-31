#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""TOOLCHAIN-LICENSES: the licenses of what the compilers put into panpak and panpak-stub, which Cargo.lock does not name: the Rust standard library with the crates inside it, and musl
and the runtime of Zig.

    scripts/toolchain-licenses.py          writes the file (it downloads the sources of the crates from crates.io)
    scripts/toolchain-licenses.py --check  reads the pinned toolchain and Zig, and fails when the file does not name what they have

The crates are read from the libraries of the toolchain (`lib<name>-*.rlib` and the paths of the sources inside them), not from the COPYRIGHT-library.html beside it, which misses some
(addr2line and miniz_oxide in 1.99.1). Run it again when rust-toolchain.toml or tools/requirements-zig.txt changes: the check says so.
"""
import io
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tomllib
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
FILE = ROOT / 'TOOLCHAIN-LICENSES'
TARGET = 'x86_64-unknown-linux-musl'
# Parts of the source of Rust itself: the text of the standard library covers them, but for compiler_builtins, which has a part of its own.
OF_RUST = {'alloc', 'compiler_builtins', 'core', 'panic_abort', 'panic_unwind', 'proc_macro', 'profiler_builtins', 'rustc_std_workspace_alloc', 'rustc_std_workspace_core',
           'rustc_std_workspace_std', 'std', 'std_detect', 'sysroot', 'test', 'unwind'}
PATH = re.compile(rb'/rust/deps/([A-Za-z0-9_-]+?)-([0-9]+\.[0-9]+\.[0-9]+)')


def rust():
    return tomllib.loads((ROOT / 'rust-toolchain.toml').read_text())['toolchain']['channel']


def zig():
    return re.search(r'^ziglang==([0-9]+\.[0-9]+\.[0-9]+)', (ROOT / 'tools/requirements-zig.txt').read_text(), re.M)[1]


def sysroot():
    return Path(subprocess.run(['rustc', f'+{rust()}', '--print', 'sysroot'], check=True, capture_output=True, text=True).stdout.strip())


def crates():
    """{name: version} of the crates of others in the standard library; the version is None when the library does not say it."""
    names, versions = set(), {}
    for lib in sorted((sysroot() / f'lib/rustlib/{TARGET}/lib').glob('lib*.rlib')):
        names.add(lib.name[3:].rsplit('-', 1)[0])
        for name, version in PATH.findall(lib.read_bytes()):
            versions.setdefault(name.decode(), set()).add(version.decode())
    if not {'std', 'core'} <= names:
        sys.exit(f'the libraries of Rust {rust()} for {TARGET} are not here')
    out = {}
    for name in sorted(names - OF_RUST):
        found = versions.get(name) or versions.get(name.replace('_', '-')) or {None}
        # Where a path is cut at the version, the digits of what follows it seem to be of the version: the shortest one is the start of those.
        found = {v for v in found if not any(o and o != v and v.startswith(o) for o in found)}
        if len(found) != 1:
            sys.exit(f'{name}: more than one version: {sorted(found)}')
        out[name.replace('_', '-') if name.replace('_', '-') in versions else name] = found.pop()
    return out


def parts():
    """What is not a crate of others, each with its heading: written here by hand, so whoever changes how the programs are linked looks at it."""
    return {
        'std': f'The Rust standard library {rust()}  [MIT OR Apache-2.0]',
        'unicode': 'library/core/src/unicode of the Rust standard library  [Unicode-3.0]',
        'builtins': f'compiler_builtins of the Rust standard library {rust()}  [MIT AND Apache-2.0 WITH LLVM-exception AND (MIT OR Apache-2.0)]',
        'unwind': f'LLVM libunwind, as in Zig {zig()}  [Apache-2.0 WITH LLVM-exception]',
        'musl': f'musl, as in Zig {zig()}  [MIT]',
        'zig': f'Zig {zig()}  [MIT]',
    }


def heading(name, version):
    return f'  - {name} {version}'


def fetch(url):
    ask = urllib.request.Request(url, headers={'User-Agent': 'license-texts'})
    with urllib.request.urlopen(ask, timeout=60) as r:
        return r.read(20 << 20)


def texts(name, version):
    """The license files of a crate, from its source. Of a crate with a choice only the MIT text, which is one of the two that Panpak has too."""
    data = fetch(f'https://static.crates.io/crates/{name}/{name}-{version}.crate')
    with tarfile.open(fileobj=io.BytesIO(data), mode='r:gz') as tar:
        top = f'{name}-{version}/'
        files = {m.name[len(top):]: m for m in tar.getmembers() if m.isfile() and m.name.startswith(top)}
        license = tomllib.loads(tar.extractfile(files['Cargo.toml']).read().decode())['package']['license']
        wanted = [n for n in files if '/' not in n and n.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'COPYRIGHT', 'NOTICE'))]
        if any('MIT' in n.upper() for n in wanted) and re.search(r'\bMIT\b', license) and ' AND ' not in license:
            wanted = [n for n in wanted if 'MIT' in n.upper() or n.upper().startswith(('COPYRIGHT', 'NOTICE'))]
        if not wanted:
            sys.exit(f'{name} {version} has no text of its license')
        return license, [tar.extractfile(files[n]).read().decode().strip('\n') for n in sorted(wanted)]


def find_zig():
    out = subprocess.run(['bash', '-c', '. scripts/zig-env.sh; zig_check >&2 && echo "$PANPAK_ZIG"', str(ROOT / 'scripts/x')], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return Path(out.strip().splitlines()[-1]).parent


def make():
    docs = sysroot() / 'share/doc/rust/licenses'
    home = find_zig()
    out = ['TOOLCHAIN LICENSES', '', f'panpak and panpak-stub also contain parts of the tools that build them: the standard library of Rust {rust()}, the crates inside it, and the C library musl,',
           f'the libunwind of LLVM and the runtime of Zig {zig()}. This file is made by scripts/toolchain-licenses.py.']

    def part(title, *bodies):
        out.extend(['', '=' * 80, title, *(x for b in bodies for x in ('', b))])

    head = parts()
    # The template of the toolchain has a line for a name: the names are above.
    mit = '\n'.join(l for l in (docs / 'MIT.txt').read_text().strip('\n').splitlines() if '<copyright holders>' not in l)
    part(f'{head["std"]}\n\nCopyright (c) The Rust Project Developers (see https://thanks.rust-lang.org)\nlibrary/backtrace: Copyright (c) 2014 Alex Crichton\n'
         'library/std/src/sync/mpmc: Copyright (c) 2019 The Crossbeam Project Developers', mit)
    part(f'{head["unicode"]}\n\nCopyright (c) 1991-2024 Unicode, Inc', (docs / 'Unicode-3.0.txt').read_text().strip('\n'))
    for name, version in crates().items():
        if not version:
            named = set(re.findall(rf'📦 {re.escape(name)}-([0-9.]+)<', (docs.parent / 'COPYRIGHT.html').read_text()))
            if len(named) != 1:
                sys.exit(f'{name}: the toolchain does not say which version: {sorted(named)}')
            version = named.pop()
        license, bodies = texts(name, version)
        part(f'Used by the Rust standard library:\n{heading(name, version)}  [{license}]', *bodies)
    part(head['builtins'], fetch(f'https://raw.githubusercontent.com/rust-lang/rust/{rust()}/library/compiler-builtins/LICENSE.txt').decode().strip('\n'))
    part(head['unwind'], (home / 'lib/libunwind/LICENSE.TXT').read_text().strip('\n'))
    part(head['musl'], (home / 'lib/libc/musl/COPYRIGHT').read_text().strip('\n'))
    part(head['zig'], (home / 'LICENSE').read_text().strip('\n'))
    FILE.write_text('\n'.join(out) + '\n')


def check(text):
    """What the file does not name, in words."""
    # Each part is its heading and the text below it, to the next line of "=".
    blocks = [b.strip('\n') for b in text.split('\n' + '=' * 80 + '\n')[1:]]

    def there(start):
        return any(any(l.startswith(start) for l in b.splitlines()[:2]) and len(b) > 800 for b in blocks)

    missing = [h for h in parts().values() if not there(h)]
    missing += [heading(n, v or '(any version)').strip(' -') for n, v in crates().items() if not there(heading(n, v or ''))]
    return missing


def main():
    if sys.argv[1:] not in ([], ['--check']):
        sys.exit(__doc__)
    if not sys.argv[1:]:
        make()
    text = FILE.read_text()
    # The check itself: a name that is taken out is missed.
    first = next(iter(crates()))
    assert check(text.replace(f'- {first} ', '- x ')), 'a crate that is not named'
    at = text.index(parts()['unwind'])
    assert check(text[:at] + parts()['unwind'] + text[text.index('\n' + '=' * 80 + '\nmusl', at):]), 'a part without its text'
    missing = check(text)
    if missing:
        sys.exit('TOOLCHAIN-LICENSES does not name: ' + ', '.join(missing) + '. Make it again: scripts/toolchain-licenses.py')
    print(f'TOOLCHAIN-LICENSES names the standard library of Rust {rust()}, its {len(crates())} crates, musl, libunwind and Zig {zig()} PASS')


if __name__ == '__main__':
    main()
