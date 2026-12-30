#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak install` of a package over an installed app is an update (PANPAK-FORMAT.md 6.6): the version before stays in `previous`, so that `panpak rollback`
can go back to it, and while a copy of the app runs the installed version stays: the new one enters at the next start with no copy open. Real binaries (build the release first), an isolated home and store, a small app of ours.

Usage: python3 tests/install_over.py
"""
import ctypes
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN, PUBLIC  # noqa: E402
from view import libxcb_reads_path  # noqa: E402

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

    def pack(self, version, revision, permissions='', body='exit 0', name=None, url='', floor=0, xcb=None):
        """The app says its version, then runs `body`. `name`: of the file, when two packages have one version. `xcb`: the bytes of a copy of libxcb."""
        name = name or version
        tree = self.tmp / f'tree-{name}'
        tree.mkdir()
        (tree / 'app').write_text(f'#!/bin/sh\necho "{version} starts"\n{body}\necho "{version} ends"\n')
        (tree / 'app').chmod(0o755)
        if xcb is not None:
            (tree / 'libxcb.so.1').write_bytes(xcb)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Over"\nversion = "{version}"\nentry = "app"\n[release]\nrevision = {revision}\n' + (f'floor = {floor}\n' if floor else '') +
                                          f'{permissions}[update]\nkey = "ed25519:{PUBLIC}"\n{url}')
        out = self.tmp / f'{name}.panpak'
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

    def start_in_background(self):
        return subprocess.Popen([str(self.tmp / '.local/bin' / ID)], env=self.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)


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


WAITS = 'touch "$XDG_DATA_HOME/open"\nn=0; while [ ! -e "$XDG_DATA_HOME/close" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done'
NET = '[permissions]\nnetwork = true\n'


class Open:
    """A copy of the app that runs until `close`."""

    def __init__(self, lab):
        for old in (lab.tmp / 'data/panpak/userdata').rglob('open'):
            old.unlink()
        self.p = lab.start_in_background()
        for _ in range(150):
            found = list((lab.tmp / 'data/panpak/userdata').rglob('open'))
            if found:
                found[0].unlink()
                self.home = found[0].parent
                return
            time.sleep(0.1)
        self.p.kill()
        raise AssertionError('the app did not open: ' + self.p.communicate()[0])

    def close(self):
        (self.home / 'close').touch()
        out = self.p.communicate(timeout=60)[0]
        (self.home / 'close').unlink()
        return out


def the_same_version_with_another_manifest(lab, port, serve):
    """The same version and files published again with more permissions: another record. It never takes the place of the installed one in silence, from a file or an address."""
    url = f'url = "http://127.0.0.1:{port}/remote.panpak"\n'
    first = lab.pack('5.0', 5, body=WAITS, name='first', url=url)
    again = lab.pack('5.0', 6, NET, body=WAITS, name='again', url=url)
    lab.install(first)
    record = (lab.appdir / 'current').resolve()
    before = record.read_bytes()
    (serve / 'remote.panpak').write_bytes(again.read_bytes())
    app = Open(lab)
    # The daily job downloads it: it waits for the person, and the installed record is as it was.
    lab.panpak('update', '--stage', '--allow-insecure-http', '--timeout', '5', ID)
    assert (lab.appdir / 'current').resolve() == record and record.read_bytes() == before, 'the installed record changed'
    assert (lab.appdir / 'pending').resolve() != record
    # From a file, with a yes: it waits for the open copy.
    lab.install(again, '--accept-new-permissions')
    assert (lab.appdir / 'current').resolve() == record and record.read_bytes() == before
    app.close()
    app = Open(lab)
    now = (lab.appdir / 'current').resolve()
    assert now != record and b'revision = 6' in now.read_bytes() and record.read_bytes() == before, now
    app.close()
    lab.panpak('verify', ID)
    # Without a yes no start applies it.
    lab.panpak('remove', '--yes', ID)
    lab.install(first)
    lab.panpak('update', '--stage', '--allow-insecure-http', '--timeout', '5', ID)
    Open(lab).close()
    assert (lab.appdir / 'current').resolve() == record and record.read_bytes() == before, 'new permissions came in without a question'
    # `update` said yes to with a copy open: the next start applies it, and asks nothing.
    app = Open(lab)
    p = lab.panpak('update', '--accept-new-permissions', '--allow-insecure-http', '--timeout', '5', ID)
    assert 'not applied yet: a copy of the app is running' in p.stdout, p.stdout
    # The yes is there: nobody says that it waits for an answer.
    p = lab.panpak('update', '--all', '--allow-insecure-http', '--timeout', '5')
    assert 'it needs your yes' not in p.stdout and 'is ready; it starts the next time' in p.stdout, p.stdout
    p = lab.panpak('update', '--stage', '--allow-insecure-http', '--timeout', '5', ID)
    assert 'it needs your yes' not in p.stdout, p.stdout
    app.close()
    Open(lab).close()
    assert b'revision = 6' in (lab.appdir / 'current').resolve().read_bytes()
    lab.panpak('remove', '--yes', ID)
    print('the same version with another manifest is another record, and asks PASS')


def landlock_abi():
    """The version of Landlock of the kernel (landlock_create_ruleset with LANDLOCK_CREATE_RULESET_VERSION); -1 without it."""
    return ctypes.CDLL(None).syscall(444, None, 0, 1)


def an_x11_library_that_opens_the_session(lab, port, serve):
    """No permission is new, but the copy of libxcb of the new version leaves the abstract sockets open (PANPAK-FORMAT.md 3.3): it is asked, from a file and from an address."""
    url = f'url = "http://127.0.0.1:{port}/remote.panpak"\n'
    x11 = '[permissions]\nnetwork = true\nx11 = true\n'
    good = lab.pack('9.0', 90, x11, url=url, xcb=b'\0unix:\0')
    old = lab.pack('9.1', 91, x11, url=url, xcb=b'an old copy')
    fine = lab.pack('9.2', 92, x11, url=url, xcb=b'another \0unix:\0')
    said = 'Reach some services of your session too.'
    lab.install(good)
    if not libxcb_reads_path() or landlock_abi() < 6:
        # The abstract sockets are open for every X11 app on this system: the new version can do nothing more.
        lab.install(old)
        assert lab.names('current') == '9.1'
        print('an X11 library of before: the sockets are open for every app here, so nobody is asked PASS')
        lab.panpak('remove', '--yes', ID)
        return
    p = lab.install(old, ok=False)
    assert said in p.stdout and 'PANPAK-E5004' in p.stderr and lab.names('current') == '9.0', p.stdout + p.stderr
    assert not (lab.appdir / 'pending').is_symlink(), 'a refused version was staged'
    (serve / 'remote.panpak').write_bytes(old.read_bytes())
    net = ('--allow-insecure-http', '--timeout', '5')
    p = lab.panpak('update', '--yes', *net, ID, ok=False)
    assert said in p.stdout and lab.names('current') == '9.0' and not (lab.appdir / 'pending').is_symlink(), p.stdout + p.stderr
    # The same for an app that gets X11 only in a session without Wayland, whatever this session is.
    lab.panpak('remove', '--yes', ID)
    fallback = x11.replace('true\n', '"fallback"\n').replace('network = "fallback"', 'network = true')
    lab.install(lab.pack('8.5', 85, fallback, url=url, xcb=b'\0unix:\0'))
    p = lab.install(lab.pack('8.6', 86, fallback, url=url, xcb=b'an old copy'), ok=False)
    assert said in p.stdout and 'PANPAK-E5004' in p.stderr and lab.names('current') == '8.5', p.stdout + p.stderr
    lab.panpak('remove', '--yes', ID)
    lab.install(good)
    # The daily job prepares it, and no start applies it; then the question says why.
    lab.panpak('update', '--stage', *net, ID)
    lab.start()
    state = (lab.appdir / 'pending-state').read_text()
    assert lab.names('current') == '9.0' and 'needs_accept=1' in state, state
    # A stop between the state and the link, or a panpak that did not know this question, leaves a state that says no.
    (lab.appdir / 'pending-state').write_text(state.replace('needs_accept=1', 'needs_accept=0'))
    lab.start()
    assert lab.names('current') == '9.0' and lab.names('pending') == '9.1', 'it came in without a question'
    p = lab.panpak('update', '--yes', *net, ID, ok=False)
    assert said in p.stdout and lab.names('current') == '9.0', p.stdout + p.stderr
    p = lab.panpak('update', '--accept-new-permissions', *net, ID)
    assert said in p.stdout and lab.names('current') == '9.1', p.stdout + p.stderr
    # From open to closed, and with nothing changed, nobody is asked.
    lab.install(fine)
    assert lab.names('current') == '9.2'
    # Staged over a version that has the sockets open too, it asks nothing; after going back to one that has them closed, it does.
    lab.panpak('remove', '--yes', ID)
    lab.install(good)
    lab.install(old, '--accept-new-permissions')
    (serve / 'remote.panpak').write_bytes(lab.pack('9.3', 93, x11, url=url, xcb=b'an old copy too').read_bytes())
    lab.panpak('update', '--stage', *net, ID)
    lab.panpak('rollback', ID)
    lab.start()
    assert (lab.names('current'), lab.names('pending')) == ('9.0', '9.3'), 'it came in without a question after a rollback'
    print('an X11 library that opens the services of the session is asked about PASS')
    lab.panpak('remove', '--yes', ID)


def options_and_repairs(lab):
    # An option is a choice of now: with a copy open the package is refused and nothing waits.
    r1, r2 = lab.pack('7.1', 71), lab.pack('7.2', 72, body=WAITS)
    lab.install(r2)
    app = Open(lab)
    p = lab.install(r1, '--allow-downgrade', ok=False)
    assert 'PANPAK-E2002' in p.stderr and lab.names('pending') is None and lab.names('current') == '7.2', p.stdout + p.stderr
    app.close()
    lab.install(r1, '--allow-downgrade')
    assert (lab.names('current'), lab.names('previous')) == ('7.1', '7.2')
    # A damaged record of the installed version: installing another version repairs the app.
    record = (lab.appdir / 'current').resolve()
    record.chmod(0o644)
    record.write_bytes(record.read_bytes()[:-9])
    assert lab.start().returncode != 0
    r3 = lab.pack('7.3', 73)
    lab.install(r3)
    assert lab.names('current') == '7.3' and '7.3 starts' in lab.start().stdout
    # The same package repairs too, and again after a collection; one that asks for permissions asks for all of them, because nobody knows what the damaged one had.
    record = (lab.appdir / 'current').resolve()
    record.chmod(0o644)
    record.write_bytes(record.read_bytes()[:-9])
    for _ in range(2):
        lab.install(r3)
        lab.panpak('gc')
        assert '7.3 starts' in lab.start().stdout
    lab.install(lab.pack('7.4', 74, NET), '--accept-new-permissions')
    record = (lab.appdir / 'current').resolve()
    record.chmod(0o644)
    record.write_bytes(record.read_bytes()[:-9])
    r5 = lab.pack('7.5', 75, NET)
    p = lab.install(r5, ok=False)
    assert 'PANPAK-E5004' in p.stderr and 'The installed version is damaged' in p.stdout and 'nothing is installed' in p.stdout, p.stdout + p.stderr
    lab.install(r5, '--accept-new-permissions')
    # A repair keeps the floor of the author, and waits for no copy: it is refused while one runs.
    lab.panpak('remove', '--yes', ID)
    lab.install(lab.pack('8.0', 80, body=WAITS, floor=80))
    app = Open(lab)
    record = (lab.appdir / 'current').resolve()
    record.chmod(0o644)
    record.write_bytes(record.read_bytes()[:-9])
    assert 'PANPAK-E4003' in lab.install(r3, ok=False).stderr
    r81 = lab.pack('8.1', 81)
    assert 'PANPAK-E2002' in lab.install(r81, ok=False).stderr
    app.close()
    lab.install(r81)
    assert '8.1 starts' in lab.start().stdout
    p = lab.panpak('update', '--stage', '--allow-downgrade', ID, ok=False)
    assert 'PANPAK-E5001' in p.stderr, p.stderr
    lab.panpak('remove', '--yes', ID)
    # The warning of the author holds after the removal, until the person sets it aside.
    assert 'PANPAK-E4003' in lab.install(r3, ok=False).stderr
    lab.panpak('allow-unsafe-versions', '--yes', ID)
    print('an option with a copy open is refused; a damaged app is repaired by a newer version PASS')


def an_open_app_keeps_its_version(lab):
    r1 = lab.pack('1.1', 1, body=WAITS)
    r2 = lab.pack('2.1', 2)
    more = lab.pack('3.1', 3, NET)
    lab.install(r1)
    app = Open(lab)
    p = lab.install(r2)
    assert 'is staged and not applied yet: a copy of the app is running' in p.stdout and '\ninstalled: ' not in p.stdout, p.stdout
    assert (lab.names('current'), lab.names('pending'), lab.names('previous')) == ('1.1', '2.1', None), 'the version changed under a copy that runs'
    # New permissions are asked before anything is staged, and `--yes` does not answer.
    p = lab.install(more, ok=False)
    assert 'PANPAK-E5004' in p.stderr and lab.names('pending') == '2.1', p.stdout + p.stderr
    # A second copy started now is of the same version: two versions never run together.
    second = lab.start_in_background()
    for _ in range(300):
        if (app.home / 'open').exists():
            break
        time.sleep(0.1)
    (app.home / 'close').touch()
    assert '1.1 starts' in second.communicate(timeout=60)[0]
    assert '1.1 ends' in app.close()
    out = lab.start()
    assert '2.1 starts' in out.stdout, out.stdout + out.stderr
    assert (lab.names('current'), lab.names('pending'), lab.names('previous')) == ('2.1', None, '1.1')
    print('install over an open app waits for the next start PASS')

    # The yes to new permissions, said while a copy runs, is kept: the next start does not ask again.
    lab.panpak('rollback', ID)
    app = Open(lab)
    p = lab.install(more, '--accept-new-permissions')
    assert 'not applied yet' in p.stdout and lab.names('pending') == '3.1', p.stdout
    # A rollback is a choice of now: with a copy open it is refused, and nothing moves.
    links = {n: os.readlink(lab.appdir / n) for n in ('current', 'pending', 'previous')}
    p = lab.panpak('rollback', ID, ok=False)
    assert 'PANPAK-E2002' in p.stderr and 'cannot go back to version 2.1 while it is open' in p.stderr, p.stderr
    assert links == {n: os.readlink(lab.appdir / n) for n in links}, 'a refused rollback moved a link'
    app.close()
    out = lab.start()
    assert '3.1 starts' in out.stdout and lab.names('current') == '3.1', out.stdout + out.stderr
    print('the yes to the new permissions is kept for that version PASS')

    # After a rollback the new version may ask for more than what was accepted: the yes does not count any more.
    lab.panpak('remove', '--yes', ID)
    lab.install(r1)
    lab.install(r2)
    lab.panpak('rollback', ID)
    app = Open(lab)
    lab.install(more, '--accept-new-permissions')
    app.close()
    lab.panpak('rollback', ID)
    out = lab.start()
    assert '2.1 starts' in out.stdout and lab.names('pending') == '3.1', out.stdout + out.stderr
    print('a rollback takes the yes back PASS')
    lab.panpak('remove', '--yes', ID)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-over-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('over-rt-')
        lab = Lab(tmp, runtime)
        lab.panpak('install-runtime', BIN / 'panpak-stub', '--allow-unsigned')
        the_version_before_is_kept(lab)
        an_open_app_keeps_its_version(lab)
        options_and_repairs(lab)
        serve = tmp / 'serve'
        serve.mkdir()
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            port = s.getsockname()[1]
        server = subprocess.Popen([sys.executable, ROOT / 'tests/range_server.py', serve, str(port), 'normal'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.4)
            the_same_version_with_another_manifest(lab, port, serve)
            an_x11_library_that_opens_the_session(lab, port, serve)
        finally:
            server.kill()
            server.wait()


if __name__ == '__main__':
    main()
