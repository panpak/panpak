#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A release made by `panpak release` and installed by `install-runtime` (RELEASE.md).

- The `.sha256` beside the tarball is SHA-256 in the format of `sha256sum`: `sha256sum -c` accepts it.
- `install-runtime <tarball> --release-key <key>` installs it in an isolated store.
- A `.sha256` that does not match (zeros, or the SHA-256 of other bytes) refuses the tarball, and nothing is installed.
"""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

TARGET = 'x86_64-unknown-linux-musl'


def run(args, env, cwd=None, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, cwd=cwd, capture_output=True, text=True, timeout=120)
    assert (p.returncode == 0) == ok, p.stdout + p.stderr
    return p


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-release-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'),
                   LC_ALL='C', SOURCE_DATE_EPOCH='1700000000')
        # `panpak release` takes the binaries from target/<triple>/release of the folder it runs in: a folder with the binaries of this build.
        work = tmp / 'work'
        rel = work / 'target' / TARGET / 'release'
        rel.mkdir(parents=True)
        for b in ('panpak', 'panpak-stub'):
            shutil.copy2(BIN / b, rel / b)
        key = run([BIN / 'panpak', 'key', 'new', '-o', tmp / 'release.key'], env).stdout
        public = next(line.split()[1] for line in key.splitlines() if line.startswith('key:'))
        out = tmp / 'dist'
        run([BIN / 'panpak', 'release', '--version', '9.9.9', '--secret-file', tmp / 'release.key', '--target', TARGET, '--out-dir', out], env, cwd=work)
        tar = out / f'panpak-9.9.9-{TARGET}.tar.gz'
        sidecar = Path(str(tar) + '.sha256')
        line = sidecar.read_text()
        assert line == f'{hashlib.sha256(tar.read_bytes()).hexdigest()}  {tar.name}\n', line
        run(['sha256sum', '-c', sidecar.name], env, cwd=out)
        print('the .sha256 of a release is SHA-256 and sha256sum -c accepts it PASS')

        # A sidecar that does not match refuses the tarball (the error is the one of the hash) and nothing is written: no pin, no runtime, no copy of panpak.
        good = line
        for bad in ('0' * 64 + f'  {tar.name}\n', hashlib.sha256(b'other').hexdigest() + f'  {tar.name}\n'):
            sidecar.write_text(bad)
            p = run([BIN / 'panpak', 'install-runtime', tar, '--release-key', public], env, ok=False)
            assert 'SHA-256 mismatch' in p.stderr, p.stderr
            store = tmp / 'data/panpak'
            assert not (store / 'runtimes').exists() and not (store / 'bin').exists(), 'nothing installed'
        sidecar.write_text(good)
        print('a .sha256 that does not match refuses the tarball and installs nothing PASS')

        p = run([BIN / 'panpak', 'install-runtime', tar, '--release-key', public], env)
        store = tmp / 'data/panpak'
        assert (store / 'runtimes/release-key').read_text().strip() == public, p.stdout
        assert (store / 'bin/panpak').read_bytes() == (BIN / 'panpak').read_bytes()
        print('install-runtime installs a release checked with SHA-256 and its signature PASS')


if __name__ == '__main__':
    main()
