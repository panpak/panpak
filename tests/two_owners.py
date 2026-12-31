#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Nothing that deletes for one owner of an app id touches what belongs to another owner of the same id (PANPAK-FORMAT.md 6.11), with real binaries.

The space of another owner, `<id>@<16 digits>`, is put on the disk by hand, everywhere a space has a folder: the private home with its mark "in use" and a stale
lock file, the cache, the temporary files, the two folders in /dev/shm, the folder in the runtime folder, the file of the owner. Then the commands that delete
something run for the first owner (the document portal is in tests/second_owner_portal.py). Each time: what had to go is gone, where the command
takes something of the app away (else the case proves nothing), and every file of the other space is the same: content,
place on the disk, rights, times. The spaces of an id that only looks alike are watched too.

Then the other way round: the first owner is removed and leaves its data, the second one is installed in a space of its own, and the same commands run for it. The spaces that are watched are then
the one of the first owner, with its real file of an owner, and the others. Last: the two run at the same time, one from its package file, while the other one is removed.
"""
import hashlib
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from data_owner import BIN, ID, Lab  # noqa: E402

OTHERS = [f'{ID}@0123456789abcdef', f'{ID}_0123456789abcdef', f'{ID}2', f'{ID}.x']
SHM = [Path('/dev/shm') / f'panpak-{os.getuid()}{end}' for end in ('', '-tmp')]


def runtime_name(space):
    return hashlib.sha256(b'panpak app runtime folder\0' + space.encode()).hexdigest()[:32]


class Two(Lab):
    def folders(self, space):
        cache = self.tmp / 'cache/panpak'
        rt = Path(self.env['XDG_RUNTIME_DIR']) / 'panpak'
        return {'home': self.store / 'userdata' / space, 'cache': cache / space, 'tmp': cache / '.tmp' / space, 'shm': SHM[0] / space, 'mem_tmp': SHM[1] / space,
                'runtime': rt / runtime_name(space), 'old_runtime': rt / space}

    def files(self, space):
        """What is of a space and is not one of its folders."""
        return [self.store / 'userdata' / f'{space}.in-use', self.store / 'userdata/.owners' / space, SHM[1] / f'.left-1-{space}/kept', self.tmp / 'cache/panpak/.tmp' / f'.left-1-{space}/kept']

    def plant(self, space, owner=True):
        for name, d in self.folders(space).items():
            d.mkdir(parents=True, exist_ok=True)
            d.chmod(0o700)
            (d / 'of-the-owner').write_text(f'{name} of {space}\n')
        home = self.folders(space)['home']
        (home / '.config').mkdir(exist_ok=True)
        (home / '.config/SingletonLock').symlink_to('host-1')      # what a browser that was killed leaves
        (home / 'read-only').write_text('kept')
        (home / 'read-only').chmod(0o400)
        (self.folders(space)['cache'] / '.panpak-cache-of').write_text('another tree\n')
        for f in self.files(space):
            if not owner and f.parent.name == '.owners':
                continue
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(f'{f.name}\n')

    def clean(self, space):
        for d in self.folders(space).values():
            if d.exists():
                isolation.safe_rmtree(d, d.parent)
        for f in self.files(space):
            f.unlink(missing_ok=True)

    seen = set()

    def mine(self):
        """The space that the installed app names."""
        space = next(l.split('=', 1)[1] for l in (self.app / 'trust').read_text().splitlines() if l.startswith('space='))
        self.seen.add(space)
        return space

    def look(self, others):
        out = {}
        for space in others:
            for top in [*self.folders(space).values(), *self.files(space)]:
                assert top.exists(), f'{top} is gone'
                for p in [top, *(top.rglob('*') if top.is_dir() else [])]:
                    m = p.lstat()
                    out[str(p)] = (m.st_ino, m.st_mode, m.st_size, m.st_mtime_ns, m.st_ctime_ns, os.readlink(p) if p.is_symlink() else p.read_bytes() if p.is_file() else b'')
        return out


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-two-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        lab = Two(tmp, isolation.runtime_dir('two-rt-'))
        # The shared memory of the system: every home of this account has it in common, so what is left there is taken away at the end.
        for top in SHM:
            top.mkdir(mode=0o700, exist_ok=True)
        try:
            print(' the first owner is changed:')
            # The other owner of the id is a real one: B, started from its file beside A.
            lab.install(lab.pack('A0', 'a', 1))
            lab.start()
            lab.run(lab.pack('B0', 'b', 1))
            lab.cli('remove', '--yes', ID)
            [other] = [d.name for d in (lab.store / 'userdata/.owners').iterdir() if d.name.startswith(ID + '@')]
            others = [other, *OTHERS[1:]]
            lab.seen.add(other)
            deletions(lab, 'a', others)
            lab.cli('remove', '--yes', '--purge-data', ID)
            for space in others:
                lab.clean(space)
            print(' the second owner is changed:')
            a = lab.pack('A0', 'a', 1)
            lab.install(a)
            lab.start()
            lab.cli('remove', '--yes', ID)
            deletions(lab, 'b', [ID, *OTHERS[1:]])
            together(lab)
        finally:
            for space in [ID, *OTHERS, *lab.seen]:
                for top in SHM:
                    for d in (top / space, top / f'.left-1-{space}'):
                        isolation.safe_rmtree(d, top)
    print('two owners PASS')


def deletions(lab, key, others):
    """Every command that deletes, for the app signed by `key`; the spaces `others` are watched."""
    name = key.upper()
    a1 = lab.pack(f'{name}1', key, 1)
    a2 = lab.pack(f'{name}2', key, 2, extra=['--previous', a1])
    lab.install(a1)
    lab.start()
    me = lab.mine()
    assert me not in others and (me == ID) == (key == 'a'), me
    for space in others:
        # The owner of a space of this id is a real one, and keeps its file.
        lab.plant(space, owner=space.split('@')[0] != ID)
    before = lab.look(others)
    mine = lab.folders(me)
    mark = lab.files(me)[0]

    def case(what, do, gone=(), stays=()):
        do()
        for p in gone:
            assert not os.path.lexists(p), f'{what}: {p} is still there, so the case proves nothing'
        for p in stays:
            assert os.path.lexists(p), f'{what}: {p} is gone'
        after = lab.look(others)
        diff = sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k))
        assert not diff, f'{what} touched what is of another owner: {diff[:5]}'
        print(f'  {what}: every file of the other spaces is the same PASS')

    def full():
        """The first owner has something of each kind to lose."""
        for d in (mine['cache'], mine['tmp'], mine['shm'], mine['mem_tmp'], mine['home'] / '.config'):
            d.mkdir(parents=True, exist_ok=True)
            d.chmod(0o700)
            (d / 'mine').write_text('mine')
        if not os.path.lexists(mine['home'] / '.config/SingletonLock'):
            (mine['home'] / '.config/SingletonLock').symlink_to('host-1')

    lock = mine['home'] / '.config/SingletonLock'
    full()
    case('data unlock', lambda: lab.cli('data', 'unlock', ID), [lock], [mine['cache'] / 'mine'])
    full()
    mark.write_text('')
    case('a start after a run that was killed, and its end', lab.start, [lock, mine['mem_tmp'] / 'mine', mine['tmp'] / 'mine', mark], [mine['home'] / '.config/mine'])
    full()
    # For the rollback below: an install over the app keeps no version by itself, an update does.
    lab.cli('keep-previous', ID)
    (lab.app / 'previous').symlink_to(os.readlink(lab.app / 'current'))
    case('an install of a later version over the app, and the first start after it', lambda: (lab.install(a2), lab.start()), [mine['cache'] / 'mine'], [mine['home'] / '.config/mine'])
    full()
    # From an address, as `panpak update` does it. The first start after it empties the cache.
    with socket.socket() as free:
        free.bind(('127.0.0.1', 0))
        port = free.getsockname()[1]
    serve = lab.tmp / f'serve-{key}'
    serve.mkdir()
    address = f'[update]\nurl="http://127.0.0.1:{port}/app.panpak"\n'
    a3 = lab.pack(f'{name}3', key, 3, extra=['--previous', a2], channel=address)
    lab.install(a3)
    lab.start()
    full()
    shutil.copy2(lab.pack(f'{name}4', key, 4, extra=['--previous', a3], channel=address), serve / 'app.panpak')
    server = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            with socket.socket() as probe:
                if probe.connect_ex(('127.0.0.1', port)) == 0:
                    break
            time.sleep(0.05)
        case('panpak update, and the first start after it', lambda: (lab.cli('update', '--yes', '--allow-insecure-http', ID), lab.start()), [mine['cache'] / 'mine'], [mine['home'] / '.config/mine'])
    finally:
        server.terminate()
        server.wait()
    assert '4.0' in lab.cli('list').stdout
    lab.cli('keep-previous', ID)
    full()
    case('a rollback', lambda: lab.cli('rollback', ID), [mine['cache'] / 'mine'], [mine['home'] / '.config/mine'])
    full()
    entry = next(p for p in (lab.store / 'trees').glob('*/hello') if f'{name}3 finds' in p.read_text())   # the version that the rollback brought back
    entry.parent.chmod(0o755)
    entry.chmod(0o644)
    entry.write_text('damaged')
    case('repair', lambda: lab.cli('repair', '--from', a3, ID), [mine['cache'] / 'mine'], [mine['home'] / '.config/mine'])
    full()
    case('gc', lambda: lab.cli('gc'), (), [mine['home'] / '.config/mine', mine['cache']])
    case('doctor --fix', lambda: lab.cli('doctor', '--fix', ok=None), (), [mine['home'] / '.config/mine', mine['cache']])
    case('hide and show', lambda: (lab.cli('hide', ID), lab.cli('show', ID)), (), [mine['home'] / '.config/mine'])
    case('sync-owner (what a start launches)', lambda: lab.cli('sync-owner', ID), (), [mine['home'] / '.config/mine'])
    full()
    case('data clear', lambda: lab.cli('data', 'clear', '--yes', ID), [mine['home'], mine['cache']])
    lab.start()
    full()
    mark.write_text('')
    case('remove', lambda: lab.cli('remove', '--yes', ID), [lab.app, mark, lock, mine['shm'], mine['mem_tmp'], mine['tmp'], mine['runtime']], [mine['home'] / '.config/mine', mine['cache']])
    lab.install(a1)
    lab.start()
    assert lab.mine() == me, 'the app does not find its data again'
    full()
    case('remove --purge-data', lambda: lab.cli('remove', '--yes', '--purge-data', ID), [lab.app, mine['home'], mine['cache'], mine['shm'], mine['mem_tmp'], mine['tmp'], mine['runtime']])
    lab.install(a1)
    lab.start()
    mine = lab.folders(lab.mine())
    full()
    # A removal that was stopped after the folder of the app was moved aside: the next command finishes it.
    aside = lab.store / 'removing' / f'{ID}.1'
    aside.mkdir(parents=True)
    names = [p.name for p in (lab.store / 'packages').iterdir() if p.name.startswith(ID + '-')]
    (aside / 'journal').write_text(f'panpak-removal 1\napp {ID}\n' + ''.join(f'package {n}\n' for n in names))
    shutil.move(lab.app, aside / 'app')
    case('a removal that was stopped, finished by the next command', lambda: lab.install(a1), [aside], [mine['home'] / '.config/mine'])


def together(lab):
    """One owner is removed with its data while the app of the other one runs, both ways: the one that runs keeps its files, its lock and its folders."""
    a, b = lab.pack('A9', 'a', 9), lab.pack('B9', 'b', 9)
    lab.cli('remove', '--yes', ID)
    homes = lab.store / 'userdata'
    of = lambda label: [d.name for d in homes.iterdir() if (d / '.config/labels').is_file() and label in (d / '.config/labels').read_text().split()]
    for first, second in ((a, b), (b, a)):
        gone, stays = (p.name.split('-')[0] for p in (first, second))
        lab.install(first)
        lab.start()
        lab.run(second)
        one = lab.mine()
        [other] = of(stays)
        assert other != one
        lab.seen.add(other)
        (homes / other / 'hold').write_text('')
        p = subprocess.Popen([str(second)], env=lab.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        while 'holding' not in (line := p.stdout.readline()):
            assert line, 'the other app did not start'
        folders = {k: d for k, d in lab.folders(other).items() if d.exists()}
        before = {str(f): (f.lstat().st_ino, f.read_bytes()) for f in [homes / other / '.config/labels', homes / '.owners' / other]}
        lab.cli('remove', '--yes', '--purge-data', ID)
        # Only what looks like documents stays of the one that was removed: what `fill` made in its home, where there was any.
        left = sorted(str(p.relative_to(homes / one)) for p in (homes / one).rglob('*'))
        assert left in ([], ['of-the-owner', 'read-only']), left
        if left:
            lab.cli('data', 'clear', '--yes', '--space', one, ID)
        assert not (homes / one).exists()
        assert all(d.exists() for d in folders.values()), {k: d.exists() for k, d in folders.items()}
        assert {f: (os.lstat(f).st_ino, Path(f).read_bytes()) for f in before} == before
        assert p.poll() is None, 'the app that ran ended with the removal of the other one'
        (homes / other / 'hold').unlink()
        out, _ = p.communicate(timeout=60)
        assert p.returncode == 0 and f'still has: ' in out and stays in out, out
        print(f'  {gone} removed with its data while {stays} runs PASS')


if __name__ == '__main__':
    main()
