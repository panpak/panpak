#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Kept versions (PANPAK-FORMAT.md 6.10) with real binaries: three good starts make a version the one that is known to work; two failed starts in a row of the next
version ask the person (a stand-in `zenity` answers yes), and `rollback` goes back to the version that worked; `gc` keeps what it must.

Usage: python3 tests/kept_versions.py   (debug musl binaries built first; an isolated HOME and store; PANPAK_QUICK_SECS makes a good start 0.3 s, not 20 s)
"""
import json
import fcntl
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import PUBLIC  # noqa: E402

# The debug build with the fake programs of the tests (tests/fake_programs.py): `PANPAK_TEST_TOOLS_DIR` puts the stand-in window tool in
# place of the real one, so no real window is ever shown.
BIN = ROOT / 'target/x86_64-unknown-linux-musl/debug'
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
fake_programs.require(BIN)

ID = 'org.example.kept'


def po_text(msgid):
    """The translation of `msgid` in po/it.po (one-line entries)."""
    lines = (ROOT / 'po' / 'it.po').read_text().splitlines()
    i = lines.index('msgid ' + json.dumps(msgid, ensure_ascii=False))
    return json.loads(lines[i + 1].removeprefix('msgstr '))


def run(args, env, ok=True, timeout=60):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok:
        assert p.returncode == 0, f'{[str(x) for x in args][:3]} ended with status {p.returncode}\n{p.stdout}{p.stderr}'
    return p


def main():
    base = ROOT / 'target' / 'tmp-tests'
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='panpak-kept-', dir=base) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        home = tmp / 'home'
        home.mkdir()
        runtime = tmp / 'run'
        runtime.mkdir(mode=0o700)
        fake = tmp / 'fakebin'
        fake_programs.folder(fake)
        # The window: a stand-in for zenity that presses the last button, the yes, and leaves a trace of what it was asked.
        (fake / 'zenity').write_text(f'#!/bin/sh\nprintf "%s\\n" "$@" > {tmp}/asked.txt\n' + 'for a in "$@"; do case "$a" in --extra-button=*) l="${a#*=}";; esac; done\necho "$l"\nexit 1\n')
        (fake / 'zenity').chmod(0o755)
        env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(home / '.local/share'), XDG_CACHE_HOME=str(home / '.cache'), XDG_CONFIG_HOME=str(home / '.config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_QUICK_SECS='0.3', PANPAK_NO_BACKGROUND='1', PANPAK_TEST_TOOLS_DIR=str(fake))
        env.pop('WAYLAND_DISPLAY', None)
        env['DISPLAY'] = 'away:0'   # a display of another host is taken as one that can be reached: a window can be asked for
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        tree = tmp / 'tree'
        tree.mkdir()
        previous = None

        def release(version, body):
            nonlocal previous
            (tree / 'hello').write_text('#!/bin/sh\n' + body)
            (tree / 'hello').chmod(0o755)
            (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Kept App"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{PUBLIC}"\n')
            out = tmp / f'{version}.panpak'
            cmd = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out]
            if previous:
                cmd += ['--previous', previous]
            run(cmd, env)
            previous = out
            return out

        v1 = release('1.0', 'sleep 0.6\nexit 0\n')
        v2 = release('2.0', 'exit 3\n')
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', v1], env)
        store = home / '.local/share/panpak'
        appdir = store / 'apps' / ID
        start = [store / 'bin/panpak-stub', 'run', appdir / 'current']

        def starts(n):
            for _ in range(n):
                run(start, env, ok=False)

        def question_under_a_copy():
            """Two failed starts, the second one while a copy of the app is open (its lock is held here): the question comes, and is answered."""
            starts(1)
            lock = open(next(runtime.rglob('lock')))
            fcntl.flock(lock, fcntl.LOCK_SH)
            starts(1)
            for _ in range(100):
                if (tmp / 'asked.txt').exists():
                    return lock
                time.sleep(0.1)
            raise AssertionError('no question')

        starts(2)
        assert not (appdir / 'last_good').exists(), 'two good starts do not prove a version'
        starts(1)
        assert (appdir / 'last_good').is_symlink(), 'three good starts do'
        good = os.readlink(appdir / 'last_good')
        # The new version fails to start twice in a row: the person is asked, and the answer (yes) goes back. First with a copy of the app open (its lock is held here):
        # nothing moves while it is open, and the answer that was given is enough when it closes soon after.
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', BIN / 'panpak-stub', v2], env)
        assert os.readlink(appdir / 'current') != good
        # Short of space, the collection drops the last good version, but not while `previous` keeps its record: the link stays, and the question below needs it.
        # (`install` over an app writes `previous`, as an update does.)
        assert os.readlink(appdir / 'previous') == good
        run([BIN / 'panpak', 'gc'], dict(env, PANPAK_TEST_LOW_SPACE='1'))
        assert (appdir / 'last_good').is_symlink() and (appdir / 'last_good').exists(), 'the link of a last good version that is kept stays'
        now = os.readlink(appdir / 'current')
        lock = question_under_a_copy()
        time.sleep(3)
        assert os.readlink(appdir / 'current') == now, 'a rollback under an open copy'
        assert (appdir / 'pending-question').exists(), 'the question is lost'
        (tmp / 'asked.txt').rename(tmp / 'first.txt')
        lock.close()
        for _ in range(100):
            if os.readlink(appdir / 'current') == good:
                break
            time.sleep(0.1)
        assert os.readlink(appdir / 'current') == good, 'the version that worked is current again: ' + (appdir / 'starts').read_text() + str(sorted(p.name for p in tmp.iterdir()))
        assert not (tmp / 'asked.txt').exists(), 'asked twice'
        asked = (tmp / 'first.txt').read_text()
        assert "Kept App doesn't start" in asked and 'Go back to 1.0' in asked and 'Try again' in asked and 'failed to start twice' in asked, asked
        # The answer is about the version of the question: when somebody went back meanwhile, it does not go forward to the one that fails.
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', BIN / 'panpak-stub', v2], env)
        bad = os.readlink(appdir / 'current')
        assert bad != good
        lock = question_under_a_copy()
        for name, to in (('current', good), ('previous', bad)):
            (appdir / name).unlink()
            (appdir / name).symlink_to(to)
        lock.close()
        time.sleep(2)
        assert os.readlink(appdir / 'current') == good, 'the answer changed another version than the one it was about'
        # The line of `panpak rollback` and the choice of the target.
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', BIN / 'panpak-stub', v2], env, ok=False)
        p = run([BIN / 'panpak', 'rollback', ID], env, ok=False)
        print((p.stdout + p.stderr).strip().splitlines()[-1] if (p.stdout + p.stderr).strip() else '')
        # `gc` keeps current and last_good, and `previous` while the current one has not worked.
        p = run([BIN / 'panpak', 'gc'], env)
        assert (appdir / 'current').exists() and (appdir / 'last_good').exists()
        # No link of the app names nothing after a collection (PANPAK-FORMAT.md 6.8): a previous version that is not kept goes with its link.
        for name in ('current', 'previous', 'pending', 'last_good'):
            assert not (appdir / name).is_symlink() or (appdir / name).exists(), f'{name} names nothing after gc: {p.stdout}'
        proven = os.readlink(appdir / 'current') == os.readlink(appdir / 'last_good')
        assert not proven or (appdir / 'keep_previous').exists() or not (appdir / 'previous').is_symlink(), 'a previous version that is not kept goes with its link'
        assert not proven or 'removed 1 link(s)' in p.stdout, p.stdout
        # A link left by an earlier collection, that names a record that is gone: listed by --dry-run and left, then taken out.
        if not (appdir / 'previous').is_symlink():
            os.symlink(os.path.join(os.path.dirname(os.readlink(appdir / 'current')), 'gone.rec'), appdir / 'previous')
            p = run([BIN / 'panpak', 'gc', '--dry-run'], env)
            assert 'would remove 1 link(s)' in p.stdout and (appdir / 'previous').is_symlink(), p.stdout
            p = run([BIN / 'panpak', 'gc'], env)
            assert 'removed 1 link(s)' in p.stdout and not (appdir / 'previous').is_symlink(), p.stdout
        # Nothing to go back to (the installed version is the one that worked, and no previous version is kept): the answer says how to keep one, in the catalog.
        r = run([BIN / 'panpak', 'rollback', ID], env, ok=False)
        assert r.returncode != 0 and 'There is no earlier version of Kept App to go back to. To keep the previous version from the next update on: panpak keep-previous ' + ID in r.stderr, r.stderr
        r = run([BIN / 'panpak', 'rollback', ID], dict(env, LC_ALL='it_IT.UTF-8', LANGUAGE='it'), ok=False)
        want = po_text('There is no earlier version of {name} to go back to. To keep the previous version from the next update on: panpak keep-previous {id}')
        assert want.replace('{name}', 'Kept App').replace('{id}', ID) in r.stderr, r.stderr
        print('after gc:', 'proven' if proven else 'not proven', '| previous:', os.readlink(appdir / 'previous') if (appdir / 'previous').is_symlink() else 'none', '|', p.stdout.strip().replace('\n', '; '))
        run([BIN / 'panpak', 'keep-previous', ID], env)
        assert (appdir / 'keep_previous').exists()
        run([BIN / 'panpak', 'keep-previous', '--off', ID], env)
        assert not (appdir / 'keep_previous').exists()
        print('kept versions PASS')
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)


if __name__ == '__main__':
    main()
