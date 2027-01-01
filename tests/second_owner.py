#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Two authors with one app id: each has its own data (PANPAK-FORMAT.md 6.11), with real binaries in an isolated home.

  1. with the app of A installed, the package file of B starts without data, is told so once, and finds its own data the second time; the data of A do not change; a file of A, and one of
     a later key of A, open the data of A; one of a key that A replaced gets its own, and no later key of A gets those;
  2. with A removed and its data kept, B is installed without a question, in a space of its own that its key record names (format 2, which an earlier panpak refuses); then A finds its data;
  3. data of nobody: `install` asks and "no" installs from scratch; with nobody to ask the app starts from scratch, and the question comes back; a package file asks before it starts;
  4. between a converted app and the package of an author, both ways, a person chooses with 1 or 2 and nothing is chosen beforehand;
  5. a file about the data that is damaged, cannot be read or is of a newer panpak: who has its own data goes on, the others do not get any;
  6. `panpak data` lists the spaces; `data clear`, `remove --purge-data` delete only data whose owner is certain, else they say why; `--unknown-owner` asks, also with `--yes`;
  7. `allow-unsafe-versions` with the app removed finds the warnings of every space;
  8. the answers that the screen offers, and the commands that it names, never take the data of the wrong app;
  9. what a person allowed on the desktop to the app that had a name before does not pass to the next owner of the name;
  10. a start that waited for a lock looks again at whose the data are.
"""
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import appimage_head  # noqa: E402
from data_owner import APP, BIN, ID, Lab, nothing_runs  # noqa: E402

T1 = 'starts without data'


class Two(Lab):
    def spaces(self):
        d = self.store / 'userdata/.owners'
        return sorted(p.name for p in d.iterdir()) if d.is_dir() else []

    def tagged(self):
        return [s for s in self.spaces() if s.startswith(ID + '@') and len(s) == len(ID) + 17]

    def fields_of(self, space):
        return dict(l.split('=', 1) for l in (self.store / 'userdata/.owners' / space).read_text().splitlines() if '=' in l)

    def labels(self, space):
        f = self.store / 'userdata' / space / '.config/labels'
        return f.read_text().split() if f.exists() else []

    def trust(self):
        return dict(l.split('=', 1) for l in (self.app / 'trust').read_text().splitlines() if '=' in l)

    def whole(self, space=ID):
        """Every file of a space: where it is on the disk, its times, its rights and its content; and the file of its owner."""
        out = {}
        owner = self.store / 'userdata/.owners' / space
        for base in (self.store / 'userdata' / space, self.tmp / 'cache/panpak' / space, owner):
            for p in [base, *(sorted(base.rglob('*')) if base.is_dir() else [])]:
                if os.path.lexists(p):
                    m = p.lstat()
                    out[str(p)] = (m.st_ino, m.st_mode, m.st_size, m.st_mtime_ns, m.st_ctime_ns, p.read_bytes() if p.is_file() and m.st_mode & 0o400 else b'')
        return out

    def convert(self, label, n):
        src = self.tmp / f'appdir-{label}'
        src.mkdir()
        (src / 'hello').write_text(APP.replace('LABEL', label).replace('PORT', str(self.port)))
        (src / 'hello').chmod(0o755)
        (src / 'owner.desktop').write_text('[Desktop Entry]\nType=Application\nName=Owner\nExec=hello\nIcon=owner\n')
        image = self.tmp / f'{label}.squashfs'
        subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], check=True, capture_output=True)
        appimage_head.wrap(image)
        perms = self.tmp / f'{label}.toml'
        perms.write_text('[permissions]\n')
        first, out = self.tmp / f'{label}-c.panpak', self.tmp / f'{label}.panpak'
        # `convert` unpacks on a disk, never in memory, where the folder of this test may be.
        work = ROOT / 'target/tmp-tests'
        work.mkdir(parents=True, exist_ok=True)
        old, self.env['XDG_CACHE_HOME'] = self.env['XDG_CACHE_HOME'], str(work)
        self.cli('convert', image, '--version', str(n), '--id', ID, '--name', 'Owner', '--stub', BIN / 'panpak-stub', '--secret-file', self.tmp / 'c.key', '--entry', 'hello',
                 '--permissions', perms, '-o', first)
        self.env['XDG_CACHE_HOME'] = old
        self.cli('resign', first, '--secret-file', self.tmp / 'c.key', '--revision', str(n), '-o', out)
        return out

    def owner_file_of(self, pkg):
        """The file of the owner of the first space as it is when the data are of the author of `pkg`."""
        elsewhere = dict(self.env, XDG_DATA_HOME=str(self.tmp / 'elsewhere'), XDG_CACHE_HOME=str(self.tmp / 'elsewhere-cache'))
        subprocess.run([str(pkg)], env=elsewhere, stdin=subprocess.DEVNULL, capture_output=True, timeout=120, check=True)
        return (self.tmp / 'elsewhere/panpak/userdata/.owners' / ID).read_text()

    def scratch(self):
        """Nothing of the app is left."""
        if (self.app / 'current').exists() or (self.app / 'trust').exists():
            self.cli('remove', '--yes', ID)
        nothing_runs(self)
        ud = self.store / 'userdata'
        for d in [*ud.glob(ID + '*'), *(self.tmp / 'cache/panpak').glob(ID + '*'), ud / '.owners', ud / '.floors']:
            if d.is_dir():
                shutil.rmtree(d)
            elif os.path.lexists(d):
                d.unlink()


def own_data(lab, a1, b1):
    lab.scratch()
    lab.install(a1)
    lab.start()
    before = lab.whole()
    assert lab.trust()['format'] == '1' and lab.trust()['space'] == ID and lab.spaces() == [ID]
    p = lab.run(b1)
    assert 'B1 finds: \n' in p.stdout and T1 in p.stderr, p.stdout + p.stderr
    [mine] = lab.tagged()
    assert lab.labels(mine) == ['B1'] and lab.whole() == before, 'the data of A changed'
    p = lab.run(b1)
    assert 'B1 finds: B1' in p.stdout and T1 not in p.stderr and lab.tagged() == [mine], p.stdout + p.stderr
    assert lab.whole() == before
    assert 'A1 finds: A1' in lab.run(a1).stdout and lab.tagged() == [mine], 'a package file of the installed app opens its data'
    assert 'PANPAK-E1004' in lab.install(b1, ok=False).stderr
    print('  1. the file of another author starts without data beside the installed app, and finds its own the second time PASS')


def keys(lab, a1):
    a2 = lab.pack('A2', 'c', 2, extra=['--previous', a1, '--rotate-from-file', lab.tmp / 'a.key', '--recovery', lab.trust()['recovery']])
    p = lab.run(a2)
    assert 'A2 finds: A1 A1' in p.stdout, f'the file with the new key of the author of the installed app opens its data: {p.stdout}{p.stderr}{lab.spaces()}'
    lab.cli('remove', '--yes', ID)
    p = lab.run(a2)
    assert 'A2 finds: A1 A1 A2' in p.stdout and T1 not in p.stderr, p.stdout + p.stderr
    owner = (lab.store / 'userdata/.owners' / ID).read_text()
    old_key, new_key = (next(l for l in lab.cli('inspect', p).stdout.splitlines() if 'ed25519:' in l).split('ed25519:')[1][:64] for p in (a1, a2))
    assert f'\nkey=ed25519:{new_key}\n' in owner and f'\nearlier=ed25519:{old_key}\n' in owner, 'the file of the owner did not follow the author to the new key'
    assert T1 in lab.run(a1).stderr, 'the key that was replaced still opens the data'
    # Installed over the version of the old key: an update like any other, and the person is told.
    lab.scratch()
    lab.install(a1)
    lab.start()
    p = lab.install(a2)
    assert 'A2 finds: A1' in lab.start().stdout and new_key in (lab.app / 'trust').read_text() and old_key not in (lab.app / 'trust').read_text(), p.stdout + p.stderr
    assert 'key' in p.stderr.split('panpak: ', 1)[-1], p.stderr
    # The file with the new key first, then the app with the old one, brought to the new one: two spaces with one key. Every start takes the same, and none is made.
    lab.scratch()
    lab.run(a2)
    lab.install(a1)
    lab.start()
    lab.install(a2)
    lab.start()
    lab.cli('remove', '--yes', ID)
    assert len(lab.spaces()) == 2, lab.spaces()
    # The one that a person chooses at the terminal is the one of every later start.
    for word in ('2', '2', '1'):
        status, out = lab.answer(word, 'install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(a2))
        assert status == 0 and 'more than one set' in out and 'data in use: ' in out, out
        chosen = lab.trust()['space']
        lab.cli('remove', '--yes', ID)
        had = {s: lab.labels(s) for s in lab.spaces()}
        lab.run(a2)
        assert {s: lab.labels(s) for s in lab.spaces()} == {**had, chosen: [*had[chosen], 'A2']}, (word, chosen, had)
    said = lab.run(a2).stderr
    assert 'uses the data in' in said and 'not in use' in lab.cli('data', ID).stdout, said
    found = [lab.run(a2).stdout for _ in range(3)]
    assert len(lab.spaces()) == 2 and [o.count('A2') for o in found] == sorted({o.count('A2') for o in found}), (lab.spaces(), found)
    lab.scratch()
    lab.install(a2)
    lab.start()
    lab.cli('remove', '--yes', ID)
    before = lab.whole()
    p = lab.run(a1)
    assert 'A1 finds: \n' in p.stdout and T1 in p.stderr and lab.whole() == before, p.stdout + p.stderr
    [old] = lab.tagged()
    assert lab.fields_of(old).get('born') == 'replaced', lab.fields_of(old)
    a3 = lab.pack('A3', 'c', 3, extra=['--previous', a2, '--recovery', lab.fields_of(ID)['recovery']])
    assert 'A3 finds: A2' in lab.run(a3).stdout and lab.labels(old) == ['A1'], 'the later key took what was made for the key that it replaced'
    print('  1. the data follow the author to a later key, and never back PASS')


def installed(lab, a1, b1, b2):
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.cli('remove', '--yes', ID)
    before = lab.whole()
    p = lab.install(b1)
    assert T1 in p.stdout and lab.whole() == before, p.stdout + p.stderr
    [mine] = lab.tagged()
    t = lab.trust()
    assert (t['format'], t['space']) == ('2', mine), t
    assert 'choice' not in lab.fields_of(mine), 'the data are of a known author: there is nothing to ask'
    assert 'B1 finds: \n' in lab.start().stdout and lab.labels(mine) == ['B1']
    entry = lab.tmp / 'data/applications'
    tag = mine.split('@')[1]
    assert (entry / f'panpak_{tag}.{ID}.desktop').is_file() and not (entry / f'panpak.{ID}.desktop').exists(), sorted(p.name for p in entry.iterdir())
    lab.install(b2)
    assert 'B2 finds: B1' in lab.start().stdout and lab.trust()['space'] == mine and lab.whole() == before
    assert 'KO   Owner' not in lab.cli('doctor', ok=None).stdout
    lab.cli('remove', '--yes', ID)
    assert not list(entry.glob(f'panpak*{ID}.desktop')) and lab.labels(mine) == ['B1', 'B2'] and lab.whole() == before
    p = lab.install(a1)
    assert T1 not in p.stdout and lab.trust()['space'] == ID and 'A1 finds: A1' in lab.start().stdout, p.stdout
    lab.cli('remove', '--yes', ID)
    lab.install(b2)
    assert lab.trust()['space'] == mine and 'B2 finds: B1 B2' in lab.start().stdout
    print('  2. each author finds its own data after the other one was installed PASS')


def nobody(lab, a1, b1):
    def orphans():
        lab.scratch()
        (lab.data / '.config').mkdir(parents=True)
        (lab.data / '.config/labels').write_text('X\n')
        return lab.whole()
    # Nobody to ask: from scratch, and the question comes back.
    before = orphans()
    p = lab.install(b1)
    [mine] = lab.tagged()
    assert T1 in p.stdout and lab.whole() == before and lab.fields_of(mine)['choice'] == 'pending', p.stdout
    lab.cli('remove', '--yes', ID)
    status, out = lab.answer('n', 'install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(b1))
    assert status == 0 and '[y/N]' in out and lab.trust()['space'] == mine and 'choice' not in lab.fields_of(mine), out
    lab.cli('remove', '--yes', ID)
    p = lab.install(b1)
    assert '[y/N]' not in p.stdout and lab.trust()['space'] == mine
    # "No" at the first install: from scratch, and it is an answer.
    before = orphans()
    status, out = lab.answer('n', 'install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(b1))
    assert status == 0 and lab.whole() == before and lab.tagged() and 'choice' not in lab.fields_of(lab.tagged()[0]), out
    # "Yes", and the option.
    for how in ('y', None):
        orphans()
        if how:
            status, out = lab.answer(how, 'install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(b1))
            assert status == 0, out
        else:
            lab.install(b1, '--use-existing-data')
        assert lab.trust()['space'] == ID and lab.tagged() == [] and 'B1 finds: X' in lab.start().stdout
    # A package file asks before it starts; with nobody to ask it starts without data.
    before = orphans()
    p = lab.run(b1)
    assert T1 in p.stderr and 'B1 finds: \n' in p.stdout and lab.whole() == before
    ours, theirs = os.openpty()
    for word, finds in ((b'\n', 'B1 finds: B1'), (b'1\n', 'B1 finds: X')):
        if word == b'1\n':
            orphans()
        os.write(ours, word)
        p = subprocess.run([str(b1)], env=lab.env, stdin=theirs, stdout=subprocess.PIPE, stderr=theirs, text=True, timeout=120)
        assert finds in p.stdout, (word, p.stdout, os.read(ours, 65536))
    os.close(ours)
    os.close(theirs)
    assert lab.fields_of(ID)['key'] and lab.tagged() == []
    print('  3. data of nobody: a person decides, and with nobody to ask the app starts from scratch PASS')


def kinds(lab, a1):
    c1, c2 = lab.convert('C1', 1), lab.convert('C2', 2)
    ask = ('install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'))
    for first, second, use in ((c1, a1, '1'), (c1, a1, '2'), (a1, c1, '2'), (c1, c2, '1')):
        lab.scratch()
        lab.install(first, '--accept-new-permissions')
        lab.cli('allow', '--yes', ID, ok=None)
        lab.data.joinpath('.config').mkdir(parents=True, exist_ok=True)
        lab.data.joinpath('.config/labels').write_text('OLD\n')
        lab.cli('remove', '--yes', ID)
        before = lab.whole()
        # An empty answer is none: nothing is chosen beforehand.
        status, out = lab.answer(f'\n{use}', *ask, str(second))
        assert status == 0 and out.count('\n> ') + out.count('> >') >= 1 and ('Type 1 or 2.' in out), out
        if use == '1':
            assert lab.trust()['space'] == ID and lab.labels(ID) == ['OLD'], out
        else:
            assert lab.trust()['space'] in lab.tagged() and lab.whole() == before, out
        assert ('that nobody confirms' in out) == (second in (c1, c2)), out
    # With nobody to ask: from scratch, and it is said; also from one conversion to another.
    for second in (a1, c2):
        lab.scratch()
        lab.install(c1)
        (lab.data / '.config').mkdir(parents=True, exist_ok=True)
        (lab.data / '.config/labels').write_text('OLD\n')
        lab.cli('remove', '--yes', ID)
        p = lab.install(second)
        assert T1 in p.stdout and lab.fields_of(lab.trust()['space'])['choice'] == 'pending' and lab.labels(ID) == ['OLD'], p.stdout
    print('  4. between a conversion and the package of an author a person chooses, and nothing is chosen beforehand PASS')


def trouble(lab, a1, b1):
    for what in ('damaged', 'newer', 'no rights'):
        if what == 'no rights' and os.geteuid() == 0:
            continue
        lab.scratch()
        lab.install(a1)
        lab.start()
        lab.run(b1)
        [mine] = lab.tagged()
        good = lab.owner.read_text()
        lab.cli('remove', '--yes', ID)
        lab.owner.write_text({'damaged': good[:50], 'newer': good.replace('format=1', 'format=2')}.get(what, good))
        if what == 'no rights':
            lab.owner.chmod(0)
        # Nothing starts by itself, B neither: what cannot be read may hold a warning. Installed, B has its own data; A cannot be told from a stranger now.
        before = {k: v for k, v in lab.whole().items() if '.owners' not in k}
        for pkg in (a1, b1):
            p = lab.run(pkg, ok=False)
            assert 'PANPAK-E2013' in p.stderr and 'finds' not in p.stdout, (what, p.stdout, p.stderr)
        assert 'PANPAK-E2013' in lab.install(a1, ok=False).stderr
        # Its own data are known, so only a warning is at stake: the one question.
        assert 'PANPAK-E2013' in lab.install(b1, ok=False).stderr
        status, out = lab.answer('y', 'install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(b1))
        assert status == 0 and out.count('[y/N]') == 1 and 'from scratch' not in out, out
        assert 'B1 finds: B1' in lab.start().stdout, what
        lab.cli('remove', '--yes', ID)
        assert {k: v for k, v in lab.whole().items() if '.owners' not in k} == before, what
        lab.owner.chmod(0o600)
    # The key record of an app in a space of its own is damaged, or gone: the data of the first owner are not opened in its place, nor deleted.
    for gone in (True, False):
        no_record(lab, a1, b1, gone)
    print('  5. a file that is damaged, newer or not readable never gives data to somebody else PASS')


def no_record(lab, a1, b1, gone):
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.cli('remove', '--yes', ID)
    lab.install(b1)
    lab.start()
    [mine] = lab.tagged()
    before = lab.whole()
    whole = (lab.app / 'trust').read_text()
    # One line is lost, the one that names the data: not the first ones in its place.
    (lab.app / 'trust').write_text(''.join(l + '\n' for l in whole.splitlines() if not l.startswith('space=')))
    assert 'PANPAK-E1004' in lab.start(ok=False).stderr and lab.whole() == before
    (lab.app / 'trust').write_text('root=')
    if gone:
        (lab.app / 'trust').unlink()
    assert 'PANPAK-E1004' in lab.start(ok=False).stderr
    # What the first owner has besides its data, which a removal takes away from an app.
    mark, lock = lab.store / 'userdata' / f'{ID}.in-use', lab.data / '.config/SingletonLock'
    mark.write_text('')
    lock.symlink_to('host-1')
    before = lab.whole()
    entries = lab.tmp / 'data/applications'
    assert list(entries.glob(f'panpak_*.{ID}.desktop'))
    p = lab.cli('remove', '--yes', '--purge-data', ID)
    assert mark.exists() and os.path.lexists(lock) and not list(entries.glob(f'panpak*{ID}.desktop')), 'the removal of B took something of A, or left its own entry'
    assert 'not certain' in p.stdout and lab.whole() == before and lab.labels(mine) == ['B1'] and not lab.app.exists(), p.stdout + p.stderr
    mark.unlink()


def deletions(lab, a1, b1):
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.run(b1)
    [mine] = lab.tagged()
    out = lab.cli('data', ID).stdout
    assert ID + ' (' in out and mine + ' (' in out and out.count('used by the installed app') == 1, out
    before = lab.whole()
    lab.cli('data', 'clear', '--yes', '--space', mine, ID)
    assert lab.whole() == before and lab.spaces() == [ID] and not (lab.store / 'userdata' / mine).exists()
    lab.run(b1)
    [mine] = lab.tagged()
    lab.cli('remove', '--yes', ID)
    # The data are as they were; the file of their owner has the name of the app too, and nothing else.
    note, kept = str(lab.store / 'userdata/.owners' / ID), lab.whole()
    (was, now) = (w.pop(note)[-1].splitlines() for w in (before, kept))
    assert kept == before and [l for l in now if l not in was and not l.startswith(b'check=')] == [b'name=Owner'], (was, now)
    assert [l for l in was if l not in now and not l.startswith(b'check=')] == [], (was, now)
    before = lab.whole()
    p = lab.cli('data', 'clear', '--yes', ID, ok=False)
    assert 'more than one place' in p.stderr and mine in p.stderr and lab.whole() == before
    lab.cli('data', 'clear', '--yes', '--space', ID, ID)
    assert not lab.data.exists() and lab.labels(mine) == ['B1'] and lab.spaces() == [mine]
    # Nobody knows whose they are: why, and only a person who was told deletes them.
    for what in ('missing', 'damaged', 'newer', *(['no rights'] if os.geteuid() else [])):
        lab.scratch()
        lab.install(a1)
        lab.start()
        lab.cli('remove', '--yes', ID)
        good = lab.owner.read_text()
        if what == 'missing':
            lab.owner.unlink()
        else:
            lab.owner.write_text({'damaged': good[:50], 'newer': good.replace('format=1', 'format=2')}.get(what, good))
        if what == 'no rights':
            lab.owner.chmod(0)
        p = lab.cli('remove', '--yes', '--purge-data', ID, ok=False)
        assert 'PANPAK-E2013' in p.stderr and 'its data was not deleted' in p.stderr and lab.labels(ID) == ['A1'], (what, p.stdout, p.stderr)
        p = lab.cli('data', 'clear', '--yes', ID, ok=False)
        assert 'PANPAK-E2013' in p.stderr and '--unknown-owner' in p.stderr and lab.labels(ID) == ['A1'], (what, p.stderr)
        p = lab.cli('data', 'clear', '--yes', '--unknown-owner', ID, ok=False)
        assert lab.labels(ID) == ['A1'], f'{what}: --yes answered for data of nobody'
        assert lab.answer('n', 'data', 'clear', '--unknown-owner', ID)[0] != 0 and lab.labels(ID) == ['A1']
        status, out = lab.answer('y', 'data', 'clear', '--unknown-owner', ID)
        assert status == 0 and not lab.data.exists(), out
        assert lab.owner.exists() == (what in ('newer', 'no rights')) == ('stays, because' in out), 'a file that can be read another time stays, and it is said'
        if lab.owner.exists():
            lab.owner.chmod(0o600)
    # A damaged file of the installed app is made again from it: its data are certain.
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.owner.write_text('damaged')
    lab.cli('remove', '--yes', '--purge-data', ID)
    assert not lab.data.exists() and lab.labels(ID) == []
    print('  6. only data whose owner is certain are deleted, unless a person who was told so says yes PASS')


def warnings(lab, a1, b1):
    a5 = lab.pack('A5', 'a', 5, floor=5, extra=['--previous', a1])
    b5 = lab.pack('B5', 'b', 5, floor=5, extra=['--previous', b1])
    lab.scratch()
    lab.install(a5)
    lab.start()
    lab.cli('remove', '--yes', ID)
    lab.install(b5)
    lab.start()
    lab.cli('remove', '--yes', ID)
    for old in (a1, b1):
        assert 'PANPAK-E4003' in lab.install(old, ok=False).stderr
        assert 'network closed' in lab.run(old).stdout
    out = lab.cli('allow-unsafe-versions', '--yes', ID).stdout
    assert 'More than one author' in out, out
    for old in (a1, b1):
        assert 'network open' in lab.run(old).stdout
    print('  7. the warnings of every author of the id hold, and are set aside together after they were named PASS')


def screen(lab, a1, b1):
    """What a person reads on the screen, followed to the letter, never takes the data of the wrong app."""
    ask = ('install', '--trust-first-key', '--offline', '--runtime', str(BIN / 'panpak-stub'), str(b1))
    # Two sets of data of nobody: 0 is an answer too.
    other = ID + '@00000000000000aa'
    for word in ('0', '2'):
        lab.scratch()
        for space, label in ((ID, 'X'), (other, 'Y')):
            d = lab.store / 'userdata' / space / '.config'
            d.mkdir(parents=True)
            (d / 'labels').write_text(label + '\n')
        assert 'more than one place' in lab.install(b1, '--use-existing-data', ok=False).stderr
        status, out = lab.answer(word, *ask)
        assert status == 0 and '0. Start from scratch' in out, out
        want = lab.trust()['space']
        assert (want == other) if word == '2' else (want not in (ID, other)), (word, want)
        assert lab.labels(ID) == ['X'] and (T1 not in out), out
        lab.cli('remove', '--yes', ID)
        shutil.rmtree(lab.store / 'userdata' / other)
    # Both apps were removed: a removal with the data says that it does not know which.
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.cli('remove', '--yes', ID)
    lab.install(b1)
    lab.start()
    p = lab.cli('remove', '--yes', ID)
    [mine] = lab.tagged()
    assert f'panpak data clear --space {mine} {ID}' in p.stdout, p.stdout
    before = lab.whole()
    p = lab.cli('remove', '--yes', '--purge-data', ID, ok=False)
    assert 'more than one place' in p.stderr and lab.whole() == before and lab.labels(mine) == ['B1'], p.stderr
    lab.cli('data', 'clear', '--yes', '--space', mine, ID)
    assert lab.whole() == before and not (lab.store / 'userdata' / mine).exists()
    # An installed app that does not say yet whose its data are (of an earlier panpak): they are its own, and nobody else is asked about them.
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.as_before()
    before = {k: v for k, v in lab.whole().items() if '.owners' not in k}
    ours, theirs = os.openpty()
    os.write(ours, b'1\n')
    p = subprocess.run([str(b1)], env=lab.env, stdin=theirs, stdout=subprocess.PIPE, stderr=theirs, text=True, timeout=120)
    os.close(ours)
    os.close(theirs)
    assert 'B1 finds: \n' in p.stdout and {k: v for k, v in lab.whole().items() if '.owners' not in k} == before, p.stdout
    print('  8. the answers and the commands on the screen never take the data of the wrong app PASS')


def desktop(lab, a1, b1):
    """What the portals keep for a name on the desktop does not pass to the next owner of the name."""
    db = lab.tmp / 'data/flatpak/db'
    db.mkdir(parents=True)
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.cli('remove', '--yes', '--purge-data', ID)
    # No session bus here, so what is there cannot be taken away: the name is not given again, and data are not given either.
    (db / 'devices').write_bytes(b'\x01camera\0ypanpak.' + ID.encode() + b'\0yes\0')
    p = lab.run(b1)
    assert 'B1 finds: \n' in p.stdout and lab.spaces() == lab.tagged() != [], lab.spaces()
    lab.scratch()
    (lab.data / '.config').mkdir(parents=True)
    (lab.data / '.config/labels').write_text('X\n')
    p = lab.install(b1, '--use-existing-data', ok=False)
    assert 'PANPAK-E2013' in p.stderr and 'could not take back the permissions' in p.stderr and lab.labels(ID) == ['X'] and lab.spaces() == [], p.stderr
    # A longer name is not this one.
    (db / 'devices').write_bytes(b'\x01camera\0panpak.' + ID.encode() + b'2\0')
    lab.scratch()
    lab.run(b1)
    assert lab.spaces() == [ID], lab.spaces()
    shutil.rmtree(db)
    print('  9. what was allowed on the desktop to the app before does not pass to the next one PASS')


def waits_for(p, path):
    """Whether the start `p` came to the lock file `path`: a process other than this one has it open."""
    want = os.stat(path)
    for _ in range(600):
        for fd in Path('/proc').glob('[0-9]*/fd/*'):
            if int(fd.parts[2]) == os.getpid():
                continue
            try:
                st = fd.stat()
            except OSError:
                continue
            if (st.st_dev, st.st_ino) == (want.st_dev, want.st_ino):
                return p.poll() is None
        if p.poll() is not None:
            return False
        time.sleep(0.05)
    return False


def stopped(lab, a1, b1):
    """An install that was stopped after its key was pinned, with the data of another owner there: the app can be removed, and only its own data go."""
    for purge in ([], ['--purge-data']):
        lab.scratch()
        lab.install(a1)
        lab.start()
        lab.cli('remove', '--yes', ID)
        lab.install(b1)
        lab.start()
        [mine] = lab.tagged()
        (lab.app / 'current').unlink()
        before = lab.whole()
        assert 'PANPAK-E1004' in lab.install(a1, ok=False).stderr
        lab.cli('remove', '--yes', *purge, ID)
        assert not lab.app.exists() and lab.whole() == before, 'the removal of B took something of A'
        assert lab.labels(mine) == ([] if purge else ['B1'])
        lab.install(a1)
        assert 'A1 finds: A1' in lab.start().stdout
    # The same stop with an earlier panpak, which named no data: those that are there are of nobody, and stay.
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.as_before()
    (lab.app / 'current').unlink()
    p = lab.cli('remove', '--yes', '--purge-data', ID)
    assert not lab.app.exists() and 'not certain' in p.stdout and lab.labels(ID) == ['A1'], p.stdout
    # Something of an app is left, and nothing says which data were its own: it goes, and no data are named that are not there.
    lab.scratch()
    lab.run(a1)
    lab.run(b1)
    before = lab.whole()
    lab.app.mkdir(parents=True)
    p = lab.cli('remove', '--yes', ID)
    assert not lab.app.exists() and f'`panpak data {ID}` lists it' in p.stdout and '@' not in p.stdout and lab.whole() == before, p.stdout
    # Of nobody that is installed, with nothing of an app left: it says so, and touches nothing.
    lab.scratch()
    lab.run(a1)
    lab.run(b1)
    before = lab.whole()
    listed = json.loads(lab.cli('list', '--json').stdout)['data']['apps']
    assert [(a['id'], a['status']) for a in listed] == [(ID, 'data-only')], listed
    for purge in ([], ['--purge-data']):
        p = lab.cli('remove', '--yes', *purge, ID, ok=False)
        assert 'PANPAK-E2004' in p.stderr and 'more than one place' in p.stderr and lab.whole() == before, p.stderr
    print('  11. an install that was stopped can be removed, and only its own data go PASS')


def beside(lab, a1, b1):
    """The package file of B by itself while A is installed: a run that was killed, and the locks it left, are looked after in the space of B only (B16)."""
    lab.scratch()
    lab.install(a1)
    lab.start()
    lab.run(b1)
    [mine] = lab.tagged()
    home = lab.store / 'userdata'
    for space in (ID, mine):
        (home / f'{space}.in-use').write_text('')
        (home / space / '.config/SingletonLock').symlink_to('host-1')
    before = lab.whole()
    lab.run(b1)
    assert not os.path.lexists(home / mine / '.config/SingletonLock') and not (home / f'{mine}.in-use').exists(), 'the start of B did not look after what its own run left'
    assert (home / f'{ID}.in-use').exists() and lab.whole() == before, 'the start of B took something of A'
    (home / mine / '.config/SingletonLock').symlink_to('host-1')
    lab.cli('data', 'unlock', '--space', mine, ID)
    assert not os.path.lexists(home / mine / '.config/SingletonLock') and lab.whole() == before
    (home / f'{ID}.in-use').unlink()
    print('  12. a start and `data unlock` for the file of one author leave the app of the other one as it is PASS')


def races(lab, a1, b1):
    """A start that waited for the lock of the copies looks again at whose the data are."""
    of_b = lab.owner_file_of(b1)
    for what in ('deleted', 'given'):
        lab.scratch()
        lab.run(a1)
        nothing_runs(lab)
        with open(isolation.app_runtime_dir(lab.env['XDG_RUNTIME_DIR'], ID) / 'lock', 'a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            p = subprocess.Popen([str(a1)], env=lab.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            assert waits_for(p, lock.name), 'the start did not wait for the lock: the case proves nothing'
            if what == 'deleted':
                shutil.rmtree(lab.data)
                lab.owner.unlink()
            else:
                here = lab.fields()['key']
                lab.owner.write_text(of_b)
                assert lab.fields()['key'] != here
        out, err = p.communicate(timeout=60)
        assert p.returncode != 0 and 'PANPAK-E2012' in err and 'finds' not in out, (what, out, err)
    print('  10. a start that waited while its data went to another app, or were deleted, does not open them PASS')


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-second-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        lab = Two(tmp, isolation.runtime_dir('second-rt-'))
        a1, b1 = lab.pack('A1', 'a', 1), lab.pack('B1', 'b', 1)
        b2 = lab.pack('B2', 'b', 2, extra=['--previous', b1])
        own_data(lab, a1, b1)
        keys(lab, a1)
        installed(lab, a1, b1, b2)
        nobody(lab, a1, b1)
        kinds(lab, a1)
        trouble(lab, a1, b1)
        deletions(lab, a1, b1)
        warnings(lab, a1, b1)
        screen(lab, a1, b1)
        desktop(lab, a1, b1)
        races(lab, a1, b1)
        stopped(lab, a1, b1)
        beside(lab, a1, b1)
        nothing_runs(lab)
    print('second owner PASS')


if __name__ == '__main__':
    main()
