#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The release table over HTTP (PANPAK-FORMAT.md 3.1.10): what `panpak update`, `apply` and `rollback` refuse when the package that arrives is not
the next release of the installed one: another publication of the same revision, an older revision, a package that does not continue the history,
another channel, a revision below the floor; and what they mark and keep (the security number, the floor). A security update that asks for a new
permission is told to the person by the daily job, once. Real binaries (build the release first),
an isolated store, and a local server with Range support. The packages are made by `panpak pack --previous`, and so are not signed again.
"""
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

ID = 'org.example.release'

# The notification service of a desktop on a bus of the test, and a portal that says yes and shows nothing, as the real one does to a process in no scope of an app.
SERVICE = r'''
import sys
from gi.repository import Gio, GLib
FDO = '<node><interface name="org.freedesktop.Notifications"><method name="Notify">' + ''.join(f'<arg type="{t}" direction="in"/>' for t in ('s', 'u', 's', 's', 's', 'as', 'a{sv}', 'i')) + '<arg type="u" direction="out"/></method></interface></node>'
PORTAL = '<node><interface name="org.freedesktop.portal.Notification"><method name="AddNotification"><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/></method></interface></node>'
def notify(conn, sender, path, iface, method, params, inv):
    a = params.unpack()
    print(a[0], a[3], a[4], a[6], sep='|', flush=True)
    inv.return_value(GLib.Variant('(u)', (1,)))
def silent(conn, sender, path, iface, method, params, inv):
    inv.return_value(None) if sys.argv[2] == 'ok' else inv.return_dbus_error('org.example.No', 'no')
def own(name, path, xml, call, then):
    def acquired(conn, _):
        conn.register_object(path, Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0], call, None, None)
    Gio.bus_own_name(Gio.BusType.SESSION, name, Gio.BusNameOwnerFlags.NONE, acquired, lambda *_: then(), None)
service = lambda: own('org.freedesktop.Notifications', '/org/freedesktop/Notifications', FDO, notify, lambda: print('ready', flush=True))
own('org.freedesktop.portal.Desktop', '/org/freedesktop/portal/desktop', PORTAL, silent, service if sys.argv[1] == 'both' else lambda: print('ready', flush=True))
GLib.MainLoop().run()
'''


def run(args, env, ok=True, timeout=60):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok is True:
        assert p.returncode == 0, p.stdout + p.stderr
    elif ok is False:
        assert p.returncode != 0, p.stdout + p.stderr
    return p


def wait_for(cond):
    for _ in range(100):
        if cond():
            return
        time.sleep(0.1)
    raise AssertionError('waited for 10 s')


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-release-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('releaseupd-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C')
        env.pop('WAYLAND_DISPLAY', None)
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()

        def pack(name, release='', previous=None):
            tree = tmp / f'tree-{name}'
            tree.mkdir()
            (tree / 'hello').write_text(f'#!/bin/sh\necho "{name}"\n')
            (tree / 'hello').chmod(0o755)
            (tree / 'panpak.toml').write_text(
                f'[app]\nid="{ID}"\nname="Release"\nversion="{name}"\nentry="hello"\n{release}'
                f'[update]\nurl="http://127.0.0.1:{port}/remote.panpak"\nkey="ed25519:{PUBLIC}"\n')
            out = tmp / f'{name}.panpak'
            args = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out]
            if previous:
                args += ['--previous', previous]
            run(args, env)
            return out

        r1 = pack('r1')
        r2 = pack('r2', previous=r1)
        r2fork = pack('r2fork', '[release]\nrevision = 2\n', previous=r1)
        r3forked = pack('r3forked', previous=r2fork)
        r3bare = pack('r3bare', '[release]\nrevision = 3\n')
        beta = pack('beta9', '[release]\nrevision = 9\nchannel = "beta"\n')
        r3 = pack('r3', '[release]\nrevision = 3\nsecurity = 3\n', previous=r2)
        r3asks = pack('r3asks', '[release]\nrevision = 3\nsecurity = 3\n[permissions]\nnetwork = true\n', previous=r2)
        r4 = pack('r4', '[release]\nrevision = 4\nfloor = 4\n', previous=r3)

        serve = tmp / 'serve'
        serve.mkdir()

        def serving(p):
            (serve / 'remote.panpak').write_bytes(Path(p).read_bytes())

        store = tmp / 'data/panpak'
        appdir = store / 'apps' / ID

        def update(flags=(), ok=True):
            return run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', *flags, ID], env, ok=ok)

        def current_version():
            return run([BIN / 'panpak', 'inspect', appdir / 'current'], env).stdout

        def untouched(before):
            assert not (appdir / 'pending').exists() and not (appdir / 'pending-state').exists(), 'nothing is staged after a refusal'
            assert (appdir / 'current').resolve() == before, 'current did not move'

        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', r1], env)
        server = subprocess.Popen([sys.executable, ROOT / 'tests/range_server.py', serve, str(port), 'normal'], env=env,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.4)
            # 1. The next release, with its history, enters.
            serving(r2)
            r = update()
            assert 'updated' in r.stdout, r.stdout
            installed = (appdir / 'current').resolve()
            print('update to the next revision (with a history) PASS')

            # 2. The same revision with other bytes: a fork or a replay. The same package again: nothing to do.
            serving(r2fork)
            r = update(ok=False)
            assert 'PANPAK-E4004' in r.stderr, r.stderr
            untouched(installed)
            serving(r2)
            assert 'already at' in update().stdout
            print('two publications of one revision are refused, the same one is "already at" PASS')

            # 3. An older revision.
            serving(r1)
            r = update(ok=False)
            assert 'PANPAK-E4001' in r.stderr and '--allow-downgrade' in r.stderr, r.stderr
            untouched(installed)
            print('an older revision is refused PASS')

            # 4. A package that does not continue the installed one: the history lacks it, or is missing. The downloaded record goes.
            before_records = sorted((store / 'packages').iterdir())
            for pkg, why in ((r3forked, 'not in the history'), (r3bare, 'has no history')):
                serving(pkg)
                r = update(ok=False)
                assert 'PANPAK-E4006' in r.stderr and why in r.stderr, r.stderr
                untouched(installed)
                assert sorted((store / 'packages').iterdir()) == before_records, 'the record of a refused update was taken away'
            print('a package that does not continue the history is refused and leaves nothing PASS')

            # 5. Another channel.
            serving(beta)
            r = update(ok=False)
            assert 'PANPAK-E4005' in r.stderr and '--switch-channel' in r.stderr, r.stderr
            untouched(installed)
            print('another channel is refused PASS')

            # 5b. A security update that asks for a new permission waits for the person: the daily job says so, though no copy runs, and only once.
            address, log = f'unix:path={runtime}/notices', tmp / 'notices.txt'
            bus = subprocess.Popen(['dbus-daemon', f'--config-file={ROOT}/tests/bus-no-activation.conf', '--nofork', f'--address={address}'],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            with_bus, desktop = dict(env, DBUS_SESSION_BUS_ADDRESS=address), None

            # A runner in the scope of an app, as in a terminal of a desktop, is one that the portal knows: there it refuses aloud.
            last = Path('/proc/self/cgroup').read_text().strip().rsplit('/', 1)[-1]
            portal_says = 'no' if last.startswith('app-') else 'ok'

            def job(where):
                run([BIN / 'panpak', 'background', '--force', '--allow-insecure-http', ID], where)
                state = (appdir / 'pending-state').read_text()
                assert 'security=1' in state and 'needs_accept=1' in state, state

            try:
                wait_for(lambda: Path(f'{runtime}/notices').exists())
                serving(r3asks)
                # With no bus, and then with a portal that says yes and shows nothing: a notice that nobody could see does not count as given.
                job(env)
                for what, jobs in (('portal', 1), ('both', 2)):
                    if desktop:
                        desktop.terminate()
                        desktop.wait(timeout=5)
                    desktop = subprocess.Popen([sys.executable, '-c', SERVICE, what, portal_says], env=with_bus, stdout=open(log, 'w'), stderr=subprocess.DEVNULL)
                    wait_for(log.read_text)
                    assert log.read_text() == 'ready\n', log.read_text()
                    if what == 'both':
                        # A staged version that the author has withdrawn meanwhile is not announced.
                        kept = {f: f.read_bytes() for f in (appdir / 'trust', *(store / 'userdata/.owners').iterdir()) if f.is_file()}
                        isolation.set_floor(appdir, 9)
                        run([BIN / 'panpak', 'background', '--force', '--allow-insecure-http', ID], with_bus, ok=None)
                        assert log.read_text() == 'ready\n', log.read_text()
                        for f, was in kept.items():  # the registry of the data keeps the floor too
                            f.write_bytes(was)
                    for _ in range(jobs):
                        job(with_bus)
                said = log.read_text().splitlines()[1:]
                assert said == ['Panpak|A security fix for Release is waiting for your answer.|To update it, open a terminal and type: panpak update ' + ID + '|{}'], f'the notice of a security update that waits: {said}'
            finally:
                for proc in (desktop, bus):
                    if proc:
                        proc.terminate()
                        proc.wait(timeout=5)
            assert (appdir / 'current').resolve() == installed, 'current did not move'
            print('a security update that waits for the person is told, once PASS')

            # 6. The next release carries a security number above the installed revision: the staging marks it.
            serving(r3)
            r = run([BIN / 'panpak', 'update', '--stage', '--allow-insecure-http', '--timeout', '5', ID], env)
            assert 'staged' in r.stdout, r.stdout
            state = (appdir / 'pending-state').read_text()
            assert 'security=1' in state, state
            run([BIN / 'panpak', 'apply', ID], env)
            assert (appdir / 'previous').exists()
            print('a security number above the installed revision marks the staging PASS')

            # 7. A floor: the next release sets it at 4. After it nothing below comes back, by update or by rollback.
            serving(r4)
            update()
            assert isolation.read_floor(appdir) == 4
            r = run([BIN / 'panpak', 'rollback', ID], env, ok=False)
            assert 'PANPAK-E4003' in r.stderr and 'floor 4' in r.stderr, r.stderr
            # The collection took the version below the floor out, and the rollback says why, not that a file is missing.
            assert 'withdrawn by the author' in r.stderr and 'No such file' not in r.stderr, r.stderr
            # The link went with the version (PANPAK-FORMAT.md 6.8), and a later collection keeps the note that says why.
            assert not (appdir / 'previous').is_symlink(), 'the link to the withdrawn version is taken out'
            run([BIN / 'panpak', 'gc'], env)
            r = run([BIN / 'panpak', 'rollback', ID], env, ok=False)
            assert 'PANPAK-E4003' in r.stderr and 'withdrawn by the author' in r.stderr, r.stderr
            installed = (appdir / 'current').resolve()
            serving(r3)
            r = update(['--allow-downgrade'], ok=False)
            assert 'PANPAK-E4003' in r.stderr, r.stderr
            untouched(installed)
            print('nothing below the floor: rollback and update both refuse, --allow-downgrade does not open it PASS')
        finally:
            server.terminate()
            server.wait(timeout=5)


if __name__ == '__main__':
    main()
