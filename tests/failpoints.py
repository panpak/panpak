#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Every command stopped at every named point (`panpak_core::failpoint!`, compiled only in a test build), and the store is whole afterwards.

The points are read from the sources, so a point that is added is run without a change here. For each point and each command in which it can be hit
(`install`, `install` over an older version, `update`, `gc`, `update --stage`, the start that applies a staged update, an update that replaces the key, the first
command after an app was installed by a panpak from before the file of the owner, an install to which a person gives data that were there, `rollback`, `repair`), the command is stopped there (`abort`, as a kill: no destructor runs), and then:

- the app is not installed, or `current` names a record whose tree is complete and whose app starts, and `previous` too if it exists
  (for `repair`: the tree is whole or the start says PANPAK-E2007 and `panpak repair`);
- the same command run again, with no point, finishes and leaves the app on the version it was asked for (`doctor` reads it);
- every point was hit in at least one command (a point that nothing reaches is a point that proves nothing).

Needs a build with the feature: `cargo build --locked --release --target x86_64-unknown-linux-musl --target-dir target/failpoints
--features panpak/failpoints,panpak-stub/failpoints -p panpak -p panpak-stub` (`PANPAK_FAILPOINT_BIN` names the folder of the two binaries).
"""
import json
import os
from pathlib import Path
import random
import re
import socket
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import PUBLIC, resign  # noqa: E402

BIN = Path(os.environ.get('PANPAK_FAILPOINT_BIN', ROOT / 'target/failpoints/x86_64-unknown-linux-musl/release'))
ID = 'org.example.incremental'
FILES = 30


def points():
    names = set()
    for src in list((ROOT / 'panpak/src').rglob('*.rs')) + list((ROOT / 'panpak-stub/src').rglob('*.rs')) + list((ROOT / 'panpak-core/src').rglob('*.rs')):
        names |= set(re.findall(r'failpoint!\("([a-z_.]+)"\)', src.read_text()))
    return sorted(names)


# A change of the key of the author stopped half way, and what comes next: the update again, a start, or another command with nothing staged.
ROTATED = ['rotate', 'rotate_start', 'rotate_rollback', 'rotate_install', 'rotate_remove', 'rotate_beside']


def commands_for(name):
    kind = name.split('.')[0]
    if name == 'apply.pin_both':
        return ROTATED
    return {'install': ['install', 'install_over'], 'update': ['update'], 'rollback': ['rollback'], 'repair': ['repair'],
            'gc': ['gc'], 'stage': ['update', 'stage'], 'apply': ['update', 'apply_start', 'install_over', *ROTATED],
            'owners': ['install', 'rotate', 'adopt', 'give'],
            'prepare': ['install', 'update', 'stage', 'repair'], 'durable': ['install', 'update', 'stage']}[kind]


def run(args, env, ok=True, timeout=120):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    return p


def pack(tmp, env, version, permissions=''):
    tree = tmp / f'tree{version}'
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "version {version}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Test"\nversion="{version}"\nentry="hello"\n{permissions}[update]\nkey="ed25519:{PUBLIC}"\n')
    rng = random.Random(5)
    for i in range(FILES):
        data = bytearray(rng.randbytes(120_000))
        if version == '2' and i in (3, 17):
            data[100:200] = b'2' * 100
        (tree / f'payload{i}').write_bytes(bytes(data))
    out = tmp / f'packed{version}.panpak'
    run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
    return out.read_bytes()


class Lab:
    def __init__(self, tmp, env, port, v1, v2):
        self.tmp, self.env, self.port, self.v1, self.v2 = tmp, env, port, v1, v2
        self.n = 0

    def fresh(self):
        """A new store (a new home, so nothing of an earlier run is there)."""
        self.n += 1
        home = self.tmp / f'home{self.n}'
        home.mkdir()
        runtime = isolation.runtime_dir('fp-rt-')
        env = dict(self.env, HOME=str(home), XDG_DATA_HOME=str(home / 'data'), XDG_CACHE_HOME=str(home / 'cache'), XDG_CONFIG_HOME=str(home / 'config'), XDG_RUNTIME_DIR=str(runtime))
        return env, home / 'data/panpak'

    def install_v1(self, env):
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', self.tmp / 'v1.panpak'], env)

    def update(self, env, extra=None):
        return run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], dict(env, **(extra or {})), ok=extra is None)


def whole(store, env, allowed, allow_missing_files=False):
    """`current` (and `previous`) name records with complete trees, and the app starts one of `allowed`."""
    apps = store / 'apps' / ID
    for link in ('current', 'previous'):
        l = apps / link
        if not l.is_symlink():
            continue
        rec = l.resolve()
        assert rec.parent == (store / 'packages').resolve() and rec.name.endswith('.rec'), f'{link} -> {rec}'
        root = rec.read_bytes()[-32:].hex()
        if link == 'current' and allow_missing_files and not (store / 'trees' / root / '.complete').exists():
            out = run([BIN / 'panpak-stub', 'run', apps / 'current'], env, ok=False)
            assert 'PANPAK-E2007' in out.stderr and 'panpak repair' in out.stderr, out.stderr
            continue
        assert (store / 'trees' / root / '.complete').exists(), f'{link} names a record whose tree is not complete'
    if not (apps / 'current').is_symlink():
        return None
    out = run([BIN / 'panpak-stub', 'run', apps / 'current'], env, ok=False)
    if allow_missing_files and 'PANPAK-E2007' in out.stderr:
        return 'missing'
    assert out.stdout.strip() in allowed, (out.stdout, out.stderr)
    return out.stdout.strip()


def nothing_left(store, env, collected):
    """A first install that did not end: no app for `list`, and nothing in the store. After a stop the files go with the next collection (`collected`); after a refusal they are gone."""
    listed = json.loads(run([BIN / 'panpak', 'list', '--json'], env).stdout)['data']['apps']
    assert listed == [], listed
    if collected:
        p = run([BIN / 'panpak', 'gc'], env, ok=False)
        assert p.returncode == 0 or 'there is no store yet' in p.stderr, p.stderr
        assert not (store / 'apps' / ID).exists(), (p.stdout, p.stderr, sorted((store / 'apps' / ID).iterdir()))
    left = [p for d in ('apps', 'packages', 'trees', 'blobs', 'userdata') for p in (store / d).rglob('*') if not p.is_dir()]
    assert not (store / 'apps' / ID).exists(), 'the folder of the app is there'
    assert left == [], left


def while_it_installs(lab, tmp):
    """A first install in the middle of its work: `list` shows no app and deletes nothing of it, nor does a collection, and a second install of the same app waits for the first.
    Then the first goes on, or is stopped, or is refused: the second one installs the app in each case."""
    install = [str(BIN / 'panpak'), 'install', '--yes', '--trust-first-key', '--runtime', str(BIN / 'panpak-stub'), str(tmp / 'v1.panpak')]
    points = ('prepare.blobs_named', 'install.prepared', 'install.pin_written', 'install.record_written')
    for n, (point, ends) in enumerate((p, ends) for p in points for ends in (True, False)):
        e, store = lab.fresh()
        pause = tmp / f'while{n}'
        pause.mkdir()
        more = dict(PANPAK_FAILPOINT_PAUSE=point, PANPAK_FAILPOINT_DIR=str(pause))
        if not ends:
            more['PANPAK_FAILPOINT'] = point  # after the pause
        pipes = dict(stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

        def files():
            return sorted((str(p.relative_to(store)), p.lstat().st_ino, p.lstat().st_mtime_ns) for p in store.rglob('*') if 'locks' not in p.relative_to(store).parts)

        first = subprocess.Popen(install, env=dict(e, **more), **pipes)
        second = None
        try:
            for _ in range(200):
                if (pause / 'reached').exists():
                    break
                time.sleep(0.1)
            assert (pause / 'reached').exists(), f'the install reached {point}'
            before = files()
            assert (store / 'apps' / ID / 'unfinished').exists() and any(f[0].startswith('blobs/') for f in before), before
            for _ in range(2):
                assert json.loads(run([BIN / 'panpak', 'list', '--json'], e).stdout)['data']['apps'] == []
                assert ID not in run([BIN / 'panpak', 'list'], e).stdout
                assert 'left for the next time' in run([BIN / 'panpak', 'gc'], e).stdout
                assert files() == before, f'{point}: something changed the files of an install at work'
            # (Without `--runtime`, which would put the same runtime in its place again before the wait.)
            second = subprocess.Popen([a for a in install if a not in ('--runtime', str(BIN / 'panpak-stub'))], env=e, **pipes)
            time.sleep(1)
            assert second.poll() is None, (point, second.communicate())
            now = files()
            assert now == before, (point, 'the second install changed', sorted(set(now) ^ set(before)))
            (pause / 'go').write_text('')
            so, se = first.communicate(timeout=60)
            assert (first.returncode == 0) is ends, (point, so, se)
            so, se = second.communicate(timeout=60)
            assert second.returncode == 0, (point, so, se)
        finally:
            for p in (first, second):
                if p and p.poll() is None:
                    p.kill()
                    p.wait()
        assert whole(store, e, {'version 1'}) == 'version 1' and not (store / 'apps' / ID / 'unfinished').exists()
        listed = json.loads(run([BIN / 'panpak', 'list', '--json'], e).stdout)['data']['apps']
        assert [(a['id'], a['status']) for a in listed] == [(ID, 'ok')], (point, listed)
    print('list and a collection take nothing from a first install at work, and a second install of the app waits, then installs it PASS')
    # A person says No.
    e, store = lab.fresh()
    ours, theirs = os.openpty()
    try:
        os.write(ours, b'n\n')
        p = subprocess.run([a for a in install if a not in ('--yes', '--trust-first-key')], env=e, stdin=theirs, capture_output=True, text=True, timeout=120)
    finally:
        os.close(ours)
        os.close(theirs)
    assert p.returncode and 'PANPAK-E1003' in p.stderr, p.stdout + p.stderr
    nothing_left(store, e, False)
    print('a No to the question of a first install leaves nothing PASS')


def doctor_ok(env):
    d = run([BIN / 'panpak', 'doctor', ID], env, ok=False)
    assert 'verified package: org.example.incremental' in d.stdout and 'PANPAK-E2007' not in d.stdout, d.stdout


def pack_rotated(tmp, env, port):
    """Version 2 signed by a second key, with the proof of the first one that the second may take its place."""
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    sk2 = bytes([42]) * 32
    pub2 = Ed25519PrivateKey.from_private_bytes(sk2).public_key().public_bytes_raw().hex()
    (tmp / 'secret2.key').write_text(sk2.hex() + '\n')
    (tmp / 'secret2.key').chmod(0o600)
    tree = tmp / 'tree-rotated'
    tree.mkdir()
    (tree / 'hello').write_text('#!/bin/sh\necho "version 2"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Test"\nversion="1.1"\nentry="hello"\n[release]\nrevision=2\n[update]\nkey="ed25519:{pub2}"\nurl="http://127.0.0.1:{port}/remote.panpak"\n')
    rng = random.Random(5)
    for i in range(FILES):
        (tree / f'payload{i}').write_bytes(rng.randbytes(120_000))
    out = tmp / 'packed-rotated.panpak'
    run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret2.key', '--rotate-from-file', tmp / 'secret.key', '-o', out], env)
    return out.read_bytes(), pub2


def main():
    if not (BIN / 'panpak').exists():
        sys.exit(f'no failpoint build in {BIN}: see the top of this file')
    names = points()
    assert len(names) >= 20, names
    with tempfile.TemporaryDirectory(prefix='panpak-failpoints-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, LC_ALL='C')
        env.pop('WAYLAND_DISPLAY', None)
        env.pop('PANPAK_FAILPOINT', None)
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()
        base = dict(env, XDG_DATA_HOME=str(tmp / 'pack-data'), HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'))
        v1 = resign(pack(tmp, base, '1'), '1.0', port)
        v2 = resign(pack(tmp, base, '2'), '1.1', port)
        v9 = resign((tmp / 'packed2.panpak').read_bytes(), '1.8', port)
        (tmp / 'v1.panpak').write_bytes(v1)
        (tmp / 'v2.panpak').write_bytes(v2)
        # A version that asks for more, which nobody accepts: it waits while another one is installed, and must never start.
        asks = resign(pack(tmp, base, '3', '[permissions]\nnetwork = true\n'), '1.2', port)
        serve = tmp / 'serve'
        serve.mkdir()
        (serve / 'remote.panpak').write_bytes(v1)
        vr, pub2 = pack_rotated(tmp, base, port)
        lab = Lab(tmp, env, port, v1, v2)
        stub = BIN / 'panpak-stub'
        server = subprocess.Popen([sys.executable, ROOT / 'tests/range_server.py', serve, str(port), 'normal'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        hit = {n: [] for n in names}
        try:
            time.sleep(0.4)
            for name in names:
                for cmd in commands_for(name):
                    e, store = lab.fresh()
                    fp = dict(PANPAK_FAILPOINT=name)
                    if cmd == 'install':
                        for refused in (False, True):
                            e2, store2 = lab.fresh()
                            p = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak'], dict(e2, **fp), ok=False)
                            if f'failpoint {name}' not in p.stderr or (store2 / 'apps' / ID / 'current').is_symlink():
                                break
                            # A point of `prepare` stops the child: for the install that is a refusal, which cleans by itself.
                            if refused and name.split('.')[0] != 'prepare':
                                break
                            nothing_left(store2, e2, not refused)
                        p = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak'], dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1'})
                            # The portals know an app by its entry, and the launcher starts it: at no point may the launcher be there without the entry.
                            entry = Path(e['XDG_DATA_HOME']) / 'applications' / f'panpak.{ID}.desktop'
                            launcher = Path(e['HOME']) / '.local/bin' / ID
                            assert not (launcher.exists() and not entry.exists()), f'{name}: the launcher is there and the entry is not'
                            if name == 'install.entry_written':
                                assert entry.exists() and not launcher.exists(), f'{name}: the entry comes first, the launcher second'
                            run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak'], e)
                            assert entry.exists() and launcher.exists(), f'{name}: install again did not write both'
                        assert whole(store, e, {'version 1'}) == 'version 1', f'{name}: install again did not finish'
                    elif cmd == 'install_over':
                        lab.install_v1(e)
                        (serve / 'remote.panpak').write_bytes(asks)
                        run([BIN / 'panpak', 'update', '--stage', '--allow-insecure-http', '--timeout', '5', ID], e)
                        args = [BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'v2.panpak']
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})  # a start applies what is staged
                            run(args, e)
                        assert whole(store, e, {'version 2'}) == 'version 2', f'{name}: install again over the older version did not finish'
                        before = store / 'apps' / ID / 'previous'
                        assert '@1.0@' in os.readlink(before), f'{name}: the version before was not kept: {os.readlink(before)}'
                    elif cmd == 'update':
                        (serve / 'remote.panpak').write_bytes(v2)
                        lab.install_v1(e)
                        p = lab.update(e, fp)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})
                            run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], e)
                        assert whole(store, e, {'version 2'}) == 'version 2', f'{name}: update again did not finish'
                    elif cmd == 'rollback':
                        (serve / 'remote.panpak').write_bytes(v2)
                        lab.install_v1(e)
                        lab.update(e)
                        p = run([BIN / 'panpak', 'rollback', ID], dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})
                            run([BIN / 'panpak', 'rollback', ID], e)
                        assert whole(store, e, {'version 1', 'version 2'}) in ('version 1', 'version 2')
                    elif cmd == 'stage':
                        (serve / 'remote.panpak').write_bytes(v2)
                        lab.install_v1(e)
                        args = [BIN / 'panpak', 'update', '--stage', '--allow-insecure-http', '--timeout', '5', ID]
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})  # a start applies what is staged
                            run(args, e)
                        assert whole(store, e, {'version 1', 'version 2'}) in ('version 1', 'version 2')
                        assert run([stub, 'run', store / 'apps' / ID / 'current'], e).stdout.strip() == 'version 2', f'{name}: the staged update was not applied at a start'
                    elif cmd == 'apply_start':
                        (serve / 'remote.panpak').write_bytes(v2)
                        lab.install_v1(e)
                        run([BIN / 'panpak', 'update', '--stage', '--allow-insecure-http', '--timeout', '5', ID], e)
                        p = run([stub, 'run', store / 'apps' / ID / 'current'], dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})
                        assert run([stub, 'run', store / 'apps' / ID / 'current'], e).stdout.strip() == 'version 2', f'{name}: the staged update was not applied'
                        assert whole(store, e, {'version 2'}) == 'version 2'
                    elif cmd == 'gc':
                        (serve / 'remote.panpak').write_bytes(v2)
                        lab.install_v1(e)
                        lab.update(e)
                        # Garbage: a record that no link names, an orphan tree, an orphan blob.
                        stray = store / 'packages' / f'{ID}-9.9-{"ee" * 6}.rec'
                        stray.write_bytes((store / 'apps' / ID / 'previous').resolve().read_bytes())
                        orphan = store / 'trees' / ('ab' * 32)
                        orphan.mkdir()
                        (orphan / 'x').write_text('x')
                        blob = store / 'blobs' / (('cd' * 32) + '-5')
                        blob.write_text('hello')
                        # A link left by an earlier collection: a last good version whose record is gone.
                        gone = store / 'apps' / ID / 'last_good'
                        os.symlink(os.path.join(os.path.dirname(os.readlink(store / 'apps' / ID / 'current')), 'gone.rec'), gone)
                        args = [BIN / 'panpak', 'gc']
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 2'})   # whatever was done, the app and its previous version are whole
                        run(args, e)
                        assert not stray.exists() and not orphan.exists() and not blob.exists() and not gone.is_symlink(), f'{name}: the second run finishes the collection'
                        assert whole(store, e, {'version 2'}) == 'version 2'
                    elif cmd in ROTATED[1:]:
                        # Nothing staged is what a panpak without this check left.
                        (serve / 'remote.panpak').write_bytes(vr)
                        lab.install_v1(e)
                        trust = store / 'apps' / ID / 'trust'
                        keys = lambda: [l.split('=', 1)[1] for l in trust.read_text().split() if l.startswith('root=')]
                        old_key = keys()
                        p = run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            linked = name in ('apply.current_linked', 'apply.pending_removed')
                            assert keys() == old_key + [f'ed25519:{pub2}'] or name == 'apply.pending_removed', (name, keys())
                            if cmd == 'rotate_start':
                                assert run([stub, 'run', store / 'apps' / ID / 'current'], e).stdout.strip() == 'version 2', f'{name}: the start did not finish the update'
                                assert keys() == [f'ed25519:{pub2}'], f'{name}: a start left the key that was replaced: {keys()}'
                            else:
                                for f in (store / 'apps' / ID).glob('pending*'):
                                    f.unlink()
                                if cmd == 'rotate_rollback' and linked and len(keys()) == 2:
                                    # The installed version is damaged too: nobody knows which key counts, so nothing goes on with the one that was replaced.
                                    rec = (store / 'apps' / ID / 'current').resolve()
                                    good, before = rec.read_bytes(), trust.read_bytes()
                                    rec.chmod(0o644)
                                    rec.write_bytes(good[:len(good) // 2])
                                    (tmp / 'v9.panpak').write_bytes(v9)
                                    for args in (['rollback', ID], ['install', '--yes', '--allow-downgrade', '--runtime', BIN / 'panpak-stub', tmp / 'v9.panpak']):
                                        p = run([BIN / 'panpak', *args], e, ok=False)
                                        assert 'PANPAK-E1004' in p.stderr and 'stopped half way' in p.stderr and trust.read_bytes() == before, f'{name}: {p.stderr}'
                                    rec.write_bytes(good)
                                if cmd == 'rotate_rollback':
                                    run([BIN / 'panpak', 'rollback', ID], e, ok=False)
                                elif cmd == 'rotate_install':
                                    # A newer package of the key that was replaced: refused once the new version is in place, an update like any other before.
                                    (tmp / 'v9.panpak').write_bytes(v9)
                                    p = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--allow-downgrade', '--runtime', BIN / 'panpak-stub', tmp / 'v9.panpak'], e, ok=False)
                                    assert ('PANPAK-E1004' in p.stderr) == linked, f'{name}: {p.stderr}'
                                elif cmd == 'rotate_beside':
                                    # A start of the app, which launches the check beside itself and does not wait for it.
                                    out = run([stub, 'run', store / 'apps' / ID / 'current'], {k: v for k, v in e.items() if k != 'PANPAK_NO_BACKGROUND'}).stdout.strip()
                                    assert out == ('version 2' if linked else 'version 1'), out
                                    for _ in range(100):
                                        if len(keys()) == 1:
                                            break
                                        time.sleep(0.1)
                                else:
                                    run([BIN / 'panpak', 'remove', '--yes', ID], e)
                                    owner = (store / 'userdata/.owners' / ID).read_text()
                                    assert '\nkey=' + (f'ed25519:{pub2}' if linked else old_key[0]) + '\n' in owner, f'{name}: {owner}'
                                    hit[name].append(cmd)
                                    continue
                                assert keys() == ([f'ed25519:{pub2}'] if linked else old_key), f'{name}: rollback left {keys()}'
                                whole(store, e, {'version 2'} if linked else {'version 1', 'version 2'})
                    elif cmd == 'rotate':
                        (serve / 'remote.panpak').write_bytes(vr)
                        lab.install_v1(e)
                        args = [BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID]
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1', 'version 2'})
                            run(args, e)
                        assert whole(store, e, {'version 2'}) == 'version 2', f'{name}: the update that replaces the key did not finish'
                        pin = [l.split('=', 1)[1] for l in (store / 'apps' / ID / 'trust').read_text().split() if l.startswith('root=')]
                        assert pin == [f'ed25519:{pub2}'], pin
                    elif cmd == 'adopt':
                        lab.install_v1(e)
                        run([stub, 'run', store / 'apps' / ID / 'current'], e)
                        data, owner, trust = store / 'userdata' / ID, store / 'userdata/.owners' / ID, store / 'apps' / ID / 'trust'
                        (data / '.config/settings').write_text('mine')
                        owner.unlink()
                        trust.write_text(''.join(l + '\n' for l in trust.read_text().splitlines() if not l.startswith('space=')))
                        look = lambda: {str(q): (q.lstat().st_ino, q.lstat().st_mtime_ns, q.lstat().st_ctime_ns) for q in [data, *data.rglob('*')]}
                        before = look()
                        p = run([BIN / 'panpak', 'hide', ID], dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        assert look() == before, f'{name}: a stop in the middle touched the data'
                        assert whole(store, e, {'version 1'}) == 'version 1', f'{name}: the app does not start after a stop in the middle'
                        before = look()
                        run([BIN / 'panpak', 'show', ID], e)
                        assert look() == before and f'space={ID}' in trust.read_text() and 'check=' in owner.read_text(), f'{name}: the next command did not finish'
                    elif cmd == 'give':
                        # Data of nobody, and an install with nobody to ask: the package has a space of its own, with data. Then a person gives it the data that were there.
                        homes = store / 'userdata'
                        (homes / ID / '.config').mkdir(parents=True)
                        (homes / ID / '.config/settings').write_text('mine')
                        lab.install_v1(e)
                        run([BIN / 'panpak', 'remove', '--yes', ID], e)
                        [own] = [homes / f.name for f in (homes / '.owners').iterdir()]
                        (own / '.config').mkdir(parents=True)
                        (own / '.config/settings').write_text('of its own')
                        args = [BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--use-existing-data', '--runtime', BIN / 'panpak-stub', tmp / 'v1.panpak']
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        look = lambda: ((homes / ID / '.config/settings').read_text(), (own / '.config/settings').read_text())
                        assert look() == ('mine', 'of its own'), f'{name}: a stop in the middle lost data'
                        if fired:
                            run(args, e)
                        assert whole(store, e, {'version 1'}) == 'version 1' and look() == ('mine', 'of its own')
                        assert f'space={ID}\n' in (store / 'apps' / ID / 'trust').read_text(), f'{name}: the app does not have the data that the person gave it'
                    else:  # repair
                        (serve / 'remote.panpak').write_bytes(v1)
                        lab.install_v1(e)
                        root = v1[-32:].hex()
                        victim = store / 'trees' / root / 'payload4'
                        original = victim.read_bytes()
                        victim.chmod(0o644)
                        victim.write_bytes(b'damaged')
                        victim.chmod(0o444)
                        run([stub, 'run', store / 'apps' / ID / 'current'], e)   # the mark of the tree is in the cache: a later start does not empty it
                        cached = Path(e['XDG_CACHE_HOME']) / 'panpak' / ID / 'made/from-damaged'
                        cached.parent.mkdir(parents=True, exist_ok=True)
                        cached.write_text('x')
                        assert (cached.parent.parent / '.panpak-cache-of').exists(), 'the start wrote no mark'
                        args = [BIN / 'panpak', 'repair', '--allow-insecure-http', '--timeout', '5', ID]
                        p = run(args, dict(e, **fp), ok=False)
                        fired = f'failpoint {name}' in p.stderr
                        if fired:
                            whole(store, e, {'version 1'}, allow_missing_files=True)
                            run(args, e)
                        assert (store / 'trees' / root / 'payload4').read_bytes() == original, f'{name}: repair again did not make the file right'
                        assert not cached.exists(), f'{name}: what the app made from the damaged file is still in its cache'
                        assert whole(store, e, {'version 1'}) == 'version 1'
                    if fired:
                        hit[name].append(cmd)
                    doctor_ok(e)
            # A collection while an install is in the middle of its work (paused after the blobs are named and before they are linked into the tree):
            # it must not touch anything, and say that it was left for the next time. Nothing here depends on how long the install takes.
            e, store = lab.fresh()
            pause = tmp / 'pause'
            pause.mkdir()
            slow = subprocess.Popen([str(BIN / 'panpak'), 'install', '--yes', '--trust-first-key', '--runtime', str(BIN / 'panpak-stub'), str(tmp / 'v1.panpak')],
                                    env=dict(e, PANPAK_FAILPOINT_PAUSE='prepare.blobs_named', PANPAK_FAILPOINT_DIR=str(pause)), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            for _ in range(200):
                if (pause / 'reached').exists():
                    break
                time.sleep(0.1)
            assert (pause / 'reached').exists(), 'the install reached the pause'
            blobs = sorted(p.name for p in (store / 'blobs').iterdir() if p.is_file())
            assert blobs and all(os.stat(store / 'blobs' / b).st_nlink == 1 for b in blobs), 'in the middle: blobs named, no tree links them yet'
            orphan = store / 'trees' / ('ab' * 32)
            orphan.mkdir()
            (orphan / 'x').write_text('x')
            before = sorted(str(p.relative_to(store)) for p in store.rglob('*'))
            out = run([BIN / 'panpak', 'gc'], e)
            assert 'left for the next time' in out.stdout, out.stdout
            assert sorted(str(p.relative_to(store)) for p in store.rglob('*')) == before, 'the collection touched a store with an install in the middle'
            (pause / 'go').write_text('')
            so, se = slow.communicate(timeout=60)
            assert slow.returncode == 0, so + se
            out = run([BIN / 'panpak', 'gc'], e).stdout
            assert not orphan.exists() and 'removed' in out, out
            assert run([stub, 'run', store / 'apps' / ID / 'current'], e).stdout.strip() == 'version 1'
            print('a collection run in the middle of a slow install touches nothing and says so; after the install it collects what is garbage and the app starts PASS')
            while_it_installs(lab, tmp)
        finally:
            server.terminate()
            server.wait(timeout=5)
        never = [n for n, c in hit.items() if not c]
        assert not never, f'points that no command reached: {never}'
        total = sum(len(c) for c in hit.values())
        print(f'{len(names)} points, {total} stops, in {sorted({c for v in hit.values() for c in v})}: the store is whole after each, and the command run again finishes PASS')
        # The author gave a floor, and the first install stopped after the key was pinned: the floor outlives what is taken away.
        pack(tmp, base, '5', '[release]\nrevision = 5\nfloor = 5\n')
        for clean in ('gc', 'refusal'):
            e, store = lab.fresh()
            put = lambda f, ok, **more: run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', f], dict(e, **more), ok=ok)
            put(tmp / 'packed5.panpak', False, PANPAK_FAILPOINT='install.pin_written')
            assert (store / 'apps' / ID / 'trust').exists()
            if clean == 'gc':
                run([BIN / 'panpak', 'gc'], e)
                assert not (store / 'apps' / ID).exists()
            for _ in range(2):
                p = put(tmp / 'v1.panpak', False)
                assert p.returncode and 'PANPAK-E4003' in p.stderr, (clean, p.stdout, p.stderr)
            put(tmp / 'packed5.panpak', True)
        # A mark that a stop left beside the installed version goes, so an app that is damaged later is still an app.
        e, store = lab.fresh()
        put(tmp / 'v1.panpak', False, PANPAK_FAILPOINT='install.version_named')
        app = store / 'apps' / ID
        assert (app / 'unfinished').exists() and (app / 'current').is_symlink()
        run([BIN / 'panpak', 'gc'], e)
        assert not (app / 'unfinished').exists()
        (app / 'current').unlink()
        run([BIN / 'panpak', 'gc'], e)
        listed = json.loads(run([BIN / 'panpak', 'list', '--json'], e).stdout)['data']['apps']
        assert (app / 'trust').exists() and [a['status'] for a in listed] == ['incomplete'], listed
        # `update --all` does not count one that did not end.
        e, store = lab.fresh()
        put(tmp / 'v1.panpak', False, PANPAK_FAILPOINT='install.pin_written')
        run([BIN / 'panpak', 'update', '--all'], e)
        print('the floor of the author outlives an install that did not end, and an old mark does not hide an app PASS')
        print('a first install that stops anywhere, or is refused, is no app and leaves no file PASS')
        for n in names:
            print(f'  {n}: {", ".join(hit[n])}')
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)


if __name__ == '__main__':
    main()
