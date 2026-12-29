#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak update --all`, with real binaries in an isolated store and six apps served over local plain HTTP:

  Alpha    a new version (2)                                -> ready with --stage, then updated
  Beta     the server has the installed version             -> up to date
  Gamma    a new version that asks for the network          -> staged, never applied, "Need your OK"; then accepted on its own
  Delta    a new version that needs a newer Panpak          -> not updated, said in the summary
  Epsilon  its address answers 404                          -> an error that does not stop the others; exit status 1
  Zeta     no update address                                -> "does not update itself"

Also: `--all` refuses `--accept-new-permissions` and an app id; the lines are translated (po/it.po); with no error the exit status is 0.
Build the release binaries first.
"""
import json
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

APPS = {'alpha': 'Alpha', 'beta': 'Beta', 'delta': 'Delta', 'epsilon': 'Epsilon', 'gamma': 'Gamma', 'zeta': 'Zeta'}


def po_text(msgid, **vals):
    """The translation of `msgid` in po/it.po (one-line entries), with its placeholders filled."""
    lines = (ROOT / 'po' / 'it.po').read_text().splitlines()
    i = lines.index('msgid ' + json.dumps(msgid, ensure_ascii=False))
    text = json.loads(lines[i + 1].removeprefix('msgstr '))
    assert text and text != msgid, f'{msgid!r} is not translated'
    for k, v in vals.items():
        text = text.replace('{' + k + '}', v)
    return text


def run(args, env, ok=True, timeout=120):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok is True:
        assert p.returncode == 0, p.stdout + p.stderr
    elif ok is False:
        assert p.returncode != 0, p.stdout + p.stderr
    return p


def pack(tmp, env, short, version, extra=''):
    tree = tmp / f'tree-{short}-{version}'
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "{short} {version}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="org.example.{short}"\nname="{APPS[short]}"\nversion="{version}"\nentry="hello"\n'
                                      f'[update]\nkey="ed25519:{PUBLIC}"\n{extra}')
    (tree / 'payload').write_bytes(f'{short} {version} '.encode() * 20000)
    out = tmp / f'{short}-{version}.panpak'
    run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
    return out


def resign(tmp, env, src, short, version, port):
    """The package `src` as release `version` (also its revision) of org.example.<short>, with its update address on the local server."""
    out = tmp / f'{short}-{version}-signed.panpak'
    run([BIN / 'panpak', 'resign', src, '--secret-file', tmp / 'secret.key', '--id', f'org.example.{short}', '--version', version,
         '--revision', version, '--update-url', f'http://127.0.0.1:{port}/{short}.panpak', '-o', out], env)
    return out.read_bytes()


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-update-all-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('updateall-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        for k in ('WAYLAND_DISPLAY', 'DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'LANGUAGE', 'LANG'):
            env.pop(k, None)
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()
        serve = tmp / 'serve'
        serve.mkdir()
        panpak = BIN / 'panpak'
        store = tmp / 'data/panpak'

        def install(path):
            run([panpak, 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', path], env)

        first = {}
        for short in ('alpha', 'beta', 'gamma', 'delta', 'epsilon'):
            first[short] = resign(tmp, env, pack(tmp, env, short, '1'), short, '1', port)
            (tmp / f'{short}-install.panpak').write_bytes(first[short])
            install(tmp / f'{short}-install.panpak')
            (serve / f'{short}.panpak').write_bytes(first[short])
        install(pack(tmp, env, 'zeta', '1'))   # signed by pack, with no update address
        (serve / 'alpha.panpak').write_bytes(resign(tmp, env, pack(tmp, env, 'alpha', '2'), 'alpha', '2', port))
        (serve / 'gamma.panpak').write_bytes(resign(tmp, env, pack(tmp, env, 'gamma', '2', '[permissions]\nnetwork = true\n'), 'gamma', '2', port))
        (serve / 'delta.panpak').write_bytes(resign(tmp, env, pack(tmp, env, 'delta', '2', '[runtime]\nmin_runtime = 99\n'), 'delta', '2', port))
        (serve / 'epsilon.panpak').unlink()
        current = {s: (store / 'apps' / f'org.example.{s}' / 'current').readlink() for s in APPS}

        # The refusals come before anything is checked.
        refusals = [
            (['org.example.alpha'], 'update --all takes no app id: to update one app, run panpak update <app-id>'),
            (['--accept-new-permissions'], 'update --all does not accept new permissions: check them one app at a time with panpak update <app-id>'),
            (['--allow-downgrade'], 'update --all does not go back to older versions: to do it for one app, run panpak update --allow-downgrade <app-id>'),
            (['--switch-channel'], 'update --all does not change the channel of an app: to do it for one app, run panpak update --switch-channel <app-id>'),
            (['--force-host'], 'update --all does not install versions that this system may not be able to run: to do it for one app, '
                               'run panpak update --force-host <app-id>'),
            (['--despite-domain-mismatch'], "update --all does not go on when an author's new key does not match their domain: to do it for one app, "
                                            'run panpak update --despite-domain-mismatch <app-id>'),
        ]
        for args, text in refusals:
            p = run([panpak, 'update', '--all', *args], env, ok=False)
            assert f'PANPAK-E5001: {text}' in p.stderr and 'Checking' not in p.stdout, (args, p.stdout + p.stderr)
            p = run([panpak, 'update', '--all', *args], dict(env, LC_ALL='it_IT.UTF-8'), ok=False)
            assert f'PANPAK-E5001: {po_text(text)}' in p.stderr, (args, p.stderr)
        # Several at once: the first of the list is said.
        p = run([panpak, 'update', '--all', '--force-host', '--allow-downgrade'], env, ok=False)
        assert refusals[2][1] in p.stderr, p.stderr
        print('--all refuses an app id and each choice of trust, with its own text in both languages PASS')

        srv = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(port), 'normal'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.6)
            # 1. --stage: prepares only; Epsilon fails and the others go on; exit status 1.
            p = run([panpak, 'update', '--all', '--stage', '--allow-insecure-http', '--timeout', '5'], env, ok=False)
            out = p.stdout
            assert p.returncode == 1, (p.returncode, out, p.stderr)
            expect = [
                'Checking 6 apps for updates…',
                'Alpha: version 2 is ready; it starts the next time you open Alpha',
                'Beta: up to date (1)',
                'Delta: not updated: version 2 needs a newer Panpak',
                'Gamma: not updated: version 2 can do more: it needs your yes',
                'Zeta: does not update itself',
                'Updated: 1. Up to date: 1. Need your OK: 1. Errors: 1.',
                'The new versions of these apps can do more: they need your yes. Check them one at a time with:',
                '  Gamma 1 → 2: panpak update org.example.gamma',
                'These apps need a newer Panpak: Delta. Update Panpak: ',
                'Try these again later: panpak update org.example.epsilon',
            ]
            for line in expect:
                assert line in out, f'missing {line!r} in:\n{out}\n{p.stderr}'
            assert any(x.startswith('Epsilon: error: PANPAK-E') for x in out.splitlines()), out
            lines = out.splitlines()
            assert lines.index('Alpha: version 2 is ready; it starts the next time you open Alpha') < lines.index('Beta: up to date (1)'), 'the apps go in order'
            assert 'reused chunks' not in out and 'downloaded bytes' not in out, 'no lines of detail'
            for s in APPS:
                assert (store / 'apps' / f'org.example.{s}' / 'current').readlink() == current[s], f'{s}: --stage applied something'
            assert (store / 'apps/org.example.alpha/pending').is_symlink() and (store / 'apps/org.example.gamma/pending').is_symlink()
            print(out, end='')
            print('--stage: every kind of app, one line each, the summary, nothing applied, exit status 1 with an error PASS')

            # 2. Without --stage, in Italian: Alpha is applied, Gamma still waits, the lines are those of po/it.po.
            p = run([panpak, 'update', '--all', '--allow-insecure-http', '--timeout', '5'], dict(env, LC_ALL='it_IT.UTF-8'), ok=False)
            out = p.stdout
            for line in [po_text('Checking {n} apps for updates…', n='6'), po_text('{name}: updated {old} → {new}', name='Alpha', old='1', new='2'),
                         po_text('{name}: up to date ({version})', name='Beta', version='1'),
                         po_text('{name}: not updated: version {new} can do more: it needs your yes', name='Gamma', new='2'),
                         po_text('{name}: does not update itself', name='Zeta'),
                         po_text('Updated: {u}. Up to date: {c}. Need your OK: {w}. Errors: {e}.', u='1', c='1', w='1', e='1'),
                         po_text('The new versions of these apps can do more: they need your yes. Check them one at a time with:'),
                         po_text('Try these again later: panpak update {id}', id='org.example.epsilon')]:
                assert line in out, f'missing {line!r} in:\n{out}\n{p.stderr}'
            assert (store / 'apps/org.example.alpha/current').readlink() != current['alpha'], 'Alpha applied'
            assert (store / 'apps/org.example.gamma/current').readlink() == current['gamma'], 'Gamma never applied by --all'
            assert run([store / 'bin/panpak-stub', 'run', store / 'apps/org.example.alpha/current'], env).stdout.strip() == 'alpha 2'
            print('without --stage, in Italian: the new version applied, the one with new permissions still waits PASS')

            # 3. Gamma is accepted on its own; with Epsilon back, nothing fails: exit status 0.
            run([panpak, 'update', '--accept-new-permissions', '--allow-insecure-http', 'org.example.gamma'], env)
            assert (store / 'apps/org.example.gamma/current').readlink() != current['gamma']
            (serve / 'epsilon.panpak').write_bytes(first['epsilon'])
            p = run([panpak, 'update', '--all', '--allow-insecure-http', '--timeout', '5'], env)
            assert 'Updated: 0. Up to date: 4. Need your OK: 0. Errors: 0.' in p.stdout, p.stdout + p.stderr
            assert 'These apps ask' not in p.stdout and 'Try these again' not in p.stdout
            print('accepted on its own; with no error the exit status is 0 PASS')
        finally:
            srv.terminate()
            srv.wait()


if __name__ == '__main__':
    main()
