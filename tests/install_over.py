#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak install` of a package over an installed app is an update (PANPAK-FORMAT.md 6.1 and 6.6): the version before stays in `previous`, so that
`panpak rollback` can go back to it. Real binaries (build the release first), an isolated home and store, a small app of ours.

Usage: python3 tests/install_over.py
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN, PUBLIC  # noqa: E402

ID = 'org.example.over'


class Lab:
    def __init__(self, tmp, runtime):
        self.tmp = tmp
        self.env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                        XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        self.env.pop('WAYLAND_DISPLAY', None)
        self.key = tmp / 'secret.key'
        self.key.write_text((bytes([41]) * 32).hex() + '\n')
        self.key.chmod(0o600)
        self.appdir = tmp / 'data/panpak/apps' / ID
        self.seen = tmp / 'seen'

    def panpak(self, *args, ok=True, env=None):
        p = subprocess.run([str(BIN / 'panpak'), *map(str, args)], env=env or self.env, capture_output=True, text=True, timeout=60)
        assert ok is None or (p.returncode == 0) == ok, p.stdout + p.stderr
        return p

    def pack(self, version, revision, permissions='', body='exit 0'):
        """The app says its version, then runs `body`."""
        tree = self.tmp / f'tree-{version}'
        tree.mkdir()
        (tree / 'app').write_text(f'#!/bin/sh\necho "{version} starts"\n{body}\necho "{version} ends"\n')
        (tree / 'app').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Over"\nversion = "{version}"\nentry = "app"\n[release]\nrevision = {revision}\n'
                                          f'{permissions}[update]\nkey = "ed25519:{PUBLIC}"\n')
        out = self.tmp / f'{version}.panpak'
        self.panpak('pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', self.key, '-o', out)
        return out

    def install(self, pkg, *flags, ok=True, env=None):
        return self.panpak('install', '--yes', '--trust-first-key', *flags, pkg, ok=ok, env=env)

    def names(self, link):
        """The version that a link of the app names, or None."""
        p = self.appdir / link
        return p.resolve().name.split('@')[1] if p.exists() else None

    def start(self):
        return subprocess.run([str(self.tmp / '.local/bin' / ID)], env=self.env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)


def the_version_before_is_kept(lab):
    r1, r2, r3 = (lab.pack(f'{n}.0', n) for n in (1, 2, 3))
    lab.install(r1)
    assert (lab.names('current'), lab.names('previous')) == ('1.0', None)
    lab.install(r2)
    assert (lab.names('current'), lab.names('previous')) == ('2.0', '1.0'), 'the version before was not kept'
    # The same package again changes nothing: the version before is still the one before.
    lab.install(r2)
    assert (lab.names('current'), lab.names('previous')) == ('2.0', '1.0'), 'the same package twice lost the version before'
    lab.panpak('rollback', ID)
    assert lab.names('current') == '1.0' and '1.0 starts' in lab.start().stdout
    lab.install(r3)
    assert (lab.names('current'), lab.names('previous')) == ('3.0', '1.0')
    # What nobody names any more goes, as after an update.
    left = sorted(p.name.split('@')[1] for p in (lab.tmp / 'data/panpak/packages').glob(f'{ID}@*'))
    assert left == ['1.0', '3.0'], left
    # An older package is refused, and nothing moves.
    p = lab.install(r2, ok=False)
    assert 'PANPAK-E4001' in p.stderr, p.stderr
    assert (lab.names('current'), lab.names('previous')) == ('3.0', '1.0')
    lab.panpak('remove', '--yes', ID)
    print('install over an app keeps the version before PASS')


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-over-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('over-rt-')
        lab = Lab(tmp, runtime)
        lab.panpak('install-runtime', BIN / 'panpak-stub', '--allow-unsigned')
        the_version_before_is_kept(lab)


if __name__ == '__main__':
    main()
