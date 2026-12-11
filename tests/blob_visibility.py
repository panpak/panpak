#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A blob is visible in `blobs/` only when it is on disk (PANPAK-FORMAT.md 6.2), shown without any hook in the program: `strace` sends SIGKILL to
`panpak-stub prepare` at the first rename that would give a blob its name, and a trace of a whole run shows the order of the system calls.

1. Killed between the writing of the blobs and their naming: `blobs/` holds no blob (they are in the work folder), no tree is published, and the
   next run makes everything and removes the work folder that the dead process left.
2. In a whole run, the blobs are on disk before the first rename into `blobs/`, `blobs/` is synced after the last, and the tree is synced before
   it is named. On ext4, btrfs, xfs and f2fs with Linux 5.17 or later that is one `syncfs` of the work folder and one of the `.partial` tree, and
   no `fsync` per file or folder; anywhere else an `fsync` of each blob and folder (PANPAK-FORMAT.md 6.2). The test runs in a folder under
   `target/` (a disk) and again in `/dev/shm` (tmpfs), so both ways are checked where the build folder is on one of those file systems.
3. A second package that shares most of its files with the first: only its new blobs are written and named (the others are linked from
   `blobs/`), and its tree is whole.
Needs `strace` (the test says so and ends when it is missing). Real binaries: build the release first.
"""
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN, PUBLIC  # noqa: E402

FILES = 80
BLOB_NAMED = re.compile(r'rename\w*\(.*/blobs/\.work-.*, ".*/blobs/[0-9a-f]{64}-\d+"')
TREE_NAMED = re.compile(r'rename\w*\(.*/trees/[0-9a-f]{64}\.partial".*, ".*/trees/[0-9a-f]{64}"')
KNOWN_FS = (0xEF53, 0x9123_683E, 0x5846_5342, 0xF2F5_2010)  # ext4, btrfs, xfs, f2fs: panpak-core/src/durable.rs, syncfs_is_enough


def syncfs_expected(path):
    t = int(subprocess.run(['stat', '-f', '-c', '%t', str(path)], capture_output=True, text=True, env=dict(os.environ, LC_ALL='C')).stdout.strip(), 16)
    release = Path('/proc/sys/kernel/osrelease').read_text().strip()
    major, minor = (int(x) for x in re.match(r'(\d+)\.(\d+)', release).groups())
    if t == 0xEF53:  # only when the ext4 driver mounts it (the old ext2 driver has the same number)
        dev = os.stat(path).st_dev
        want = f'{os.major(dev)}:{os.minor(dev)}'
        types = [l.split(' - ', 1)[1].split()[0] for l in Path('/proc/self/mountinfo').read_text().splitlines() if l.split()[2] == want]
        if not types or types[0] not in ('ext4', 'ext3'):
            return False
    early_rc = (major, minor) == (5, 17) and re.search(r'-rc[12]\b', release) is not None
    return t in KNOWN_FS and (major, minor) >= (5, 17) and not early_rc


def run(args, env, ok=True, timeout=120):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    return p


def pack(tmp, env, name, changed):
    tree = tmp / name
    tree.mkdir()
    (tree / 'hello').write_text('#!/bin/sh\necho hi\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="org.example.blobs"\nname="Test"\nversion="1"\nentry="hello"\n[update]\nkey="ed25519:{PUBLIC}"\n')
    rng = random.Random(9)
    for i in range(FILES):
        data = bytearray(rng.randbytes(90_000))
        if i in changed:
            data[10:20] = b'changed...'
        (tree / f'payload{i}').write_bytes(bytes(data))
    out = tmp / f'{name}.panpak'
    run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
    return tree, out


def trace(env, store, package, log, kill_at_first_rename):
    args = ['strace', '-f', '-qq', '-y', '-o', log, '-e', 'trace=fsync,fdatasync,syncfs,rename,renameat,renameat2,open,openat,mkdir,mkdirat']
    if kill_at_first_rename:
        args += ['-e', 'inject=rename,renameat,renameat2:signal=KILL:when=1']
    return subprocess.run(args + [str(BIN / 'panpak-stub'), 'prepare', str(package)], env=env, capture_output=True, text=True, timeout=120)


def visible(store):
    blobs = store / 'blobs'
    return sorted(p.name for p in blobs.iterdir() if p.is_file()) if blobs.exists() else []


def work_dirs(store):
    blobs = store / 'blobs'
    return sorted(p for p in blobs.iterdir() if p.is_dir() and p.name.startswith('.work-')) if blobs.exists() else []


def main():
    if not shutil.which('strace'):
        print('strace is not installed: the test needs it to stop the program between two system calls (SKIP)')
        return
    (ROOT / 'target').mkdir(exist_ok=True)
    modes = set()
    for base in (ROOT / 'target', Path('/dev/shm')):
        if base.is_dir():
            modes.add(case(base))
    print(f'checked: {", ".join(sorted(modes))}')


def case(base):
    with tempfile.TemporaryDirectory(prefix='panpak-blobvis-', dir=base) as tmp:
        tmp = Path(tmp)
        whole_fs = syncfs_expected(tmp)
        mode = 'one syncfs per name' if whole_fs else 'an fsync of each file and folder'
        print(f'{base}: {mode}')
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), LC_ALL='C')
        env.pop('WAYLAND_DISPLAY', None)
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        store = tmp / 'data/panpak'
        tree1, pkg1 = pack(tmp, env, 'one', ())
        tree2, pkg2 = pack(tmp, env, 'two', (3, 40))

        # 1. killed at the first rename that would name a blob.
        p = trace(env, store, pkg1, tmp / 'killed.log', True)
        assert p.returncode in (137, -9, 9), (p.returncode, p.stderr)
        assert visible(store) == [], f'a blob is visible in blobs/ although the start died before naming any: {visible(store)[:3]}'
        work = work_dirs(store)
        n_work = len(list(work[0].iterdir())) if len(work) == 1 else 0
        assert n_work >= FILES, 'the blobs are in the work folder of the dead start'
        assert not [t for t in (store / 'trees').iterdir() if t.is_dir() and not t.name.endswith('.partial')], 'no tree was published'
        # The next run finishes, takes away the work folder of the dead process, and the tree is what the package holds.
        p = trace(env, store, pkg1, tmp / 'whole.log', False)
        assert p.returncode == 0, p.stderr
        assert work_dirs(store) == [], 'the work folder of the dead start is removed by the next one'
        root1 = pkg1.read_bytes()[-32:].hex()
        for f in tree1.iterdir():
            if f.name != 'panpak.toml':
                assert (store / 'trees' / root1 / f.name).read_bytes() == f.read_bytes(), f.name
        print(f'killed before the naming: no blob visible ({n_work} in the work folder), the next run is whole PASS')

        # 2. the order in a whole run: the blobs are synced before the first one is named, blobs/ after the last, the tree before its name.
        lines = (tmp / 'whole.log').read_text().splitlines()
        named = [i for i, l in enumerate(lines) if BLOB_NAMED.search(l)]
        first_name, last_name = named[0], named[-1]
        unique_blobs = len(visible(store))
        assert len(named) == unique_blobs, f'{len(named)} blobs named, {unique_blobs} in blobs/'
        syncfs = [i for i, l in enumerate(lines) if re.search(r'\bsyncfs\(', l)]
        fsync = [i for i, l in enumerate(lines) if re.search(r'\bfsync\(', l)]
        tree_named = next(i for i, l in enumerate(lines) if TREE_NAMED.search(l))
        assert any(last_name < i < tree_named for i in fsync), 'blobs/ is synced after the last blob is named'
        # The folders are opened before anything is written in them (the error state of the file system is sampled at that open).
        work = re.search(r'"([^"]*/blobs/\.work-[0-9]+-[0-9]+)/', lines[first_name]).group(1)
        partial = re.search(r'"([^"]*/trees/[0-9a-f]{64}\.partial)"', lines[tree_named]).group(1)
        for label, folder in (('work folder', work), ('tree', partial)):
            q = re.escape(folder)
            opened = next((i for i, l in enumerate(lines) if re.search(r'\bopen(at)?\(.*"' + q + r'", [^)]*O_DIRECTORY', l)), None)
            made = next((i for i, l in enumerate(lines)
                         if re.search(r'\b(open(at)?\(.*"' + q + r'/[^"]*", [^)]*O_CREAT|mkdir(at)?\(.*"' + q + r'/)', l)), None)
            assert opened is not None and made is not None, f'{label}: open of the folder at line {opened}, first thing made in it at line {made}'
            assert opened < made, f'{label}: the folder is opened before anything is made in it'
        if whole_fs:
            print(f'  syncfs calls: {[lines[i][:160] for i in syncfs]}; fsync calls: {len(fsync)}')
            assert len(syncfs) == 2, f'{len(syncfs)} syncfs calls in a whole run, 2 expected (the blobs, the tree)'
            assert syncfs[0] < first_name and '/blobs/.work-' in lines[syncfs[0]], 'the work folder of the blobs is synced before the first is named'
            assert syncfs[1] < tree_named and '.partial>' in lines[syncfs[1]], 'the .partial tree is synced before it is named'
            assert len(fsync) < FILES // 4, f'{len(fsync)} fsync calls for {FILES} files: the files and folders are not synced one by one'
        else:
            print(f'  syncfs calls: {len(syncfs)}; fsync calls: {len(fsync)}')
            assert syncfs == [], 'no syncfs where it is not known to be enough'
            before = sum(1 for i in fsync if i < first_name)
            assert before >= unique_blobs, f'{before} fsync calls before the first blob is named, {unique_blobs} blobs'
            assert sum(1 for i in fsync if last_name < i < tree_named) > 1, 'the folders of the tree are synced before it is named'
        print(f'order ({mode}): the blobs on disk before the first of {unique_blobs} is named, blobs/ synced after the last, the tree before its name PASS')

        # 3. a second package that shares most of its files: the blobs that are there are only linked.
        p = trace(env, store, pkg2, tmp / 'second.log', False)
        assert p.returncode == 0, p.stderr
        second = sum(1 for l in (tmp / 'second.log').read_text().splitlines() if BLOB_NAMED.search(l))
        assert second == 2, f'the second install named {second} blobs; only its 2 changed files are new'
        root2 = pkg2.read_bytes()[-32:].hex()
        for f in tree2.iterdir():
            if f.name != 'panpak.toml':
                assert (store / 'trees' / root2 / f.name).read_bytes() == f.read_bytes(), f.name
        assert (store / 'trees' / root2 / 'payload0').stat().st_ino == (store / 'trees' / root1 / 'payload0').stat().st_ino, 'a shared file is one inode'
        print(f'a second package that shares its files: {second} new blobs named against {unique_blobs}, its tree whole PASS')
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)
    return mode


if __name__ == '__main__':
    main()
