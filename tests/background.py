#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The background job of step 8d (PANPAK-FORMAT.md 6.7), with real binaries in an isolated store.

1. `panpak config`: defaults, set, refusals; a bad file means the defaults.
2. `panpak background --force`: stages the new version when the update URL has one (never applies it), records the check, and a second run that is not
   due does nothing. A failing URL (HTTPS only: the test server is plain http, so the job without the flag fails) counts a failure, backs off, and the state says when.
3. The rotating verification: with a budget, the job reads part of the files and moves the cursor; the budget of the day stops it; the end of the files
   is a round; a flipped byte in a file is found, noted in `update-state`, shown by `list` and `doctor`, and `panpak repair` makes it right and clears the note.
4. The stub at a start: a due job is started detached (the state file shows it ran), a damaged file is made right before the app starts when a repair is possible
   (here: not, there is no HTTPS) and the start does not fail; `PANPAK_NO_BACKGROUND` keeps the job away.
5. In protected mode every start looks for the version that ends it, at most every ten minutes, with its own time in the state: with one, with none, with no answer from the network, with the
   automatic updates off, and after two starts close together.
6. `background` with the setting off does no check and no reading.

With `--disk` only this, on a small disk made with `sudo` (PANPAK_TEST_SUDO=1 allows it): in protected mode a fix that finds no room is not downloaded, the person is told once, and
the next search is an hour later; with no room for anything it is said too.
"""
import fcntl
import json
import os
from pathlib import Path
import random
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN, PUBLIC, resign  # noqa: E402
from release_update import SERVICE, wait_for  # noqa: E402

ID = 'org.example.incremental'
FILES = 12


def run(args, env, ok=True, timeout=60):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok is True:
        assert p.returncode == 0, p.stdout + p.stderr
    elif ok is False:
        assert p.returncode != 0, p.stdout + p.stderr
    return p


def pack(tmp, env, version, extra='', language=0):
    tree = tmp / f'tree{version}'
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "version {version}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Test"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{PUBLIC}"\n{extra}')
    rng = random.Random(3)
    for i in range(FILES):
        d = bytearray(rng.randbytes(200_000))
        if version == '2' and i in (2, 8):
            d[100:110] = b'version two'
        (tree / f'payload{i}').write_bytes(bytes(d))
    if language:
        catalog = tree / 'share/locale/ja/LC_MESSAGES/hello.mo'
        catalog.parent.mkdir(parents=True)
        catalog.write_bytes(rng.randbytes(language))
    out = tmp / f'packed{version}.panpak'
    run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
    return out.read_bytes()


def state(appdir):
    d = {}
    for line in (appdir / 'update-state').read_text().splitlines():
        k, _, v = line.partition('=')
        d[k] = v
    return d


def full_disk(tmp, env, v1, v2, large, serve, runtime):
    """A disk of 48 MB with the store on it: too little room for the new version, then none at all."""
    disk = tmp / 'disk'
    disk.mkdir()
    sudo = lambda *a: subprocess.run(['sudo', '-n', *map(str, a)], check=True, capture_output=True, timeout=60)
    sudo('mount', '-t', 'tmpfs', '-o', f'size=48m,uid={os.getuid()},mode=0700', 'tmpfs', disk)
    address, notices = f'unix:path={runtime}/full', tmp / 'full.txt'
    env = dict(env, XDG_DATA_HOME=str(disk), DBUS_SESSION_BUS_ADDRESS=address)
    desktop = [subprocess.Popen(['dbus-daemon', f'--config-file={ROOT}/tests/bus-no-activation.conf', '--nofork', f'--address={address}'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)]
    try:
        wait_for(lambda: Path(f'{runtime}/full').exists())
        desktop.append(subprocess.Popen([sys.executable, '-c', SERVICE, 'both', 'ok'], env=env, stdout=open(notices, 'w'), stderr=subprocess.DEVNULL))
        wait_for(notices.read_text)
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak'], dict(env, PANPAK_NO_BACKGROUND='1'))
        appdir = disk / 'panpak/apps' / ID
        (serve / 'remote.panpak').write_bytes(v2)
        told = lambda: [l for l in notices.read_text().splitlines() if 'not enough free space' in l]

        def search(mark=True):
            if mark:
                (appdir / 'protected').write_text('9\n')
            return subprocess.run([str(BIN / 'panpak'), 'background', '--after-start', '--allow-insecure-http', ID], env=env, capture_output=True, text=True, timeout=60)

        def fill(leave):
            with open(disk / 'big', 'wb', buffering=0) as f:
                try:
                    while leave < os.statvfs(disk).f_bavail * os.statvfs(disk).f_frsize:
                        f.write(bytes(4096))
                except OSError:
                    pass

        (appdir / 'update-state').write_text(f'next_check={int(time.time()) + 80000}\n')
        fill(6 << 20)
        before = os.statvfs(disk).f_bavail
        p = search()
        st = state(appdir)
        assert (st['protected_full'], len(told())) == ('1', 1) and int(st['protected_next']) >= time.time() + 3500, (st, p.stderr, notices.read_text())
        assert not (appdir / 'pending').exists() and before - os.statvfs(disk).f_bavail < 16, 'something was left on the disk'
        # An hour later, still full: not said again.
        (appdir / 'update-state').write_text((appdir / 'update-state').read_text().replace(f"protected_next={st['protected_next']}", 'protected_next=0'))
        search()
        assert (state(appdir)['protected_full'], len(told())) == ('1', 1), notices.read_text()
        # No room for anything: the state cannot be written, and it is said all the same.
        (appdir / 'update-state').write_text(f'next_check={int(time.time()) + 80000}\n')
        (disk / 'big').unlink()
        (appdir / 'protected').write_text('9\n')
        fill(0)
        p = search(mark=False)
        assert len(told()) == 2, (p.stderr, notices.read_text())
        # Room for what is downloaded, and not for the whole package (20 MB of it are a language that is left out): the fix comes.
        (disk / 'big').unlink()
        (serve / 'remote.panpak').write_bytes(large)
        fill(26 << 20)
        (appdir / 'update-state').write_text(f'next_check={int(time.time()) + 80000}\n')
        p = search()
        assert (appdir / 'pending').is_symlink() and state(appdir)['protected_full'] == '0', p.stderr
        print('a full disk: the fix is not downloaded, the person is told once, and with no room for anything too PASS')
    finally:
        for proc in reversed(desktop):
            proc.terminate()
            proc.wait(timeout=5)
        sudo('umount', disk)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-bg-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('background-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C')
        env.pop('WAYLAND_DISPLAY', None)
        env.pop('PANPAK_NO_BACKGROUND', None)
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()
        v1 = resign(pack(tmp, env, '1'), '1.0', port)
        v2 = resign(pack(tmp, env, '2'), '1.1', port)
        # A version that needs a runtime this panpak does not have (PANPAK-E0002, like a higher format level).
        v3 = resign(pack(tmp, env, '3', '[runtime]\nmin_runtime = 99\n'), '1.2', port)
        v4 = resign(pack(tmp, env, '4'), '1.3', port)
        serve = tmp / 'serve'
        serve.mkdir()
        (serve / 'remote.panpak').write_bytes(v1)
        (tmp / 'v1.panpak').write_bytes(v1)
        if sys.argv[1:] == ['--disk']:
            if os.environ.get('PANPAK_TEST_SUDO') != '1':
                isolation.skip('it uses sudo: PANPAK_TEST_SUDO=1 allows it')
            srv = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(port), 'normal'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                time.sleep(0.6)
                return full_disk(tmp, env, v1, v2, resign(pack(tmp, env, '5', language=20 << 20), '1.4', port), serve, runtime)
            finally:
                srv.terminate()
                srv.wait(timeout=5)
        store = tmp / 'data/panpak'
        appdir = store / 'apps' / ID
        stub = store / 'bin/panpak-stub'
        panpak = BIN / 'panpak'
        envn = dict(env, PANPAK_NO_BACKGROUND='1')   # for the commands that must not start a job of their own
        run([panpak, 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak'], envn)

        # 1. the settings
        out = run([panpak, 'config'], env).stdout
        assert 'updates = true' in out and 'verify_mb = 64' in out and 'not written yet' in out, out
        run([panpak, 'config', 'set', 'background.verify_mb', '1'], env)
        assert 'verify_mb = 1' in run([panpak, 'config', 'show'], env).stdout
        assert run([panpak, 'config', 'set', 'background.updates', 'maybe'], env, ok=False).returncode != 0
        assert run([panpak, 'config', 'set', 'nothing', '1'], env, ok=False).returncode != 0
        cfg = tmp / 'config/panpak/config.toml'
        cfg.write_text('this is [not toml')
        assert 'updates = true' in run([panpak, 'config'], env).stdout, 'a bad file means the defaults'
        cfg.unlink()
        run([panpak, 'config', 'set', 'background.verify_mb', '1'], env)
        print('settings: defaults, set, refusals, a bad file means the defaults PASS')

        # 2. the check, over plain http: without the flag it fails and backs off; with it, it stages and does not apply
        srv = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(port), 'normal'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.6)
            before = time.time()
            p = run([panpak, 'background', '--force', ID], env)
            st = state(appdir)
            assert st['failures'] == '1' and 'failed' in p.stderr, (st, p.stderr)
            assert before + 3500 < int(st['next_check']) < before + 3700, 'one hour after the first failure'
            assert not (appdir / 'pending').exists()
            (serve / 'remote.panpak').write_bytes(v2)
            cur = (appdir / 'current').readlink()
            p = run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['failures'] == '0' and int(st['next_check']) > before + 86000, st
            assert (appdir / 'pending').is_symlink() and (appdir / 'current').readlink() == cur, 'staged, not applied'
            before_state = (appdir / 'update-state').read_text()
            run([panpak, 'background', '--allow-insecure-http', ID], env)
            assert (appdir / 'update-state').read_text() == before_state, 'not due: nothing done'
            print('check: a failure backs off an hour; a good check stages and does not apply; a run that is not due does nothing PASS')

            # 3. the verification: a budget of 1 MB a day, files of 200 KB
            assert st['cursor'] != '0' or st['last_round'] != '0', st
            assert 0 < int(st['verified_bytes']) <= 1 << 21, st
            c1 = int(st['cursor'])
            run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert int(st['verified_bytes']) >= 1 << 20 or st['last_round'] != '0', 'the budget of the day is spent or a round is done'
            run([panpak, 'config', 'set', 'background.verify_mb', '100'], env)
            run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['last_round'] != '0' and st['cursor'] == '0', f'a whole round: {st}'
            assert 'damaged=0' in (appdir / 'update-state').read_text()
            # A flipped byte (the tree is read-only; the test makes it writable, as a disk fault would not ask).
            tree = store / 'trees' / v1[-32:].hex()
            victim = tree / 'payload5'
            good = victim.read_bytes()

            def flip():
                os.chmod(tree, 0o755)
                os.chmod(victim, 0o644)
                data = bytearray(good)
                data[1000] ^= 0xFF
                victim.write_bytes(bytes(data))
                os.chmod(victim, 0o444)
                os.chmod(tree, 0o555)
                # Next day: the budget is new, and the round starts again.
                text = ''.join(('verify_day=1\n' if l.startswith('verify_day=') else 'cursor=0\n' if l.startswith('cursor=') else l + '\n') for l in (appdir / 'update-state').read_text().splitlines())
                (appdir / 'update-state').write_text(text)

            # The URL serves the installed version again (a repair from the URL needs the same version: when the URL has moved on, `repair --from` or an update does it).
            (serve / 'remote.panpak').write_bytes(v1)
            # With a way to fetch (the flag allows plain http for the test): found and made right at once, since no copy runs.
            flip()
            assert (tree / 'payload5').read_bytes() != good
            p = run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            assert 'payload5' in p.stderr and 'repaired' in p.stdout, p.stdout + p.stderr
            assert state(appdir)['damaged'] == '0' and (store / 'trees' / v1[-32:].hex() / 'payload5').read_bytes() == good, 'repaired from the update URL'
            # Without it (the URL is plain http, so the job cannot fetch): found, noted, shown, not repaired.
            flip()
            p = run([panpak, 'background', '--force', ID], env)
            st = state(appdir)
            assert st['damaged'] == '1' and st['damaged_first'] == 'payload5', st
            assert 'could not be repaired' in p.stderr, p.stderr
            lst = run([panpak, 'list'], envn).stdout
            assert 'incomplete' in lst and 'payload5' in lst and f'panpak repair {ID}' in lst, lst
            js = json.loads(run([panpak, 'list', '--json'], envn).stdout)['data']['apps']
            assert js[0]['status'] == 'incomplete' and js[0]['verified'] is not None, js
            rec = (appdir / 'current').resolve()
            doc = run([panpak, 'doctor', rec], envn, ok=None).stdout
            assert 'do not match the signed index' in doc and 'payload5' in doc, doc  # doctor checks the tree itself too
            print('verification: the budget, the cursor, a round, a flipped byte found, shown by list and doctor PASS')

            # 4. the stub at a start: the damaged file is repaired by `panpak repair` and the note goes
            run([panpak, 'repair', '--allow-insecure-http', ID], envn)
            assert state(appdir)['damaged'] == '0'
            assert run([panpak, 'list'], envn).stdout.count('incomplete') == 0
            # A due job is started by a start, detached and at the lowest priority; the job waits 20 s before it does anything, so only that it
            # started (its lock file) is looked at, then it is stopped by the test through its pid file of the lock.
            (appdir / 'update-state').write_text('next_check=0\n')
            t0 = time.time()
            out = run([stub, 'run', appdir / 'current'], env)
            assert out.stdout.strip() == 'version 2', 'the update that the job staged is applied at this start: ' + out.stdout
            assert time.time() - t0 < 5, 'the start does not wait for the job'
            time.sleep(1)
            r = subprocess.run(['ps', '-eo', 'pid,ni,args'], capture_output=True, text=True).stdout.splitlines()
            jobs = [l.split(None, 2) for l in r if f'background --after-start {ID}' in l and str(store) in l]
            assert len(jobs) == 1, f'one job started: {jobs}'
            pid, nice = int(jobs[0][0]), int(jobs[0][1])
            assert nice == 19, f'the lowest priority: {nice}'
            os.kill(pid, 9)
            # With the variable the job does not start.
            run([stub, 'run', appdir / 'current'], envn)
            time.sleep(0.5)
            r = subprocess.run(['ps', '-eo', 'pid,args'], capture_output=True, text=True).stdout
            assert f'background --after-start {ID}' not in r or str(store) not in r.split(f'background --after-start {ID}')[0].splitlines()[-1], 'PANPAK_NO_BACKGROUND keeps the job away'
            print('a start with a due job starts it detached at nice 19 and does not wait; PANPAK_NO_BACKGROUND keeps it away PASS')

            # 4b. an update that needs a newer panpak: not a failure, a week before the next check unless the panpak changes, told once, said by doctor
            (serve / 'remote.panpak').write_bytes(v3)
            installed = (appdir / 'current').readlink()
            before = time.time()
            # With nobody to show it, the notice does not count as given, and the next day tries again.
            run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['needs_version'] == '1.2' and st['needs_notified'] == '' and int(st['next_check']) < before + 2 * 86400, st
            address, notices = f'unix:path={runtime}/notices', tmp / 'notices.txt'
            desktop = [subprocess.Popen(['dbus-daemon', f'--config-file={ROOT}/tests/bus-no-activation.conf', '--nofork', f'--address={address}'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)]
            with_bus = dict(env, DBUS_SESSION_BUS_ADDRESS=address)
            try:
                wait_for(lambda: Path(f'{runtime}/notices').exists())
                desktop.append(subprocess.Popen([sys.executable, '-c', SERVICE, 'both', 'ok'], env=with_bus, stdout=open(notices, 'w'), stderr=subprocess.DEVNULL))
                wait_for(notices.read_text)
                for _ in range(2):
                    p = run([panpak, 'background', '--force', '--allow-insecure-http', ID], with_bus)
                said = notices.read_text().splitlines()
                assert len(said) == 2 and 'needs a newer Panpak' in said[1], said
            finally:
                for proc in reversed(desktop):
                    proc.terminate()
                    proc.wait(timeout=5)
            st = state(appdir)
            assert st['failures'] == '0' and st['needs_version'] == '1.2' and st['needs_kind'] == 'runtime' and st['needs_level'] == '99', st
            assert st['needs_notified'] == '1.2' and len(st['needs_stamp']) == 12, st
            assert int(st['next_check']) > before + 6 * 86400, 'a week, not an hour'
            assert 'Test 1.2 needs a newer Panpak: ' in p.stderr, p.stderr
            assert (appdir / 'current').readlink() == installed, 'the installed version stays'
            d = run([panpak, 'doctor'], env, ok=None).stdout
            assert 'NOTE Test: version 1.2 is available but needs a newer Panpak. Update Panpak: follow the instructions at panpak.org/update.' in d, d
            assert '(format level' not in run([panpak, 'doctor', '--details'], env, ok=None).stdout, 'the levels are said for the format level only'
            kept = (appdir / 'update-state').read_text()
            run([panpak, 'background', '--allow-insecure-http', ID], env)
            assert (appdir / 'update-state').read_text() == kept, 'the same panpak does not check again before the week'
            # Another panpak (what it reads changed): due at once.
            (appdir / 'update-state').write_text(kept.replace('needs_stamp=' + st['needs_stamp'], 'needs_stamp=000000000000'))
            assert '000000000000' not in run([panpak, 'doctor'], env, ok=None).stdout
            assert 'version 1.2 is available' not in run([panpak, 'doctor'], env, ok=None).stdout, 'a note of another panpak is not said'
            run([panpak, 'background', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['needs_stamp'] != '000000000000' and st['needs_notified'] == '1.2', st
            # The author serves a version this panpak reads: the note goes.
            (serve / 'remote.panpak').write_bytes(v2)
            run([panpak, 'background', '--force', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['needs_version'] == '' and st['failures'] == '0', st
            print('an update that needs a newer panpak: not a failure, a week or a new panpak before the next check, told once, said by doctor PASS')

            # 4b'. protected mode: a start looks for the version that ends it, and the daily job keeps its own times
            mark, tomorrow = appdir / 'protected', int(time.time()) + 80000

            def search(ago, *flags, env=env, later=600):
                last = int(time.time()) - ago if ago else 0
                mark.write_text('9\n')  # every time: a command that looks at the app takes away a mark that no floor explains
                (appdir / 'update-state').write_text(f'next_check={tomorrow}\nfailures=3\nprotected_next={last + 600 if ago else 0}\n')
                t0 = time.time()
                run([panpak, 'background', '--after-start', *flags, ID], env)
                assert time.time() - t0 < 15, 'a search does not wait the 20 s of the daily job'
                st = state(appdir)
                assert (st['next_check'], st['failures']) == (str(tomorrow), '3'), st
                return int(t0) + later <= int(st['protected_next']) <= time.time() + later, (appdir / 'pending').is_symlink()

            assert search(0, '--allow-insecure-http') == (True, False), 'none to be had'
            (serve / 'remote.panpak').write_bytes(v4)
            assert search(0) == (True, False), 'a search that fails (plain http) counts for the ten minutes'
            assert search(500, '--allow-insecure-http') == (False, False), 'not twice in ten minutes'
            # Downloaded whole, and damaged: an hour, since it would be downloaded again.
            spoiled = bytearray(v4)
            at = v4.index(b'version 4') if b'version 4' in v4 else len(v4) // 2
            spoiled[at] ^= 1
            (serve / 'remote.panpak').write_bytes(spoiled)
            assert search(0, '--allow-insecure-http', later=3600) == (True, False), 'an hour after a download that could not enter'
            (serve / 'remote.panpak').write_bytes(v4)
            run([panpak, 'config', 'set', 'background.updates', 'off'], envn)
            assert search(0, '--allow-insecure-http') == (False, False), 'nothing is looked for with the automatic updates off'
            run([panpak, 'config', 'set', 'background.updates', 'on'], envn)
            cur = (appdir / 'current').readlink()
            assert search(601, '--allow-insecure-http') == (True, True) and (appdir / 'current').readlink() == cur, 'staged, not applied'
            assert run([stub, 'run', appdir / 'current'], envn).stdout.strip() == 'version 4'

            # An update that a person asks for waits for a job at work, which writes in the same folder.
            with open(store / 'locks' / f'{ID}.bg', 'a') as held:
                fcntl.flock(held, fcntl.LOCK_EX)
                asked = subprocess.Popen([panpak, 'update', '--stage', '--allow-insecure-http', ID], env=envn, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                time.sleep(1)
                assert asked.poll() is None, asked.communicate()
            said = asked.communicate(timeout=30)[0]
            assert asked.returncode == 0 and 'already downloading' not in said, said
            # While its download goes on the person reads it, once. Who stops waiting stops nothing: the job has its lock and its files.
            pieces = store / 'staging' / ID / ('0' * 64)
            pieces.mkdir(parents=True)
            with open(store / 'locks' / f'{ID}.bg', 'a') as held:
                fcntl.flock(held, fcntl.LOCK_EX)
                notes = [open(tmp / f'waits-{n}', 'w+') for n in range(2)]
                two = [subprocess.Popen([panpak, 'update', '--stage', '--allow-insecure-http', ID], env=envn, stdout=subprocess.DEVNULL, stderr=n) for n in notes]
                told = lambda: [Path(n.name).read_text().count('is already downloading the update of') for n in notes]
                n = 0
                while told() != [1, 1] and n < 150:
                    (pieces / str(n)).write_bytes(b'x')
                    n += 1
                    time.sleep(0.2)
                two[0].send_signal(signal.SIGINT)
                assert two[0].wait(10) == -signal.SIGINT and two[1].poll() is None and len(list(pieces.iterdir())) == n
            assert two[1].wait(30) == 0 and told() == [1, 1], (n, [Path(f.name).read_text() for f in notes])

            # The starts themselves: one search for those that are close together, and none for an app that is not in protected mode.
            def starts(marked):
                # A real floor of the author: a start believes the mark only with it.
                trust = appdir / 'trust'
                lines = [l for l in trust.read_text().splitlines() if not l.startswith('floor=')]
                trust.write_text('\n'.join([*lines, f'floor={99 if marked else 0}', '']))
                mark.write_text('99\n') if marked else mark.unlink(missing_ok=True)
                (appdir / 'update-state').write_text(f'next_check={tomorrow}\n')
                both = [subprocess.Popen([stub, 'run', appdir / 'current'], env=env, stdout=subprocess.PIPE, text=True) for _ in range(2)]
                assert [p.communicate(timeout=30)[0].strip() for p in both] == ['version 4'] * 2
                return lambda: int(state(appdir).get('protected_next', '0'))

            tried = starts(True)
            wait_for(tried)
            first = tried()
            time.sleep(1.2)
            run([stub, 'run', appdir / 'current'], env)
            time.sleep(1.2)
            assert tried() == first, 'a third start looked again'
            tried = starts(False)
            time.sleep(1.2)
            assert tried() == 0
            print('protected mode: every start looks for the version that ends it, once in ten minutes also when it fails, never with the automatic updates off PASS')

            # 4c. a newer panpak brings itself into the store at its first command that changes something (the job runs that copy); an older one touches nothing
            # (a command that only reads, such as `config`, leaves the copy alone: panpak/tests/desktop.rs); this one writes the value it already has
            change = [panpak, 'config', 'set', 'background.verify_mb', '100']
            copy = store / 'bin/panpak'
            stamp = store / 'bin/panpak.version'
            assert copy.read_bytes() == panpak.read_bytes() and stamp.read_text().split()[0] == run([panpak, '--version'], env).stdout.split()[1], stamp.read_text()
            copy.unlink()
            copy.write_text('#!/bin/sh\ncase "$1" in --version) echo "panpak 0.0.1";; --build-epoch) echo 1;; esac\n')
            copy.chmod(0o755)
            stamp.unlink()
            p = run(change, env)
            assert copy.read_bytes() == panpak.read_bytes(), 'an older copy is replaced'
            assert 'updated panpak in' in p.stderr and 'updated panpak in' not in p.stdout, p
            assert stamp.read_text().split()[0] != '0.0.1', stamp.read_text()
            mine = stamp.read_text()
            stamp.write_text('99.0.0 1\n')
            p = run(change, env)
            assert copy.read_bytes() == panpak.read_bytes() and stamp.read_text() == '99.0.0 1\n' and 'updated' not in p.stderr, 'a newer copy is not touched'
            d = run([panpak, 'doctor'], env, ok=None).stdout
            assert 'NOTE There are two versions of Panpak on this computer, ' in d and ' and 99.0.0. Update the older one: follow the instructions at panpak.org/update.' in d, d
            # The same version built later: the two are told apart by the date. A panpak built from a checkout without its history (the CI) does not know its own.
            dated = run([panpak, '--build-epoch'], env, ok=None).stdout.strip() != ''
            same = mine.split()[0]
            stamp.write_text(f'{same} 4000000000\n')
            d = run([panpak, 'doctor'], env, ok=None).stdout
            two = re.search(r'two versions of Panpak on this computer, (.+?) and (.+?)\. Update the older one', d)
            assert two and two[2].startswith(f'{same} (') and two[1] != two[2] and two[1].startswith(f'{same} (' if dated else same), d
            stamp.write_text('99.0.0 1\n')
            # A file that says less than the copy is: the copy is asked again under the lock and stays, the runtime is not touched, the file is put right.
            # The installed stub differs from the one beside this panpak and is not of a release: without the guard the refresh would replace it.
            stub_link = (store / 'bin/panpak-stub').resolve()
            assert not (stub_link.parent / 'origin').exists() or (stub_link.parent / 'origin').read_text().strip() != 'release'
            real_stub = stub_link.read_bytes()
            stub_link.write_bytes(real_stub + b'\0')
            stub_before = stub_link.read_bytes()
            stamp.write_text('0.0.1 1\n')
            p = run(change, env)
            assert copy.read_bytes() == panpak.read_bytes() and stamp.read_text() == mine and 'updated' not in p.stderr and 'runtime' not in p.stderr, (p.stderr, stamp.read_text())
            assert stub_link.read_bytes() == stub_before, 'the runtime is not touched when the copy was not replaced'
            stub_link.write_bytes(real_stub)
            # --version and --build-epoch do not look at the store (the copy is asked with them).
            old = '#!/bin/sh\ncase "$1" in --version) echo "panpak 0.0.1";; --build-epoch) echo 1;; esac\n'
            copy.unlink()
            copy.write_text(old)
            copy.chmod(0o755)
            stamp.unlink()
            run([panpak, '--version'], env)
            run([panpak, '--build-epoch'], env)
            assert copy.read_text() == old and not stamp.exists(), 'nothing done by --version or --build-epoch'
            # A copy that does not say its version is asked once, then not again, and not replaced.
            calls = tmp / 'calls'
            copy.write_text(f'#!/bin/sh\necho x >> {calls}\nexit 1\n')
            run(change, env)
            run(change, env)
            assert calls.read_text().count('x') == 1 and stamp.read_text() == '?\n' and 'exit 1' in copy.read_text(), (calls.read_text(), stamp.read_text())
            # A link is the user's own: not replaced, not asked.
            copy.unlink()
            stamp.unlink()
            mine_link = tmp / 'my-old-panpak'
            mine_link.write_text(old)
            mine_link.chmod(0o755)
            copy.symlink_to(mine_link)
            run(change, env)
            assert copy.is_symlink() and mine_link.read_text() == old and not stamp.exists()
            copy.unlink()
            copy.write_bytes(panpak.read_bytes())
            copy.chmod(0o755)
            stamp.write_text(mine)
            print('a newer panpak replaces the copy in the store at its first command that changes something; an older one, a link, a copy without a version, and a file that says too little do not PASS')

            # 5. the settings off: no check, no reading
            run([panpak, 'config', 'set', 'background.updates', 'off'], env)
            run([panpak, 'config', 'set', 'background.verify_mb', '0'], env)
            (appdir / 'update-state').write_text('next_check=0\nverified_bytes=0\ncursor=0\n')
            run([panpak, 'background', '--allow-insecure-http', ID], env)
            st = state(appdir)
            assert st['verified_bytes'] == '0' and st['cursor'] == '0' and st['last_check'] == '0' and int(st['next_check']) > time.time() + 80000, st
            print('with the settings off the job reads nothing and asks nothing, and is not due for a day PASS')
        finally:
            srv.terminate()
            srv.wait()
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)


if __name__ == '__main__':
    main()
