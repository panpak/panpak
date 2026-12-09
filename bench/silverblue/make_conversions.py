#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Step 9b: the conversions of the series, made with `panpak convert` from the official AppImages of the authors.

Usage: python3 make_conversions.py --appimages DIR --out DIR --key FILE --update-url-base URL [--panpak DIR] [APP ...]

These are **conversions made by us, not packages of the authors**: every package is signed with one key, the key of the converter (`--key`), and says so (`[origin]`: the file it was made from, its SHA-256,
`signed_by_upstream = false`). Each AppImage is checked against the SHA-256 that its author publishes before it is converted; a file that does not match is refused. For each app two versions are converted (the
previous one and the current one: the pair of the measure of an update) with the options of `conversions/conversions.toml` (the one list that the app harness reads too: entry, appended text, window class, and the permissions of `conversions/<app>.toml`, the functions that the Flatpak gives, as far as Panpak has an equivalent), and the
current one follows the previous one (`--previous`, so the revision goes up). The files are `<id>.prev.panpak` and `<id>.panpak`; `[update].url` of both is `<update-url-base>/<id>.panpak`.
Runs in a home of its own, with no session bus.
"""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE))

import conversion_list  # noqa: E402


def sha256(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            h.update(block)
    return h.hexdigest()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--appimages', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--key', required=True, help='the signing key of the converter (`panpak keygen -o`), one for every conversion')
    ap.add_argument('--update-url-base', required=True, help='the address (https) that serves <id>.panpak, for example https://192.168.122.1:8443')
    ap.add_argument('--level', type=int, default=19, help='the zstd level of the chunks (`convert --level`); the series are publications, so 19 as `pack` uses')
    ap.add_argument('--panpak', default=str(ROOT / 'target/x86_64-unknown-linux-musl/release'), help='the folder with panpak and panpak-stub')
    apps = conversion_list.load()
    ap.add_argument('apps', nargs='*', help=f'which of {sorted(apps)} (default: all)')
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    home = out / '.home'
    (home / 'run').mkdir(parents=True, exist_ok=True)
    (home / 'run').chmod(0o700)
    env = dict(os.environ, HOME=str(home), XDG_CONFIG_HOME=str(home / 'config'), XDG_DATA_HOME=str(home / 'data'), XDG_CACHE_HOME=str(home / 'cache'), XDG_RUNTIME_DIR=str(home / 'run'),
               DBUS_SESSION_BUS_ADDRESS='unix:path=/nonexistent/panpak-no-bus', LC_ALL='C', PANPAK_NO_BACKGROUND='1')
    panpak, stub = Path(a.panpak) / 'panpak', Path(a.panpak) / 'panpak-stub'
    for name in a.apps or sorted(apps):
        conv = apps[name]
        app_id = conv.id
        previous = None
        for i, (version, fname, want) in enumerate(conv.versions):
            src = Path(a.appimages) / fname
            got = sha256(src)
            if got != want:
                sys.exit(f'{src}: SHA-256 {got} is not the one the author publishes ({want}): refused')
            dest = out / (f'{app_id}.prev.panpak' if i == 0 else f'{app_id}.panpak')
            cmd = [panpak, 'convert', src, '--id', app_id, '--version', version, '--stub', stub, '--secret-file', a.key, *conv.options(),
                   '--update-url', f'{a.update_url_base.rstrip("/")}/{app_id}.panpak', '--level', str(a.level), '-o', dest]
            if previous:
                cmd += ['--previous', previous]
            p = subprocess.run([str(c) for c in cmd], env=env, capture_output=True, text=True)
            sys.stdout.write(f'{app_id} {version}: ' + ('ok' if p.returncode == 0 else 'FAILED') + f' {dest.name}\n')
            if p.returncode != 0:
                sys.exit(p.stdout + p.stderr)
            for line in (p.stdout + p.stderr).splitlines():
                if 'WARNING' in line or 'note:' in line or 'appended' in line:
                    print('   ', line)
            previous = dest
    print('done: conversions made by us from the AppImages of the authors, signed with the key of the converter')


if __name__ == '__main__':
    main()
