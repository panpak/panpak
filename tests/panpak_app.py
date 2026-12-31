#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Which app is the window of Panpak (PANPAK-FORMAT.md 9.11), with real starts: only the installed app with the id of Panpak that the key built into the program signs, in
the isolated view, not in protected mode and not with full access. The start says it with PANPAK_DEBUG.

The programs are the build with test points, made with a key of the test in PANPAK_APP_KEY; the build of the repository, without a key, knows no such app.
"""
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN as PLAIN, PUBLIC  # noqa: E402

BIN = ROOT / 'target/failpoints/x86_64-unknown-linux-musl/release'
RECOVERY = 'blake3:' + '5a' * 32
BUILT_WITH = f'ed25519:{PUBLIC} {RECOVERY}'
ID = 'org.panpak.Panpak'
SAID = 'this is the Panpak app'
NOT_IT = 'this app has the id of the Panpak app, and is not it'


def run(args, env, ok=True):
    p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    assert ok is None or (p.returncode == 0) == ok, (args, p.stdout + p.stderr)
    return p


def signed_by_hand(package, out, key, change):
    """`package` with its manifest changed by `change` and signed again by the key in the file `key` (PANPAK-FORMAT.md 5): what `pack` refuses to make."""
    sk = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(key.read_text().strip()))
    data = package.read_bytes()
    foot = bytearray(data[-80:])
    at, size = struct.unpack_from('<QQ', foot, 32)
    man = change(data[at:at + size].decode()).encode()
    assert man != data[at:at + size]
    struct.pack_into('<Q', foot, 40, len(man))
    block = bytearray(data[at + size:-80])
    block[8:72] = sk.sign(b'panpak/package/v1\0' + foot[8:16] + foot[48:80] + man)
    out.write_bytes(data[:at] + man + block + foot)
    return out


class Home:
    """An empty home, with the programs of `build`."""

    def __init__(self, tmp, name, build=BIN):
        self.dir, self.build, self.n = tmp / name, build, 0
        (self.dir / '.local/bin').mkdir(parents=True)
        self.env = dict(os.environ, HOME=str(self.dir), XDG_DATA_HOME=str(self.dir / 'data'), XDG_CACHE_HOME=str(self.dir / 'cache'), XDG_CONFIG_HOME=str(self.dir / 'config'),
                        XDG_RUNTIME_DIR=str(isolation.runtime_dir(f'panpakapp-{name}-')), LC_ALL='C', PANPAK_NO_BACKGROUND='1', PANPAK_DEBUG='1')
        for v in ('WAYLAND_DISPLAY', 'DISPLAY', 'PANPAK_RECOVERY', 'PANPAK_APP_KEY'):
            self.env.pop(v, None)

    def pack(self, key, app=ID, more='', extra=(), program='#!/bin/sh\necho started\n'):
        self.n += 1
        tree = self.dir / f'tree{self.n}'
        tree.mkdir()
        (tree / 'hello').write_text(program)
        (tree / 'hello').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{app}"\nname = "Panpak"\nversion = "{self.n}"\nentry = "hello"\n[release]\nrevision = {self.n}\n{more}')
        out = self.dir / f'{self.n}.panpak'
        run([self.build / 'panpak', 'pack', tree, '--stub', self.build / 'panpak-stub', '--secret-file', key, '--recovery', RECOVERY, *extra, '-o', out], self.env)
        return out

    def install(self, pkg):
        run([self.build / 'panpak', 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', self.build / 'panpak-stub', pkg], self.env)

    def ours(self, app=ID, before=(), ok=True):
        p = run([*before, self.dir / '.local/bin' / app], self.env, ok)
        assert not ok or 'started' in p.stdout, p.stdout + p.stderr
        # The start came to the question, so a no is an answer.
        assert app != ID or (SAID in p.stderr) != (NOT_IT in p.stderr), p.stderr
        return SAID in p.stderr


def release_checks_the_app(h, keys):
    """`panpak release --app-package`: only the app of the key, and only one that passes tests/window_package.py. (The programs of this release are three words: nothing is made of them.)"""
    work, target = h.dir / 'release', 'x86_64-unknown-linux-musl'
    (work / f'target/{target}/release').mkdir(parents=True)
    for name in ('panpak', 'panpak-stub', 'panpak-sandbox-helper'):
        (work / f'target/{target}/release' / name).write_text(name)
    (work / 'tests').symlink_to(ROOT / 'tests')
    (work / 'gui').symlink_to(ROOT / 'gui')
    out = work / 'dist'

    def release(package):
        return subprocess.run([str(h.build / 'panpak'), 'release', '--version', '9.9.9', '--secret-file', str(keys['ours']), '--target', target, '--out-dir', str(out), '--app-package', str(package)],
                              env=h.env, cwd=work, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)

    for package, says in ((h.pack(keys['other']), 'is not the Panpak app signed with the key'), (h.pack(keys['ours'], app='org.example.other'), 'is not the Panpak app signed with the key'),
                          (h.pack(keys['ours']), 'did not pass tests/window_package.py')):
        p = release(package)
        assert p.returncode and says in p.stderr and not out.exists(), p.stdout + p.stderr
    # The reason is of the package, not of a tool that is not here.
    assert 'permissions.x11 is missing' in p.stderr, p.stdout + p.stderr


def main():
    if sys.argv[1:] == ['--key']:
        return print(BUILT_WITH)
    if BUILT_WITH.encode() not in (BIN / 'panpak-stub').read_bytes():
        sys.exit(f'{BIN} was not built with the key of this test: PANPAK_APP_KEY="{BUILT_WITH}" cargo build --release --target x86_64-unknown-linux-musl '
                 '--target-dir target/failpoints --features panpak/failpoints,panpak-stub/failpoints -p panpak -p panpak-stub')
    with tempfile.TemporaryDirectory(prefix='panpak-app-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        keys = {}
        for name, byte in (('ours', 41), ('other', 42), ('next', 43)):
            keys[name] = tmp / f'{name}.key'
            keys[name].write_text((bytes([byte]) * 32).hex() + '\n')
            keys[name].chmod(0o600)

        h = Home(tmp, 'ours')
        first = h.pack(keys['ours'])
        h.install(first)
        assert h.ours(), 'the installed app of the key'
        p = run([first], h.env, None)
        assert SAID not in p.stderr and NOT_IT in p.stderr, 'a package opened from its file: ' + p.stderr
        store = h.dir / 'data/panpak'
        record = os.path.realpath(store / f'apps/{ID}/current')
        p = run([next(iter(sorted(store.glob('runtimes/*/panpak-stub')))), 'run', record], h.env, None)
        assert SAID not in p.stderr and NOT_IT in p.stderr, 'a record of the store by its own path: ' + p.stderr
        release_checks_the_app(h, keys)
        h.env['PANPAK_SOCKET_PROBE'] = str(h.dir / 'probe')
        assert not h.ours(ok=None), 'a start of the socket probe, which is outside the view'
        del h.env['PANPAK_SOCKET_PROBE']
        # A machine where bubblewrap cannot be used: whatever the start does, this is not the window of Panpak.
        no_view = ['/usr/bin/bwrap', '--unshare-user', '--bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc', '--ro-bind', '/dev/null', '/usr/bin/bwrap', '--']
        p = run([*no_view, h.dir / '.local/bin' / ID], h.env, False)
        assert SAID not in p.stderr and 'started' not in p.stdout and 'PANPAK-E2009' in p.stderr and 'Panpak does not start: this computer' in p.stderr, 'without the isolated view: ' + p.stderr
        print('the installed app of the key in the program is the one; not from its file, and not without the view PASS')

        trust = h.dir / f'data/panpak/apps/{ID}/trust'
        kept = trust.read_text()
        floor = next(l for l in kept.splitlines() if l.startswith('floor='))
        trust.write_text(kept.replace(floor, 'floor=99'))
        assert not h.ours(), 'in protected mode'
        trust.write_text(kept)
        assert h.ours()
        print('not in protected mode PASS')

        h.install(h.pack(keys['next'], extra=['--rotate-from-file', keys['ours']]))
        assert h.ours(), 'a key that the signed step leads to'
        # A package that the right key signed, and that asks for full access or for the internet: `pack` does not make it. It stays in the view, it cannot be given full access, and it is not
        # the window of Panpak.
        for line, name in (('host = "always"', 'host'), ('host = "on-request"', 'host'), ('network = true', 'network')):
            plain = h.pack(keys['next'], more='[permissions]\nnotifications = true\n')
            h.install(signed_by_hand(plain, plain.with_suffix('.hand.panpak'), keys['next'],
                                     lambda man: man.replace('notifications = true', line).replace('"permissions.notifications"', f'"permissions.{name}"')))
            assert line.encode() in Path(os.path.realpath(store / f'apps/{ID}/current')).read_bytes(), line
            p = run([BIN / 'panpak', 'allow', ID], h.env, None)
            assert p.returncode != 0, (line, p.stdout)
            assert not h.ours(), line
        h.install(h.pack(keys['next']))
        assert h.ours()
        print('after a signed change of the key; not a package that asks for full access or the internet, whoever signed it PASS')

        h = Home(tmp, 'other-key')
        h.install(h.pack(keys['other']))
        assert not h.ours(), 'the same id with another key'
        h = Home(tmp, 'other-id')
        h.install(h.pack(keys['ours'], app='org.example.app'))
        assert not h.ours('org.example.app'), 'the same key with another id'
        assert b'[panpak-app-key none ]' in (PLAIN / 'panpak-stub').read_bytes(), 'the build of the repository has a key: this part of the test has to change'
        h = Home(tmp, 'plain', PLAIN)
        h.install(h.pack(keys['ours']))
        assert not h.ours(), 'a build without a key'
        print('another key, another id, and a program without a key: no PASS')


if __name__ == '__main__':
    main()
