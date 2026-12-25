#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak convert` keeps few files open, with real binaries.

The writer of the tree kept every folder it made open until the end, so an AppImage with more folders than the limit of open files (1024 on most systems;
GIMP 3.2 has more than 1000 folders) stopped with "No file descriptors available". Now only the folders of one path stay open, and the others are opened
again from their parent when needed, so the limit of the user does not matter; a path deeper than 128 names refuses the AppImage before anything is written.

Checked, with the limit of open files of `convert` set to 256 (soft and hard, as a low limit of a system would be): (1) an image of 3000 folders, each with a
file, converts, and the package holds every file; (2) with a limit too low for anything (6), convert fails with a plain message that names the
limit, not a crash; (3) an image with a path of 130 names is refused before anything is written.
"""
import os
from pathlib import Path
import resource
import subprocess
import sys
import tempfile

import isolation
import appimage_head

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.fdlimit'


def disk_dir():
    """A folder on disk: `convert` refuses a cache folder that is in memory, and /tmp is in memory on many machines."""
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def run(args, env, limit=None, timeout=900):
    def low():
        resource.setrlimit(resource.RLIMIT_NOFILE, (limit, limit))
    return subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout, preexec_fn=low if limit else None)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-convert-fd-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        (tmp / 'secret.key').write_text((bytes([45]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'), LC_ALL='C')
        src = tmp / 'src'
        (src / 'usr/bin').mkdir(parents=True)
        (src / 'usr/bin/app').write_text('#!/bin/sh\necho hi\n')
        (src / 'usr/bin/app').chmod(0o755)
        for i in range(60):
            for j in range(50):
                d = src / f'usr/share/data/d{i}/e{j}'
                d.mkdir(parents=True)
                (d / 'f.txt').write_text(f'{i} {j}\n')
        image = tmp / 'many.squashfs'
        p = subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], capture_output=True, text=True)
        assert p.returncode == 0, p.stdout + p.stderr
        appimage_head.wrap(image)

        def convert(limit, out):
            return run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--entry', 'usr/bin/app', '-o', out],
                       env, limit)

        # (1) 3000 folders under a limit of 256 open files.
        out = tmp / 'many.panpak'
        p = convert(256, out)
        assert p.returncode == 0, f'convert did not finish under a limit of 256 open files:\n{p.stdout[-1500:]}{p.stderr[-1500:]}'
        q = subprocess.run([str(BIN / 'panpak'), 'install', '--yes', '--trust-first-key', '--runtime', str(BIN / 'panpak-stub'), str(out)], env=env, capture_output=True, text=True,
                           timeout=600)
        assert q.returncode == 0, q.stdout[-800:] + q.stderr[-800:]
        files = list((tmp / 'data/panpak/trees').glob('*/usr/share/data/d*/e*/f.txt'))
        assert len(files) == 3000, f'the package holds {len(files)} of the 3000 files'
        print('3000 folders converted under a limit of 256 open files; the package holds all 3000 files')

        # (2) A limit too low for anything: a plain message, not a crash.
        p = convert(6, tmp / 'low.panpak')
        text = p.stdout + p.stderr
        assert p.returncode not in (0, -6, -11, 101), f'convert under a limit of 6 open files: rc {p.returncode}\n{text[-1500:]}'
        assert 'panicked' not in text and 'RUST_BACKTRACE' not in text, f'convert crashed under a limit of 6 open files:\n{text[-1500:]}'
        assert 'no file descriptors are left' in text and 'is 6' in text, f'no plain message under a limit of 6 open files:\n{text[-1500:]}'
        print(f'under a limit of 6 open files convert stops with a plain message: {text.strip().splitlines()[-1][:200]}')

        # (3) A path of 130 names: refused from the index, nothing written.
        deep = tmp / 'deep-src'
        (deep / 'usr/bin').mkdir(parents=True)
        (deep / 'usr/bin/app').write_text('#!/bin/sh\necho hi\n')
        (deep / 'usr/bin/app').chmod(0o755)
        d = deep
        for i in range(130):
            d = d / f'd{i}'
        d.mkdir(parents=True)
        (d / 'f').write_text('x\n')
        deep_image = tmp / 'deep.squashfs'
        # (case 2 may leave its work folder: under a limit of 6 even removing it fails; only what case 3 makes is looked at)
        before = set((tmp / 'cache/panpak/convert').glob('*'))
        p = subprocess.run(['mksquashfs', deep, deep_image, '-noappend', '-no-progress', '-quiet', '-all-root'], capture_output=True, text=True)
        assert p.returncode == 0, p.stdout + p.stderr
        appimage_head.wrap(deep_image)
        p = run([BIN / 'panpak', 'convert', deep_image, '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--entry', 'usr/bin/app',
                 '-o', tmp / 'deep.panpak'], env)
        text = p.stdout + p.stderr
        assert p.returncode != 0 and 'more than the 128' in text, f'a path of 130 names was not refused:\n{text[-1500:]}'
        left = [x for x in (tmp / 'cache/panpak/convert').glob('*') if x not in before]
        assert not left, f'something was unpacked: {left[:3]}'
        print('a path of 130 names is refused from the index, nothing unpacked')
    print('convert fd limit tests passed')


if __name__ == '__main__':
    main()
