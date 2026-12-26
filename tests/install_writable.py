#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""An install that cannot write where it has to stops before it changes anything, and says which folder, why and what to do (PANPAK-FORMAT.md section 6.11), with the real program:

1. a folder whose rights were taken away, in the store or beside it: nothing changes, and after the command of the message, run as it is written, the install works and the data that was there is there;
2. a link in the place of a folder, or on the way to it: no command, the message says where it leads; a link to a folder that can be written is no trouble in the store;
3. the same as 1 for a folder of root; files of root in the store that make a write fail later get the same message, for the store; a program that runs as root in the home of a person stops before it writes,
   and a root account with a home of its own installs an app;
4. a read-only disk, a disk that is full, and one with less room than the app needs; a folder of the disk itself (`lost+found`) is no trouble.
   Parts 3 and 4 use `sudo`, in a temporary folder only, and run when PANPAK_TEST_SUDO=1 says so: the CI does.

  tests/install_writable.py
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import isolation
from data_owner import BIN, ID, Lab, nothing_runs

ME = os.geteuid()


class Folders(Lab):
    def picture(self):
        """Every file of the home: what it is, whose, and what is in it. What cannot be read is noted as such."""
        out = {}
        for top, dirs, files in os.walk(self.tmp):
            for name in [*dirs, *files]:
                p = Path(top) / name
                m = p.lstat()
                try:
                    body = os.readlink(p) if p.is_symlink() else p.read_bytes() if p.is_file() else ''
                except PermissionError:
                    body = 'not readable'
                out[str(p)] = (m.st_mode, m.st_uid, m.st_mtime_ns, body)
        return out

    def stopped(self, pkg, folder, *said, command=True):
        """The install of `pkg` stops at `folder` and changes nothing: the command of the message, or None."""
        nothing_runs(self)
        before = self.picture()
        p = self.install(pkg, ok=False)
        assert self.picture() == before, f'{folder}: the install changed something: {sorted(k for k, v in self.picture().items() if before.get(k) != v)}'
        assert '[y/N]' not in p.stdout + p.stderr, p.stderr
        for word in ('PANPAK-E', str(folder), 'Nothing was installed.', *said):
            assert word in p.stderr, (word, p.stderr)
        lines = [l.strip() for l in p.stderr.splitlines() if l.startswith('  ')]
        assert len(lines) == bool(command) and ('copy this command' in p.stderr) is bool(command), p.stderr
        assert not command or lines[0].endswith(f"'{folder}'"), lines
        return lines[0] if command else None

    def back(self, pkg, label):
        """The install works, and the app finds the data that `label` left."""
        self.install(pkg)
        out = self.start().stdout
        assert f'finds: {label}' in out, out
        self.cli('remove', '--yes', ID)


def sudo(*args):
    subprocess.run(['sudo', '-n', *map(str, args)], check=True)


def when_free(*args):
    """`sudo` for a change of a mount: the last process of an app that has ended may hold a file of the disk open for a moment."""
    until = time.monotonic() + 20
    while subprocess.run(['sudo', '-n', *map(str, args)], capture_output=True).returncode:
        if time.monotonic() > until:
            return sudo(*args)
        time.sleep(0.1)


def places(lab):
    return [lab.owner.parent, lab.store / 'userdata', lab.store / 'blobs', lab.store / 'apps', lab.store, lab.tmp / '.local/bin', lab.tmp / 'data/applications']


def rights(lab, a1):
    for folder in places(lab):
        for mode in (0o500, 0):
            folder.chmod(mode)
            command = lab.stopped(a1, folder, 'Its permissions do not let you write')
            assert command == f"chmod u+rwx '{folder}'", command
            subprocess.run(['sh', '-c', command], check=True)
            lab.back(a1, 'A1')
    # A name that a shell would read in another way.
    odd = lab.tmp / "a 'b' $(touch x); c"
    odd.mkdir()
    here, lab.env = lab.env, dict(lab.env, XDG_DATA_HOME=str(odd))
    odd.chmod(0o500)
    p = lab.install(a1, ok=False)
    [command] = [l.strip() for l in p.stderr.splitlines() if l.startswith('  ')]
    subprocess.run(['sh', '-c', command], check=True, cwd=lab.tmp)
    assert os.access(odd, os.W_OK) and not (lab.tmp / 'x').exists(), command
    lab.install(a1)
    lab.cli('remove', '--yes', ID)
    lab.env = here
    print('  1. a folder without its rights: nothing changes, and the command of the message puts it right PASS')


def links(lab, a1):
    away = lab.tmp / 'away'
    away.mkdir()
    # The folder of the files about the owners is never followed through a link, wherever it leads.
    kept = lab.owner.parent.rename(lab.tmp / 'kept-owners')
    lab.owner.parent.symlink_to(away)
    lab.stopped(a1, lab.owner.parent, f'{lab.owner.parent} is a link that leads to {away}.', command=False)
    p = lab.run(a1, ok=False)
    assert 'PANPAK-E2013' in p.stderr and f'leads to {away}.' in p.stderr and 'Nothing was changed.' in p.stderr and 'chown' not in p.stderr and 'chmod' not in p.stderr, p.stderr
    assert not list(away.iterdir()), 'something was written through the link'
    lab.owner.parent.unlink()
    kept.rename(lab.owner.parent)
    # A folder of the store that was moved to another place works, and has no command when it cannot be written there.
    blobs = lab.store / 'blobs'
    blobs.rename(away / 'blobs')
    blobs.symlink_to(away / 'blobs')
    lab.back(a1, 'A1')
    (away / 'blobs').chmod(0o500)
    lab.stopped(a1, blobs, f'Its permissions do not let you write to it. {blobs} is a link that leads to {away / "blobs"}.', command=False)
    (away / 'blobs').chmod(0o700)
    blobs.unlink()
    (away / 'blobs').rename(blobs)
    # A link on the way: the folder that is named is below it.
    share = lab.tmp / 'share'
    share.symlink_to(lab.tmp / 'data')
    here, lab.env = lab.env, dict(lab.env, XDG_DATA_HOME=str(share))
    lab.owner.parent.chmod(0o500)
    lab.stopped(a1, share / lab.owner.parent.relative_to(lab.tmp / 'data'), f'Its permissions do not let you write to it. {share} is a link that leads to {lab.tmp / "data"}.', command=False)
    lab.owner.parent.chmod(0o700)
    lab.env = here
    share.unlink()
    lab.back(a1, 'A1')
    print('  2. a link: no command, and the message says where it leads PASS')


def root(lab, a1):
    def put_right(folder, said):
        inside = lab.store in [folder, *folder.parents]
        command = lab.stopped(a1, folder, said)
        assert command == f"sudo chown {'-hR' if inside else '-h'} {ME} '{folder}' && chmod u+rwx '{folder}'", command
        subprocess.run(['sh', '-c', command], check=True)
        assert not [p for p in [lab.store, *lab.store.rglob('*')] if p.lstat().st_uid != ME], 'the command left files of root'
        lab.back(a1, 'A1')

    try:
        for folder in places(lab):
            sudo('chown', *(['-R'] if lab.store in [folder, *folder.parents] else []), 'root', folder)
            sudo('chmod', '0700', folder)
            put_right(folder, 'It belongs to another account.')
        # The folder stayed of the person, and something in it is of root: a write fails later, and the message is for the store.
        lab.install(a1)
        nothing_runs(lab)
        for p in (lab.store / 'locks').iterdir():
            sudo('chown', 'root', p)
            sudo('chmod', 'go-w', p)
        p = lab.install(a1, ok=False)
        assert f'cannot write to the folder {lab.store}. Something in it belongs to another account.' in p.stderr, p.stderr
        [command] = [l.strip() for l in p.stderr.splitlines() if l.startswith('  ')]
        assert command == f"sudo chown -hR {ME} '{lab.store}' && chmod u+rwx '{lab.store}'", command
        subprocess.run(['sh', '-c', command], check=True)
        lab.back(a1, 'A1')
        # The start of a package file says the same of the folder that it needs.
        sudo('chown', 'root', lab.owner.parent)
        p = lab.run(a1, ok=False)
        assert 'PANPAK-E2013' in p.stderr and f"sudo chown -hR {ME} '{lab.owner.parent}'" in p.stderr and 'Nothing was changed.' in p.stderr, p.stderr
        sudo('chown', ME, lab.owner.parent)
        # The program itself run by root, in the home of the person. An app from before the files about the owners is installed: every command makes them, at its end.
        lab.install(a1)
        nothing_runs(lab)
        lab.as_before()
        before = lab.picture()
        for args in ([BIN / 'panpak', 'install', '--yes', '--trust-first-key', a1], [BIN / 'panpak', 'list'], [BIN / 'panpak', 'gc'], [BIN / 'panpak', 'allow', ID, 'microphone'], [BIN / 'panpak', 'deny', ID], [a1], [BIN / 'panpak-stub', 'prepare', a1]):
            p = subprocess.run(['sudo', '-n', 'env', *[f'{k}={v}' for k, v in lab.env.items() if k in ('HOME', 'LC_ALL') or k.startswith(('XDG_', 'PANPAK_'))], *map(str, args)],
                               capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
            assert p.returncode and 'Do not run Panpak with sudo' in p.stderr and 'chown' not in p.stderr, (args, p.stderr)
            assert lab.picture() == before, f'{args}: root changed something in the home of the person'
        lab.cli('remove', '--yes', ID)
        # The commands of an author run as root in the home of another account when nobody typed `sudo` (a container), and stop with it.
        env = [f'{k}={v}' for k, v in lab.env.items() if k in ('HOME', 'LC_ALL') or k.startswith(('XDG_', 'PANPAK_'))]
        for typed in (True, False):
            folder = lab.tmp / f'new-{typed}'
            folder.mkdir()
            p = subprocess.run(['sudo', '-n', 'env', *([] if typed else ['-u', 'SUDO_UID']), *env, str(BIN / 'panpak'), 'init', str(folder)], capture_output=True, text=True, timeout=60,
                               stdin=subprocess.DEVNULL)
            assert ('Do not run Panpak with sudo' in p.stderr) is typed and (folder / 'panpak.toml').exists() is not typed, (typed, p.returncode, p.stderr)
        sudo('chown', '-hR', ME, lab.tmp)
        lab.back(a1, 'A1')
        # A root account with a home of its own.
        own = lab.tmp / 'root-home'
        sudo('mkdir', '-m', '0700', own)
        p = subprocess.run(['sudo', '-n', 'env', '-i', f'PATH={os.environ["PATH"]}', 'LC_ALL=C', f'HOME={own}', f'XDG_RUNTIME_DIR={own}', 'PANPAK_NO_BACKGROUND=1', str(BIN / 'panpak'), 'install', '--yes',
                            '--trust-first-key', '--runtime', str(BIN / 'panpak-stub'), str(a1)], capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        assert p.returncode == 0, p.stderr
    finally:
        sudo('chown', '-R', '-h', ME, lab.tmp)
    print('  3. something of root: nothing changes, and the command of the message puts it right; no command for root itself PASS')


def disks(lab, a1):
    disk = lab.tmp / 'disk'
    disk.mkdir()
    store = disk / 'panpak'
    sudo('mount', '-t', 'tmpfs', '-o', f'size=64m,uid={ME},mode=0700', 'tmpfs', disk)
    here, lab.env = lab.env, dict(lab.env, XDG_DATA_HOME=str(disk))

    def fill(leave):
        with open(disk / 'big', 'wb', buffering=0) as f:
            try:
                while leave < os.statvfs(disk).f_bavail * os.statvfs(disk).f_frsize:
                    f.write(bytes(1 << 16))
            except OSError:
                pass

    try:
        lab.install(a1)
        lab.start()
        lab.cli('remove', '--yes', ID)
        nothing_runs(lab)
        sudo('mkdir', '-m', '0700', store / 'lost+found')
        lab.install(a1)
        lab.cli('remove', '--yes', ID)
        lab.cli('gc')
        when_free('mount', '-o', 'remount,ro', disk)
        lab.stopped(a1, store, 'The disk is read-only.', command=False)
        sudo('mount', '-o', 'remount,rw,size=64m', disk)
        new = lab.pack('A2', 'a', 2, extra=['--previous', a1])
        for leave in (0, (5 << 20) + (1 << 17)):   # `fill` stops at most 64 KiB below
            fill(leave)
            lab.stopped(new, disk, 'There is not enough space in', f'{leave >> 20} MiB are free', command=False)
            (disk / 'big').unlink()
        lab.install(new)
        assert 'finds: A1' in lab.start().stdout
        lab.cli('remove', '--yes', ID)
    finally:
        lab.env = here
        when_free('umount', disk)
    print('  4. a read-only disk, a full one and one with too little room: nothing changes and nothing is asked PASS')


def main():
    if ME == 0:
        isolation.skip('root can write everywhere')
    with tempfile.TemporaryDirectory(prefix='panpak-writable-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        lab = Folders(tmp, isolation.runtime_dir('writable-rt-'))
        a1 = lab.pack('A1', 'a', 1)
        lab.install(a1)
        lab.start()
        lab.cli('remove', '--yes', ID)
        rights(lab, a1)
        links(lab, a1)
        if os.environ.get('PANPAK_TEST_SUDO') == '1':
            root(lab, a1)
            disks(lab, a1)
        else:
            isolation.skip_part('install_writable: files of root and the disks', 'it uses sudo: PANPAK_TEST_SUDO=1 allows it')
    print('install writable PASS')


if __name__ == '__main__':
    main()
