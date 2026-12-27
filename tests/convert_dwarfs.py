#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak convert` of an AppImage whose image is DwarFS (PANPAK-FORMAT.md section 7.9, "The image of the AppImage"), with the real binaries.

The image is a seed of fuzz_dwarfs made by mkdwarfs with all its metadata packed (fuzz/gen-dwarfs-seeds.py), after the smallest runtime
(appimage_head.py). Checked: convert says it found a DwarFS image, the package installs, and the installed tree has the files, modes, links
and folders that mkdwarfs was given (their sums are those that dwarfsextract gives, results kept with the seeds). An AppImage cut in the
middle of its image stops convert with an error that names the image, not a crash of the program.
"""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

SEED = ROOT / 'fuzz' / 'corpus' / 'fuzz_dwarfs' / 'seed-appimage-app-pack-all'
ID = 'org.example.dwarfs'

# What mkdwarfs was given (fuzz/gen-dwarfs-seeds.py, APP): path -> (mode, sha256) for files, target for links.
FILES = {
    'usr/bin/app': (0o755, '69a83766ac6cfd7164a76214f3d314ed3123cb5884b2994bb44f9746ae84cad4'),
    'usr/lib/data.bin': (0o644, 'ebb921431b8479f2df278f502d78156d8b284579a8469e14a7518585abfe1fef'),
    'usr/share/doc/app/README': (0o644, 'c7a5a9aa710d56166ea38263b42dff02a0672f0cf2c6909451fc87210c290c84'),
    'usr/share/doc/app/empty': (0o644, 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'),
}
LINKS = {'usr/lib/data.link': 'data.bin', 'usr/bin/app2': 'app'}


def disk_dir():
    """A folder on disk for the work of the test: `convert` refuses a cache folder that is in memory."""
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    return p


def whole(tree):
    """The tree has what mkdwarfs was given."""
    for rel, (mode, sha) in FILES.items():
        f = tree / rel
        assert hashlib.sha256(f.read_bytes()).hexdigest() == sha, rel
        assert f.stat().st_mode & 0o111 == mode & 0o111, f'{rel}: {oct(f.stat().st_mode)}'
    for rel, target in LINKS.items():
        assert os.readlink(tree / rel) == target, rel
    assert (tree / 'usr/share/empty-folder').is_dir()


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-convert-dwarfs-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'),
                   XDG_CONFIG_HOME=str(tmp / 'config'), LC_ALL='C')
        key = tmp / 'secret.key'
        key.write_text((bytes([47]) * 32).hex() + '\n')
        key.chmod(0o600)
        app = tmp / 'Dwarfs-Test-1.0-x86_64.AppImage'
        app.write_bytes(SEED.read_bytes())
        pkg = tmp / 'dwarfs.panpak'
        p = run([BIN / 'panpak', 'convert', app, '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', pkg], env)
        assert 'convert: DwarFS image at the end of the runtime, offset 64' in p.stdout, p.stdout
        assert 'convert: version 1.0 (from the file name)' in p.stdout, p.stdout
        print('  convert: DwarFS image found at the end of the runtime, package made')

        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
        trees = [t for t in (tmp / 'data' / 'panpak' / 'trees').iterdir() if t.is_dir()]
        assert len(trees) == 1, trees
        tree = trees[0]
        whole(tree)
        print(f'  installed tree: {len(FILES)} files with their content and modes, {len(LINKS)} links, the empty folder')

        # The same image as uruntime lays it out with a description: a small squashfs in a slot of 128 KiB after the runtime, then the app. What is installed is the same.
        data, slot = SEED.read_bytes(), bytearray(128 << 10)
        slot[:4], slot[4:8], slot[12:16] = b'hsqs', (3).to_bytes(4, 'little'), (1 << 17).to_bytes(4, 'little')
        slot[22:24], slot[28:30], slot[40:48] = (17).to_bytes(2, 'little'), (4).to_bytes(2, 'little'), (3745).to_bytes(8, 'little')
        slot[96:3745] = b'x' * (3745 - 96)
        two, pkg2 = tmp / 'two' / app.name, tmp / 'two.panpak'
        two.parent.mkdir()
        two.write_bytes(data[:64] + slot + data[64:])
        convert = [BIN / 'panpak', 'convert', two, '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', pkg2]
        p = run(convert, env)
        assert f'convert: DwarFS image at offset {64 + (128 << 10)}; the small image before it only describes the app' in p.stdout, p.stdout
        run([BIN / 'panpak', 'install', '--yes', pkg2], env)
        for t in (t for t in tree.parent.iterdir() if t.is_dir()):
            whole(t)
        # In another form it is refused, and nothing is made.
        pkg2.unlink()
        slot[5000] = 1
        two.write_bytes(data[:64] + slot + data[64:] + bytes(1 << 20))
        p = run(convert, env, ok=False)
        assert p.returncode not in (0, 101) and 'cannot tell which one is the app' in p.stderr and not pkg2.exists(), p.stdout + p.stderr
        print('  an image after a description of the app: the same files; in another form: refused')

        # The image cut in its middle: an error of convert that names the image, never a panic (exit code 101).
        cut = tmp / 'Cut-1.0-x86_64.AppImage'
        data = SEED.read_bytes()
        cut.write_bytes(data[:len(data) // 2])
        p = run([BIN / 'panpak', 'convert', cut, '--id', ID + 'cut', '--stub', BIN / 'panpak-stub', '--secret-file', key,
                 '-o', tmp / 'cut.panpak'], env, ok=False)
        assert p.returncode not in (0, 101), f'{p.returncode}\n{p.stdout}{p.stderr}'
        assert 'panicked' not in p.stderr, p.stderr
        assert 'DwarFS' in p.stderr, p.stderr
        assert not (tmp / 'cut.panpak').exists()
        print(f'  an image cut in half: refused with an error, exit {p.returncode}: {p.stderr.strip().splitlines()[-1][:120]}')


if __name__ == '__main__':
    main()
