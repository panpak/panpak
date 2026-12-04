#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The daily verification of the background job leaves the page cache as it found it (PANPAK-FORMAT.md 6.7).

The store is on the disk (a folder under target/, not /tmp, which is often tmpfs, where every page is the file). The pages of the installed files are
dropped from the cache first; one file is then read, as an app would. A run of the verification reads every file:
- the file that was in the cache is still in it, whole;
- the others are not brought into it (a few pages may come back through the kernel's read-ahead around a page that stayed: at most 5 %);
- nothing is found damaged.
"""
import ctypes
import ctypes.util
import mmap
import os
from pathlib import Path
import random
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.gently'
FILES = 8
SIZE = 2_000_000
LIBC = ctypes.CDLL(ctypes.util.find_library('c'), use_errno=True)
LIBC.mmap.restype = ctypes.c_void_p
LIBC.mmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_long]
LIBC.mincore.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p]
LIBC.munmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t]


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    return p


def cached(path):
    """The share of the pages of a file that are in the page cache (mincore on a mapping that is never touched)."""
    size = path.stat().st_size
    with open(path, 'rb') as f:
        p = LIBC.mmap(None, size, mmap.PROT_READ, mmap.MAP_SHARED, f.fileno(), 0)
        assert p not in (None, ctypes.c_void_p(-1).value), ctypes.get_errno()
        pages = (size + mmap.PAGESIZE - 1) // mmap.PAGESIZE
        vec = (ctypes.c_ubyte * pages)()
        try:
            assert LIBC.mincore(p, size, vec) == 0, ctypes.get_errno()
        finally:
            LIBC.munmap(p, size)
    return sum(b & 1 for b in vec) / pages


def evict(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)


def main():
    (ROOT / 'target').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='panpak-gently-', dir=ROOT / 'target') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = tmp / 'run'
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        env.pop('WAYLAND_DISPLAY', None)
        tree = tmp / 'tree'
        tree.mkdir()
        (tree / 'hello').write_text('#!/bin/sh\necho hello\n')
        (tree / 'hello').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Gently"\nversion="1"\nentry="hello"\n')
        rng = random.Random(5)
        for i in range(FILES):
            (tree / f'payload{i}').write_bytes(rng.randbytes(SIZE))
        (tmp / 'secret.key').write_text((bytes([43]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        pkg = tmp / 'gently.panpak'
        run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', pkg], env)
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
        run([BIN / 'panpak', 'config', 'set', 'background.verify_mb', '1000'], env)
        files = sorted(p for p in (tmp / 'data/panpak').rglob('payload*') if p.is_file() and not p.is_symlink())
        assert len(files) >= FILES, files
        for f in files:
            evict(f)
        if max(cached(f) for f in files) > 0.05:
            # In the CI the checkout is on a disk: a file system that keeps the pages there is a failure, not a reason to skip.
            assert not os.environ.get('CI'), 'the file system of target/ does not drop pages on request: this test cannot see anything'
            print('SKIP: this file system does not drop pages on request (tmpfs?); the test needs a disk')
            return
        warm = [f for f in files if f.name == 'payload0']
        for f in warm:
            f.read_bytes()
        assert all(cached(f) == 1.0 for f in warm), [cached(f) for f in warm]
        p = run([BIN / 'panpak', 'background', '--force', ID], env)
        state = dict(line.partition('=')[::2] for line in (tmp / 'data/panpak/apps' / ID / 'update-state').read_text().splitlines())
        assert state.get('damaged') == '0' and int(state['verified_bytes']) >= FILES * SIZE, (state, p.stderr)
        after = {f.name: cached(f) for f in files}
        assert all(cached(f) == 1.0 for f in warm), ('a page that was in the cache was dropped', after)
        cold = [f for f in files if f not in warm]
        worst = max(cached(f) for f in cold)
        assert worst <= 0.05, ('the verification left the files it read in the cache', after)
        print(f'the daily verification leaves the cache as it found it: a file that was cached stays whole, the others stay out (at most {worst:.0%}) PASS')


if __name__ == '__main__':
    main()
