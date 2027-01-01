#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Whose the data of an app are, and the warnings of its author, after the app is gone (PANPAK-FORMAT.md 6.11), with real binaries.

`userdata/.owners/<id>` keeps the key of an app beside its data. Checked here:

  1. an app installed before the file existed: the next command writes it; no file of the app is read, moved or changed (inode, times, content), and doing it
     again changes nothing; the start of the app does it too;
  2. a file that is cut, edited, empty or another one's: with the app installed it is made again from the app, and the data stay with the app; with no app
     installed an install asks and, with no answer, installs nothing and touches nothing; `--use-existing-data` gives the data; one that cannot be read,
     or is of a newer panpak, is not written over;
  3. an app removed with its data kept and installed again: no question; with another key: the question;
  4. the floor of the author stays after a removal, with the data and without them; nothing is kept for an app that never had one;
  5. `allow-unsafe-versions` removes the warning as it is now: a higher one, or a version that carries it, brings it back;
  6. protected mode holds for the record by its own path and for the package file, with the installed runtime and by itself;
  7. `data clear` waits for no copy of the app to run.
"""
import fcntl
import os
import re
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

# An id for each test that uses this lab. The copies of an app share a folder in /dev/shm that is named after the user and the id, and the lock that says that a copy is
# alive is in the runtime folder, which each test has of its own: two tests with one id, run together, would each empty the folder of the other.
ID = 'org.example.owner.' + Path(sys.argv[0]).stem.replace('_', '')
APP = '''#!/bin/sh
f="$HOME/.config/labels"
mkdir -p "$HOME/.config"
echo "LABEL finds: $(cat "$f" 2>/dev/null | tr '\\n' ' ')"
echo LABEL >> "$f"
if [ -e "$HOME/hold" ]; then
  echo holding
  while [ -e "$HOME/hold" ]; do /usr/bin/sleep 0.1; done
  echo "still has: $(cat "$f" | tr '\\n' ' ')"
fi
/usr/bin/python3 -I -c 'import socket
try:
    socket.create_connection(("127.0.0.1", PORT), timeout=3); print("network open")
except OSError: print("network closed")'
'''


class Lab:
    def __init__(self, tmp, runtime):
        self.tmp = tmp
        self.env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                        XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_NO_BACKGROUND='1', PANPAK_TEST_REAL_HOME=str(tmp))
        for gone in ('WAYLAND_DISPLAY', 'PANPAK_RECOVERY'):
            self.env.pop(gone, None)
        self.store = tmp / 'data/panpak'
        self.app = self.store / 'apps' / ID
        self.data = self.store / 'userdata' / ID
        self.owner = self.store / 'userdata/.owners' / ID
        self.floors = self.store / 'userdata/.floors'
        self.listener = socket.socket()
        self.listener.bind(('127.0.0.1', 0))
        # Nobody takes the connections: each start of an app with the network leaves one in this queue, and with the queue full the next one looks closed.
        self.listener.listen(256)
        self.port = self.listener.getsockname()[1]
        for k in 'abc':
            out = self.run(BIN / 'panpak', 'key', 'new', '-o', tmp / f'{k}.key').stdout
            words = [w for line in out.split('RECOVERY PHRASE')[1].splitlines() if line.startswith('    ') for w in line.split()]
            assert len(words) == 24, len(words)
            (tmp / f'{k}.words').write_text(' '.join(words))
            (tmp / f'{k}.words').chmod(0o600)
        self.n = 0

    def run(self, *args, ok=True):
        p = subprocess.run([str(a) for a in args], env=self.env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        assert (p.returncode == 0) is ok or ok is None, f'{args}: exit {p.returncode}\n{p.stdout}{p.stderr}'
        return p

    def cli(self, *args, ok=True):
        return self.run(BIN / 'panpak', *args, ok=ok)

    def answer(self, word, *args, language='C'):
        """`panpak` at a terminal, with the answer of a person: the status and what was printed."""
        ours, theirs = os.openpty()
        try:
            os.write(ours, word.encode() + b'\n')
            p = subprocess.run([str(BIN / 'panpak'), *args], env=dict(self.env, LC_ALL=language), stdin=theirs, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
        finally:
            os.close(ours)
            os.close(theirs)
        return p.returncode, p.stdout

    def pack(self, label, key, revision, floor=0, extra=(), channel=''):
        self.n += 1
        tree = self.tmp / f'tree{self.n}'
        tree.mkdir()
        (tree / 'hello').write_text(APP.replace('LABEL', label).replace('PORT', str(self.port)))
        (tree / 'hello').chmod(0o755)
        (tree / 'panpak.toml').write_text(
            f'[app]\nid="{ID}"\nname="Owner"\nversion="{revision}.0"\nentry="hello"\n[release]\nrevision={revision}\nfloor={floor}\n{channel}'
            f'[permissions]\nnetwork=true\nnetwork_allow_tcp=[{self.port}]\n')
        out = self.tmp / f'{label}-{self.n}.panpak'
        self.cli('pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', self.tmp / f'{key}.key', '-o', out, *extra)
        return out

    def install(self, pkg, *extra, ok=True):
        return self.cli('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', *extra, pkg, ok=ok)

    def start(self, ok=True):
        return self.run(self.tmp / '.local/bin' / ID, ok=ok)

    def floors_name(self):
        """The name and the text of the file that keeps the warnings of the author of the key `a` once its app and its data are gone, made in another store."""
        away = dict(self.env, XDG_DATA_HOME=str(self.tmp / 'away'), XDG_CACHE_HOME=str(self.tmp / 'away-cache'), HOME=str(self.tmp / 'away-home'))
        (self.tmp / 'away-home').mkdir()
        here, self.env = self.env, away
        try:
            self.install(self.pack('AW', 'a', 2, floor=2))
            self.cli('remove', '--yes', '--purge-data', ID)
        finally:
            self.env = here
        [f] = (self.tmp / 'away/panpak/userdata/.floors').glob('*')
        return f.name, f.read_text()

    def as_before(self):
        """The store as a panpak from before these files leaves it."""
        t = self.app / 'trust'
        t.write_text(''.join(l + '\n' for l in t.read_text().splitlines() if not l.startswith('space=')))
        if self.owner.exists():
            self.owner.unlink()

    def picture(self):
        """Every file of the app: where it is on the disk, its times, its rights and its content."""
        out = {}
        for base in (self.data, self.tmp / 'cache/panpak' / ID):
            for p in sorted([base, *base.rglob('*')]) if base.exists() else []:
                m = p.lstat()
                out[str(p)] = (m.st_ino, m.st_dev, m.st_mode, m.st_size, m.st_mtime_ns, m.st_ctime_ns, p.read_bytes() if p.is_file() else b'')
        return out

    def trust(self):
        return dict(l.split('=', 1) for l in (self.app / 'trust').read_text().splitlines() if '=' in l)

    def strangers(self):
        """Take away the spaces that are not the first one of the id, which a case made."""
        nothing_runs(self)
        homes = self.store / 'userdata'
        for d in [*homes.glob(ID + '@*'), *(homes / '.owners').glob(ID + '@*'), *(self.tmp / 'cache/panpak').glob(ID + '@*')]:
            if d.is_dir():
                shutil.rmtree(d)
            elif not d.name.endswith('@unreadable') and '@newer-' not in d.name:
                d.unlink()

    def fields(self):
        return dict(l.split('=', 1) for l in self.owner.read_text().splitlines() if '=' in l)


def migration(lab):
    a1 = lab.pack('A1', 'a', 1)
    lab.install(a1)
    lab.start()
    pub = lab.fields()['key']
    lab.as_before()
    before, trust = lab.picture(), (lab.app / 'trust').read_text()
    lab.cli('list')
    assert not lab.owner.exists(), 'a command that only reads wrote the file'
    lab.cli('hide', ID)
    assert lab.fields()['key'] == pub and lab.fields()['space'] == ID and lab.owner.stat().st_mode & 0o777 == 0o600
    assert f'space={ID}' in (lab.app / 'trust').read_text() and trust in (lab.app / 'trust').read_text().replace(f'space={ID}\n', '')
    assert lab.picture() == before, 'the migration touched a file of the app'
    first = lab.owner.read_bytes()
    lab.cli('show', ID)
    assert lab.owner.read_bytes() == first and lab.picture() == before
    assert 'A1 finds: A1' in lab.start().stdout
    print('  an app from before the file: written by the next command, no file of the app touched, the second time nothing changes PASS')
    return a1, pub


def cannot_be_used(lab, a1, b1, good):
    """One rule for every file beside the data that cannot be used, whatever the reason (PANPAK-FORMAT.md section 6.11): a package file does not start by itself, an install asks one question, and nothing
    that is there is touched."""
    floors = lab.owner.parent.with_name('.floors')
    newer = good.replace('format=1', 'format=2')
    kept = [f for f in floors.glob('*')] if floors.is_dir() else []
    assert not kept, 'the case needs an app with no warning kept'
    name = None
    for what in ('damaged', 'newer', 'no rights', 'damaged warnings', 'warnings of a newer panpak'):
        if what == 'no rights' and os.geteuid() == 0:
            continue
        lab.owner.write_text({'damaged': good[:40], 'newer': newer}.get(what, good))
        if 'warnings' in what:
            # The file of the warnings has a name made of a hash: an app with a floor makes it once.
            if name is None:
                name, text = lab.floors_name()
            floors.mkdir(exist_ok=True)
            (floors / name).write_text(text[:30] if what.startswith('damaged') else text.replace('format=1', 'format=2'))
        if what == 'no rights':
            lab.owner.chmod(0)
        before = lab.picture()
        for pkg, label in ((a1, 'A1'), (b1, 'B1')):
            p = lab.run(pkg, ok=False)
            assert 'PANPAK-E2013' in p.stderr and 'panpak install' in p.stderr and 'panpak remove' not in p.stderr and 'finds' not in p.stdout, (what, p.stderr)
            assert ('update Panpak first' in p.stderr) == ('newer' in what), (what, p.stderr)
            # Its own data are known: only a warning is at stake, and the question says no more.
            own = label == 'A1' and 'warnings' in what
            args = ('install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(pkg))
            p = lab.cli(*args, '--yes', ok=False)
            assert 'PANPAK-E2013' in p.stderr and 'Nothing was installed' in p.stderr and (str(lab.data) in p.stderr) is not own, (what, p.stderr)
            status, out = lab.answer('n', *args)
            assert status != 0 and out.count('[y/N]') == 1 and not (lab.app / 'current').exists(), (what, out)
            assert ('update Panpak first' in out) == ('newer' in what) and 'may no longer know it' in out and (str(lab.data) in out) is not own and ('from scratch' in out) is not own, (what, out)
            # The letters after the question and the word of a yes are those of the language of the question; a word of another language is a no.
            status, out = lab.answer('s', *args)
            assert status != 0 and not (lab.app / 'current').exists(), (what, out)
            word, language = ('y', 'C') if what.startswith('damaged') else ('Sì', 'it_IT.UTF-8')
            status, out = lab.answer(word, *args, language=language)
            assert out.count('[y/N]' if language == 'C' else '[s/N]') == 1, (what, out)
            assert status == 0 and (f'{label} finds: \n' in lab.start().stdout) is not own, (what, out)
            if own:
                lab.cli('remove', '--yes', ID)
                shutil.rmtree(lab.data)
                shutil.copytree(lab.tmp / 'kept-data', lab.data, symlinks=True)
                before = lab.picture()
                continue
            assert lab.picture() == before, f'{what}: the install touched what was there'
            lab.cli('remove', '--yes', ID)
            lab.strangers()
        lab.owner.chmod(0o600)
        for f in floors.glob('*'):
            f.unlink()
    floors.rmdir()
    # The only data that a damaged file is about can still be given, by a person who asks for it.
    lab.owner.write_text(good[:40])
    assert 'PANPAK-E2013' in lab.install(a1, '--use-existing-data', ok=False).stderr
    status, out = lab.answer('y', 'install', '--trust-first-key', '--offline', '--use-existing-data', '--runtime', str(BIN / 'panpak-stub'), str(a1))
    assert status == 0 and 'may no longer know it' in out and 'from scratch' not in out and 'A1 finds: A1' in lab.start().stdout, out
    lab.cli('remove', '--yes', ID)
    # While another app of the id is installed the way out begins with its removal.
    lab.install(b1)
    floors.mkdir()
    (floors / name).write_text(text[:30])
    p = lab.run(a1, ok=False)
    assert 'PANPAK-E2013' in p.stderr and f'panpak remove {ID}' in p.stderr and 'only if you trust who made this file' in p.stderr, p.stderr
    (floors / name).unlink()
    floors.rmdir()
    lab.cli('remove', '--yes', ID)
    lab.strangers()
    # The folder is not of the person any more: no answer can help, and the message names it.
    if os.geteuid() != 0:
        for mode in (0o500, 0):
            lab.owner.parent.chmod(mode)
            for code, p in (('PANPAK-E2013', lab.run(a1, ok=False)), ('PANPAK-E2000', lab.install(b1, ok=False))):
                assert code in p.stderr and str(lab.owner.parent) in p.stderr and 'chmod u+rwx' in p.stderr, (oct(mode), p.stderr)
            lab.owner.parent.chmod(0o700)
    # The data are deleted, and the file of a newer panpak stays: it is not lost, and it keeps nobody out.
    lab.owner.write_text(newer)
    p = lab.cli('data', 'clear', '--yes', ID, ok=False)
    assert 'PANPAK-E2013' in p.stderr and '--unknown-owner' in p.stderr and lab.data.exists(), p.stderr
    status, out = lab.answer('y', 'data', 'clear', '--unknown-owner', ID)
    assert status == 0 and not lab.data.exists() and lab.owner.read_text() == newer, out
    print('  a file that is damaged, not readable or of a newer panpak: one rule, a start stops, an install asks once, nothing is touched PASS')


def damaged(lab, a1, pub):
    good = lab.owner.read_text()
    bad = {'cut': good[:len(good) // 2], 'empty': '', 'edited': good.replace('floor=0', 'floor=3'), 'zeros': '\0' * 300,
           'of another app': good.replace(ID, 'org.example.other')}
    for what, text in bad.items():
        lab.owner.write_text(text)
        p = lab.cli('doctor', ok=None)
        assert 'the file is damaged' in p.stdout, (what, p.stdout, p.stderr)
        before = lab.picture()
        lab.cli('hide', ID)
        lab.cli('show', ID)
        assert lab.owner.read_text() == good, f'{what}: not made again from the installed app'
        assert lab.owner.with_name(ID + '@unreadable').read_text() == text and lab.picture() == before
        assert 'the file is damaged' not in lab.cli('doctor', ok=None).stdout
    # Not written over: a newer format, and a file that is not a file.
    lab.owner.write_text(good.replace('format=1', 'format=2'))
    lab.cli('hide', ID)
    assert 'format=2' in lab.owner.read_text()
    assert 'update Panpak before you remove the app' in lab.cli('doctor', ok=None).stdout
    lab.owner.unlink()
    lab.owner.symlink_to(lab.tmp / 'a.key')
    lab.cli('show', ID)
    assert lab.owner.is_symlink() and 'cannot' not in lab.start().stderr
    assert 'What to do: check that there is free disk space' in lab.cli('doctor', ok=None).stdout
    lab.owner.unlink()
    # A folder that cannot be written: nothing can be counted for sure, so `doctor` looks; the app works.
    lab.as_before()
    lab.owner.parent.chmod(0o500)
    lab.cli('hide', ID)
    assert not lab.owner.exists() and 'What to do: check that there is free disk space' in lab.cli('doctor', ok=None).stdout
    assert 'finds:' in lab.start().stdout
    lab.owner.parent.chmod(0o700)
    lab.cli('doctor', '--fix', ok=None)
    assert lab.owner.read_text() == good

    # With no app installed the data are nobody's for sure: they stay closed until a person says so.
    lab.cli('remove', '--yes', ID)
    b1 = lab.pack('B1', 'b', 1)
    lab.install(a1)
    assert lab.fields()['key'] == pub
    lab.cli('remove', '--yes', ID)
    for f in lab.owner.parent.glob('*'):
        f.unlink()
    before = lab.picture()
    for pkg in (a1, b1):
        # No file: nobody can be asked, so the app has data of its own, and these stay as they are.
        p = lab.install(pkg)
        assert 'starts without data' in p.stdout and 'finds: \n' in lab.start().stdout and lab.picture() == before, p.stdout
        lab.cli('remove', '--yes', ID)
        assert lab.picture() == before
        lab.strangers()
    kept = lab.tmp / 'kept-data'
    shutil.copytree(lab.data, kept, symlinks=True)
    cannot_be_used(lab, a1, b1, good)
    lab.strangers()
    if lab.data.exists():
        shutil.rmtree(lab.data)
    shutil.copytree(kept, lab.data, symlinks=True)
    # Another author, and a file that is in order.
    lab.owner.write_text(good)
    lab.install(b1)
    assert lab.owner.read_text() == good and 'finds: \n' in lab.start().stdout
    lab.cli('remove', '--yes', ID)
    lab.strangers()
    lab.owner.write_text(bad['cut'])
    status, out = lab.answer('y', 'install', '--trust-first-key', '--offline', '--use-existing-data', '--runtime', str(BIN / 'panpak-stub'), str(a1))
    assert status == 0, out
    assert lab.fields()['key'] == pub
    lab.cli('remove', '--yes', ID)
    # The file of A is lost: the data are of nobody, and a person gives them to B.
    lab.owner.unlink()
    lab.install(b1, '--use-existing-data')
    assert lab.fields()['key'] != pub and 'B1 finds: A1' in lab.start().stdout
    # An older panpak removed A and installed B where the data of A were: the file is of A, the app is B. Nothing changes while B is there; once it is removed the
    # data are of neither for sure.
    lab.owner.write_text(good)
    t = lab.app / 'trust'
    t.write_text(''.join(l + '\n' for l in t.read_text().splitlines() if not l.startswith('space=')))
    lab.cli('hide', ID)
    lab.cli('show', ID)
    assert lab.owner.read_text() == good and 'space=' not in t.read_text() and 'KO   Owner' not in lab.cli('doctor', ok=None).stdout
    lab.cli('remove', '--yes', ID)
    before = lab.picture()
    for pkg in (a1, b1):
        lab.install(pkg)
        assert 'finds: \n' in lab.start().stdout and lab.picture() == before, 'data that two authors used were given to one of them'
        lab.cli('remove', '--yes', ID)
        lab.strangers()
    # The cache alone is data too.
    cache = lab.tmp / 'cache/panpak' / ID
    assert lab.answer('y', 'data', 'clear', '--unknown-owner', ID)[0] == 0
    (cache / 'x').mkdir(parents=True)
    (cache / 'x/file').write_text('of somebody')
    lab.install(a1)
    assert (cache / 'x/file').read_text() == 'of somebody' and lab.trust()['space'] != ID
    lab.cli('remove', '--yes', ID)
    lab.strangers()
    # From scratch: the data go, and then nothing is asked.
    assert lab.answer('y', 'data', 'clear', '--unknown-owner', ID)[0] == 0
    assert not list(lab.owner.parent.iterdir()) and not lab.data.exists() and not lab.floors.exists(), 'something still names the app'
    lab.install(a1)
    assert 'finds: \n' in lab.start().stdout
    print('  a damaged, missing or newer file: made again from the installed app; with no app nothing is installed, opened or deleted until a person says so PASS')


def floors(lab, a1):
    # A package of another channel shows the floor and does not enter: the installed version is below it.
    fixed = lab.pack('A5', 'a', 5, floor=5)
    seen = lab.pack('A5beta', 'a', 5, floor=5, channel='channel="beta"\n')
    lab.install(seen, ok=False)
    assert lab.fields()['floor'] == '5' and lab.fields()['floor_version'] == '5.0', lab.fields()
    current = (lab.app / 'current').resolve()
    for how, cmd in {'the launcher': [lab.tmp / '.local/bin' / ID], 'the record by its path': [BIN / 'panpak-stub', 'run', current],
                     'the package with the installed runtime': [BIN / 'panpak-stub', 'run', a1], 'the package by itself': [a1]}.items():
        p = lab.run(*cmd)
        assert 'network closed' in p.stdout and 'protected mode' in p.stderr, (how, p.stdout, p.stderr)
    # The file that names the owner is damaged, so only the pin of the installed app knows the floor. It holds for a later key of the author, and not after a step of the recovery key: the floor
    # may be of a thief.
    good = lab.owner.read_text()
    for step, holds in ((['--rotate-from-file', lab.tmp / 'a.key', '--recovery', lab.fields()['recovery']], True), (['--recover-with', lab.tmp / 'a.words'], False)):
        later = lab.pack('A3', 'c', 3, extra=['--previous', a1, *step])
        lab.owner.write_text(good[:40])
        p = lab.run(later)
        assert ('network closed' in p.stdout) is holds and ('protected mode' in p.stderr) is holds, (step[0], p.stdout, p.stderr)
        lab.owner.write_text(good)
    # Removed, with the data and without them: the version of the warning does not come back.
    for args in ([], ['--purge-data']):
        p = lab.cli('remove', '--yes', *args, ID)
        assert ('the author reported a serious problem' in p.stdout) is bool(args), p.stdout
        p = lab.install(a1, ok=False)
        assert 'PANPAK-E4003' in p.stderr and f'panpak allow-unsafe-versions {ID}' in p.stderr, p.stderr
        assert 'network closed' in lab.run(a1).stdout, 'the package file by itself had the network'
        assert not (lab.app / 'current').exists()
        lab.install(fixed)
        assert 'network open' in lab.start().stdout
    # Another author is not bound by it, and does not see it.
    lab.cli('remove', '--yes', '--purge-data', ID)
    kept = [p for p in lab.floors.iterdir()]
    assert len(kept) == 1 and 'example' not in kept[0].name + kept[0].read_text(), 'the name of a removed app can be read'
    lab.install(lab.pack('B2', 'b', 1))
    lab.cli('remove', '--yes', '--purge-data', ID)
    # A damaged file of the kept floors is not "no warning".
    text = kept[0].read_text()
    kept[0].write_text(text.replace('=5,', '=1,'))
    p = lab.install(a1, ok=False)
    assert 'PANPAK-E2013' in p.stderr and 'may no longer know it' in p.stderr, p.stderr
    # Nor is one of a newer panpak, which is not taken away.
    newer = text.replace('format=1', 'format=2')
    kept[0].write_text(newer)
    for p in (lab.install(a1, ok=False), lab.cli('allow-unsafe-versions', '--yes', ID, ok=False)):
        assert 'PANPAK-E2013' in p.stderr and 'update Panpak' in p.stderr and kept[0].read_text() == newer, p.stderr
    p = lab.run(a1, ok=False)
    assert 'PANPAK-E2013' in p.stderr and 'finds' not in p.stdout, p.stderr
    kept[0].write_text(text)
    print('  the warning of the author holds for every way to start, and after a removal with or without the data; nothing names the app PASS')

    # Set aside, as it is now.
    assert 'PANPAK-E5004' in lab.cli('allow-unsafe-versions', ID, ok=False).stderr
    p = lab.cli('allow-unsafe-versions', '--yes', ID)
    assert 'access to the internet' in p.stdout
    assert 'no warning' in lab.cli('allow-unsafe-versions', '--yes', ID, ok=False).stderr
    lab.install(a1)
    assert 'network open' in lab.start().stdout
    # The same floor seen again by a check of the updates changes nothing after it was set aside for the installed app.
    lab.install(seen, ok=False)
    assert 'network open' in lab.start().stdout and lab.fields()['waived_floor'] == '5', 'the same warning came back by itself'
    # A higher one holds.
    lab.install(lab.pack('A6beta', 'a', 6, floor=6, channel='channel="beta"\n'), ok=False)
    assert 'network closed' in lab.start().stdout
    # The kept warnings cannot be set aside (of a newer panpak): then nothing is, not even for the installed app.
    text = kept[0].read_text()
    kept[0].write_text(text.replace('format=1', 'format=2'))
    trust = (lab.app / 'trust').read_text()
    assert 'PANPAK-E0002' in lab.cli('allow-unsafe-versions', '--yes', ID, ok=False).stderr
    assert (lab.app / 'trust').read_text() == trust and 'network closed' in lab.start().stdout
    kept[0].write_text(text)
    p = lab.cli('allow-unsafe-versions', '--yes', ID)
    assert 'before 6.0' in p.stdout, p.stdout
    assert 'network open' in lab.start().stdout
    # Removed and installed again, with the data and without them: what the person said stays said.
    for args in ([], ['--purge-data']):
        lab.cli('remove', '--yes', *args, ID)
        lab.install(a1)
        assert 'network open' in lab.start().stdout
    # So does the same one once a version that carries it was installed.
    six = lab.pack('A6', 'a', 6, floor=6)
    lab.install(six)
    assert 'waived_floor' not in lab.fields(), lab.fields()
    assert 'PANPAK-E4003' in lab.install(a1, '--allow-downgrade', ok=False).stderr
    lab.cli('allow-unsafe-versions', '--yes', ID)
    lab.install(a1, '--allow-downgrade')
    assert 'network open' in lab.start().stdout
    print('  allow-unsafe-versions: only the warning of that moment; a higher one, or a version that carries it, brings it back PASS')


def broken_states(lab, a1):
    """An app whose installed record is damaged, and one whose first install was stopped after the pin: the warning holds, and can be set aside, there too."""
    five = lab.pack('A5', 'a', 5, floor=5)
    for state in ('damaged', 'stopped'):
        lab.cli('remove', '--yes', '--purge-data', ID, ok=None)
        for d in (lab.owner.parent, lab.floors):
            for f in d.glob('*'):
                f.unlink()
        lab.install(five)
        if state == 'damaged':
            record = (lab.app / 'current').resolve()
            record.chmod(0o644)
            record.write_bytes(record.read_bytes()[:-9])
        else:
            (lab.app / 'current').unlink()
        accept = ['--accept-new-permissions'] if state == 'damaged' else []
        p = lab.install(a1, *accept, ok=False)
        assert 'PANPAK-E4003' in p.stderr and f'panpak allow-unsafe-versions {ID}' in p.stderr, (state, p.stderr)
        assert 'before 5.0' in lab.cli('allow-unsafe-versions', '--yes', ID).stdout, state
        if state == 'damaged':   # nobody knows what is there, and a later version was seen: the person says that an older one is meant
            assert 'PANPAK-E4001' in lab.install(a1, *accept, ok=False).stderr
            accept.append('--allow-downgrade')
        lab.install(a1, *accept)
        assert 'network open' in lab.start().stdout and lab.fields()['waived_floor'] == '5', (state, lab.fields())
    # The floor of a package that enters over a damaged record is remembered, and what the person chose for protected mode ends with it.
    lab.install(lab.pack('A6beta', 'a', 6, floor=6, channel='channel="beta"\n'), ok=False)
    lab.cli('allow-internet', '--yes', ID)
    assert (lab.app / 'protected-net').exists()
    record = (lab.app / 'current').resolve()
    record.chmod(0o644)
    record.write_bytes(record.read_bytes()[:-9])
    lab.install(lab.pack('A7', 'a', 7, floor=7), '--accept-new-permissions')
    assert lab.fields()['floor'] == '7', lab.fields()
    assert not (lab.app / 'protected-net').exists(), 'the internet stays on for the next warning'
    # Data that came between an install that an earlier panpak left half way, which names no data, and the next one are not opened without a word.
    (lab.app / 'current').unlink()
    lab.owner.unlink()
    record = lab.app / 'trust'
    record.write_text(''.join(l + '\n' for l in record.read_text().splitlines() if not l.startswith('space=')))
    stopped = record.read_bytes()
    (lab.data / 'foreign').write_text('of another package')
    eight = lab.pack('A8', 'a', 8, floor=8)
    p = lab.install(eight)
    assert 'starts without data' in p.stdout and lab.trust()['space'] != ID and (lab.data / 'foreign').exists(), p.stdout
    (lab.app / 'current').unlink()
    record.write_bytes(stopped)
    lab.strangers()
    lab.install(eight, '--use-existing-data')
    assert lab.trust()['space'] == ID
    assert lab.fields()['floor'] == '8', lab.fields()
    # The key record is lost or damaged: no package enters, whoever signed it, and nothing beside the data changes. The way out is the removal: the author is known from
    # the installed version, so a package of the same author finds the data, and one of another author is refused until the person gives them to it.
    b8 = lab.pack('B8', 'b', 8)
    whole = (lab.app / 'trust').read_bytes()
    for spoiled in (None, whole.replace(b'floor=8', b'floor=x'), whole[:40], whole.replace(b'root=', b'rOot=')):
        if spoiled is None:
            (lab.app / 'trust').unlink()
        else:
            (lab.app / 'trust').write_bytes(spoiled)
        had = lab.owner.read_bytes()
        for pkg in (eight, a1, b8):
            assert 'PANPAK-E1004' in lab.install(pkg, '--use-existing-data', ok=False).stderr
        lab.cli('doctor', '--fix', ok=None)
        assert lab.owner.read_bytes() == had, 'what is not whole was copied beside the data'
        p = lab.cli('remove', '--yes', ID)
        assert 'To go on' not in p.stdout + p.stderr, p.stdout + p.stderr
        assert 'PANPAK-E4003' in lab.install(a1, ok=False).stderr, 'the warning outlives a damaged record'
        assert 'of another author' in lab.install(b8, '--use-existing-data', ok=False).stderr
        lab.install(eight)
        assert lab.fields()['floor'] == '8' and lab.trust()['space'] == ID, lab.fields()
    # An app that was not migrated yet, with a damaged key record: the removal writes down who the author is, from the installed version.
    # The same when it is the installed version that is damaged, and the key record is whole.
    def no_file():
        for f in (lab.owner, *lab.floors.glob('*')):
            f.unlink(missing_ok=True)
    not_migrated = whole.replace(b'space=', b'old_space=')
    for what in ('key', 'version'):
        no_file()
        (lab.app / 'trust').write_bytes(not_migrated.replace(b'floor=8', b'floor=x') if what == 'key' else not_migrated)
        if what == 'version':
            record = (lab.app / 'current').resolve()
            record.chmod(0o644)
            record.write_bytes(record.read_bytes()[:-9])
        lab.cli('remove', '--yes', ID)
        assert 'of another author' in lab.install(b8, '--use-existing-data', ok=False).stderr, what
        assert 'PANPAK-E4003' in lab.install(a1, ok=False).stderr, what
        lab.install(eight)
    # An older Panpak put this app where the data of another author were, and its key record is damaged: the data are of neither for sure.
    mine = lab.owner.read_bytes()
    lab.cli('remove', '--yes', ID)
    lab.owner.unlink()
    lab.install(b8, '--use-existing-data')
    lab.owner.write_bytes(mine)
    # Its key record is whole: the app uses data that were of another one before, so they are not deleted with it.
    before = lab.data.stat().st_ino
    p = lab.cli('remove', '--yes', '--purge-data', ID)
    assert 'not certain' in p.stdout and 'another app with this id' in p.stdout and lab.data.stat().st_ino == before, p.stdout
    if lab.owner.exists():
        lab.owner.unlink()
    lab.install(b8, '--use-existing-data')
    lab.owner.write_bytes(mine)
    (lab.app / 'trust').write_bytes(b'')
    lab.cli('remove', '--yes', ID)
    for pkg in (eight, b8):
        assert 'starts without data' in lab.install(pkg).stdout and lab.trust()['space'] != ID
        lab.cli('remove', '--yes', ID)
        lab.strangers()
    lab.install(eight, '--use-existing-data')
    # A name of the space that is not of this app is never used as the name of a file.
    text = (lab.app / 'trust').read_text()
    (lab.app / 'trust').write_text(re.sub('(?m)^space=.*$', 'space=../outside', text))
    lab.cli('doctor', '--fix', ok=None)
    assert not (lab.owner.parent.parent / 'outside').exists() and not (lab.owner.parent / 'outside').exists()
    (lab.app / 'trust').write_text(text)
    lab.cli('remove', '--yes', ID)
    lab.install(b8)
    assert 'B8 finds' in lab.start().stdout
    lab.cli('remove', '--yes', '--purge-data', ID)
    assert 'PANPAK-E4003' in lab.install(a1, ok=False).stderr, 'the warning outlives the data too'
    lab.cli('allow-unsafe-versions', '--yes', ID)
    lab.install(a1)
    print('  a damaged app and an install that was stopped: the warning holds, can be set aside, and foreign data are not opened PASS')


def first_use(lab, a1):
    lab.cli('remove', '--yes', '--purge-data', ID)
    # What looks like documents stays at a removal: here the first start finds nothing at all.
    shutil.rmtree(lab.data, ignore_errors=True)
    for f in lab.owner.parent.glob('*'):
        f.unlink()
    lab.run(a1)
    assert lab.fields()['key'] and lab.data.exists(), 'the first start of a package file did not say whose the data are'
    lab.install(a1)
    assert 'A1 finds: A1' in lab.start().stdout
    # A copy that runs keeps `data clear` away.
    with open(isolation.app_runtime_dir(lab.env['XDG_RUNTIME_DIR'], ID) / 'lock', 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_SH)
        p = lab.cli('data', 'clear', '--yes', ID, ok=False)
        assert 'PANPAK-E2002' in p.stderr and (lab.data / '.config/labels').exists(), p.stderr
    print('  data of a package file started by itself are found by the install; `data clear` is refused under a copy of the app PASS')


def nothing_runs(lab):
    """The work after a start is detached: it may still write in the folder of the test, which goes away when the test ends."""
    home = b'HOME=' + os.fsencode(lab.env['HOME'])
    for _ in range(300):
        left = []
        for pid in filter(str.isdigit, os.listdir('/proc')):
            try:
                if home in Path(f'/proc/{pid}/environ').read_bytes().split(b'\0'):
                    left.append(Path(f'/proc/{pid}/cmdline').read_bytes())
            except OSError:
                pass
        if not left:
            return
        subprocess.run(['sleep', '0.1'], check=True)
    raise AssertionError(f'still running 30 s after the start: {left}')


def by_a_start(lab):
    """Last: the work after a start goes on beside the test."""
    # The start of the app does it too, beside itself: with the panpak of the store, and when the work after a start is not turned off.
    pub = lab.fields()['key']
    lab.as_before()
    del lab.env['PANPAK_NO_BACKGROUND']
    lab.start()
    lab.env['PANPAK_NO_BACKGROUND'] = '1'
    for _ in range(100):
        if lab.owner.exists() and 'space=' in (lab.app / 'trust').read_text():
            break
        subprocess.run(['sleep', '0.1'], check=True)
    assert lab.fields()['key'] == pub, 'the start did not write it'
    nothing_runs(lab)
    print('  a start writes the file of an app that has none, beside itself PASS')


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-owner-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('owner-rt-')
        lab = Lab(tmp, runtime)
        a1, pub = migration(lab)
        damaged(lab, a1, pub)
        floors(lab, a1)
        broken_states(lab, a1)
        first_use(lab, a1)
        by_a_start(lab)
    print('data owner PASS')


if __name__ == '__main__':
    main()
