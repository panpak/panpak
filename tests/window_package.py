#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""What the package of the Panpak app may do (PANPAK-FORMAT.md §9.11): `window_package.py <package>`. It prints the permissions of the package and fails when there is
one that was not decided, or another part or key that gives an app something: folders, names on the bus, sound, X11 where there is Wayland, the internet, full access, a file type or an address that it opens. It checks no signature. `--release` before the package: it was also made from the last commit here. With no package it reads
the recipe (gui/package/panpak.toml), which is what the CI does. In both it looks for the licenses of every crate that is compiled into the app."""
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'gui/package'))
import licenses  # noqa: E402
MAY = {'x11': 'fallback'}
# Everything that the manifest of the package may have. What is new is refused until somebody decides about it.
KNOWN = {'app', 'format', 'release', 'runtime', 'trust', 'host', 'abi', 'desktop', 'license', 'provenance', 'permissions', 'env', 'update', 'sbom'}
KEYS = {'desktop': {'icons', 'wm_class', 'icon_svg'}, 'host': {'arch', 'glibc'}, 'update': set(), 'abi': {'modules', 'needs'}}
ENV = {'XDG_DATA_DIRS', 'GSETTINGS_SCHEMA_DIR', 'GSETTINGS_BACKEND', 'GDK_PIXBUF_MODULE_FILE'}  # of the toolkit gtk4 (panpak/src/source/collect.rs)


def problems(man):
    """What the manifest gives beyond what was decided, in words."""
    has = man.get('permissions', {})
    out = [f'permissions.{k} = {v!r}' for k, v in has.items() if MAY.get(k) != v]
    out += [f'permissions.{k} is missing' for k in MAY if k not in has]
    out += [f'[{k}]' for k in man if k not in KNOWN]
    out += [f'{part}.{k} = {v!r}' for part, may in KEYS.items() for k, v in man.get(part, {}).items() if k not in may]
    out += [f'env.{k}' for k in man.get('env', {}) if k not in ENV]
    if man['app']['id'] != 'org.panpak.Panpak':
        out.append(f'app.id = {man["app"]["id"]!r}')
    return out


def unzstd(data):
    return subprocess.run(['zstd', '-dc'], input=data, stdout=subprocess.PIPE, check=True).stdout


def file_of(data, path):
    """The bytes of a file of the package (PANPAK-FORMAT.md §2 and §4), or None."""
    off, size = struct.unpack_from('<QQ', data, len(data) - 64)
    raw = unzstd(data[off:off + size])
    name = path.encode()
    at = raw.find(struct.pack('<H', len(name)) + name)
    if at < 0:
        return None
    kind, _mode, length, n = struct.unpack_from('<BIQI', raw, at + 2 + len(name))
    assert kind == 0, f'{path} is not a file'
    out = b''
    for chunk in struct.unpack_from(f'<{n}I', raw, at + 2 + len(name) + 17):
        _hash, start, packed, _full = struct.unpack_from('<32sQII', raw, 4 + 48 * chunk)
        out += unzstd(data[start:start + packed])
    assert len(out) == length, path
    return out


def without_license(text, crates):
    return [licenses.title(c) for c in crates if licenses.title(c) not in text.splitlines()]


def main():
    good = {'app': {'id': 'org.panpak.Panpak'}, 'permissions': {'x11': 'fallback'}}
    assert problems(good) == []
    for more in ({'network': True}, {'host': 'always'}, {'audio': True}, {'xdg_dirs': [{'name': 'documents'}]}, {'home': 'ro'}, {'dbus_own': ['org.example.a']}, {'notifications': True},
                 {'x11': True}, {'something_new': False}):
        assert len(problems({**good, 'permissions': {**good['permissions'], **more}})) == 1, more
    assert problems({**good, 'permissions': {}}) and problems({**good, 'launch': {}}) and problems({**good, 'desktop': {'schemes': ['x']}})
    assert problems({**good, 'update': {'url': 'https://example.org/'}}) and problems({**good, 'env': {'LD_PRELOAD': 'x'}})
    # `--release`: the package goes with the release that is made from this commit.
    release = sys.argv[1:2] == ['--release']
    given = sys.argv[1 + release:]
    if not given:
        recipe = (ROOT / 'gui/package/panpak.toml').read_text().replace('@EPOCH@', '0')
        what, man = 'the recipe', {k: v for k, v in tomllib.loads(recipe).items() if k not in ('source', 'build', 'collect')}
    else:
        data = Path(given[0]).read_bytes()
        at, size = struct.unpack_from('<QQ', data, len(data) - 48)
        what, man = 'the package', tomllib.loads(data[at:at + size].decode())
    print(f'{what} of the Panpak app: permissions {man.get("permissions", {})}, env {sorted(man.get("env", {}))}')
    bad = problems(man)
    if bad:
        sys.exit(f'{what} has what was not decided: ' + '; '.join(bad))
    print(f'{what} asks for what was decided and no more PASS')
    if release:
        commit = subprocess.run(['git', '-C', ROOT, 'log', '-1', '--format=%H'], stdout=subprocess.PIPE, check=True, text=True).stdout.strip()
        if f'/tree/{commit}/gui ' not in man.get('provenance', {}).get('source', ''):
            sys.exit(f'{what} was not made from the commit of this release, {commit}')
    crates = licenses.crates()
    whole = licenses.text(crates)
    assert len(crates) > 40 and without_license(whole, crates) == [] and 'Permission is hereby granted' in whole
    assert without_license(whole, [*crates, {'name': 'new', 'version': '1.0.0', 'license': 'MIT'}]) == ['  - new 1.0.0  [MIT]']
    with tempfile.TemporaryDirectory() as empty:
        try:
            licenses.text([{'name': 'new', 'version': '1.0.0', 'license': 'MIT', 'manifest_path': f'{empty}/Cargo.toml'}])
            raise AssertionError('a crate without the text of its license')
        except SystemExit as e:
            assert 'new 1.0.0' in str(e), e
    if given:
        carried = (file_of(data, f'share/licenses/org.panpak.Panpak/{licenses.NAME}') or b'').decode()
    else:
        carried = whole if licenses.NAME in man['license']['files'] else ''
    missing = without_license(carried, crates)
    if missing:
        sys.exit(f'{what} does not carry the license of:\n' + '\n'.join(missing))
    if carried != whole:
        sys.exit(f'{what} names every crate, but the texts are not the ones of this commit')
    if given:
        rust = (file_of(data, 'share/licenses/org.panpak.Panpak/RUST-STANDARD-LIBRARY') or b'').decode()
        if 'Upstream-Name: rust' not in rust and 'The Rust Project Developers' not in rust:
            sys.exit(f'{what} does not carry the licenses of the Rust standard library')
    print(f'{what} carries the licenses of the {len(crates)} crates of the app PASS')


if __name__ == '__main__':
    main()
