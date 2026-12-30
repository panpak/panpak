#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""What the package of the Panpak app may do (PANPAK-FORMAT.md §9.11): `window_package.py <package>`. It prints the permissions of the package and fails when there is
one that was not decided, or another part or key that gives an app something: folders, names on the bus, sound, X11 where there is Wayland, the internet, full access, a file type or an address that it opens. It checks no signature. With no package it reads
the recipe (gui/package/panpak.toml), which is what the CI does."""
from pathlib import Path
import struct
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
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


def main():
    good = {'app': {'id': 'org.panpak.Panpak'}, 'permissions': {'x11': 'fallback'}}
    assert problems(good) == []
    for more in ({'network': True}, {'host': 'always'}, {'audio': True}, {'xdg_dirs': [{'name': 'documents'}]}, {'home': 'ro'}, {'dbus_own': ['org.example.a']}, {'notifications': True},
                 {'x11': True}, {'something_new': False}):
        assert len(problems({**good, 'permissions': {**good['permissions'], **more}})) == 1, more
    assert problems({**good, 'permissions': {}}) and problems({**good, 'launch': {}}) and problems({**good, 'desktop': {'schemes': ['x']}})
    assert problems({**good, 'update': {'url': 'https://example.org/'}}) and problems({**good, 'env': {'LD_PRELOAD': 'x'}})
    if len(sys.argv) == 1:
        recipe = (ROOT / 'gui/package/panpak.toml').read_text().replace('@EPOCH@', '0')
        what, man = 'the recipe', {k: v for k, v in tomllib.loads(recipe).items() if k not in ('source', 'build', 'collect')}
    else:
        data = Path(sys.argv[1]).read_bytes()
        at, size = struct.unpack_from('<QQ', data, len(data) - 48)
        what, man = 'the package', tomllib.loads(data[at:at + size].decode())
    print(f'{what} of the Panpak app: permissions {man.get("permissions", {})}, env {sorted(man.get("env", {}))}')
    bad = problems(man)
    if bad:
        sys.exit(f'{what} has what was not decided: ' + '; '.join(bad))
    print(f'{what} asks for what was decided and no more PASS')


if __name__ == '__main__':
    main()
