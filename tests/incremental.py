#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Range integration + hostile server regression; optional real old/new packages.

Usage: python3 tests/incremental.py [old.panpak new.panpak]
Build release binaries BEFORE invoking this test. Uses an isolated HOME/store.
"""
import json
import os
from pathlib import Path
import re
import socket
import struct
import subprocess
import sys
import tempfile

import isolation
import time

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/x86_64-unknown-linux-musl/release"
KEY = Ed25519PrivateKey.from_private_bytes(bytes([41]) * 32)
PUBLIC = KEY.public_key().public_bytes_raw().hex()


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=40)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    else:
        assert p.returncode != 0, p.stdout
    return p


def index(data):
    footer = struct.unpack("<8sIIQQQQ32s", data[-80:])
    _, _, _, off, size, _, _, _ = footer
    p = subprocess.run(["zstd", "-dc"], input=data[off:off + size], capture_output=True, check=True)
    raw = p.stdout
    n = struct.unpack_from("<I", raw)[0]
    chunks = [struct.unpack_from("<32sQII", raw, 4 + 48 * i) for i in range(n)]
    return footer, chunks


def resign(data, version, port, scheme='http'):
    """The same files as a release of the test app (`org.example.incremental`, `version`, the revision that follows it, an update address on `port`), signed with the
    test key. It is made by `panpak resign`, which reads the manifest into the structure that `pack` writes and signs with the signing function of panpak: the text
    of the manifest is never edited here (a table that is added to the format, as `[trust]` was, would otherwise break every test that uses this)."""
    with tempfile.TemporaryDirectory(prefix='panpak-resign-') as d:
        d = Path(d)
        (d / 'in.panpak').write_bytes(data)
        key = d / 'test.key'
        key.write_text(bytes([41]).hex() * 32 + '\n')
        key.chmod(0o600)
        revision = int(version.split('.')[-1]) + 1
        p = subprocess.run([str(BIN / 'panpak'), 'resign', d / 'in.panpak', '--secret-file', key, '--id', 'org.example.incremental', '--version', version, '--revision', str(revision),
                            '--update-url', f'{scheme}://127.0.0.1:{port}/remote.panpak', '-o', d / 'out.panpak'], capture_output=True, text=True,
                           # A home of its own: every panpak command brings a newer panpak into the store of its home, and the caller's must not be touched.
                           env=dict(os.environ, PANPAK_NO_BACKGROUND='1', HOME=str(d), XDG_DATA_HOME=str(d / 'data'), XDG_CACHE_HOME=str(d / 'cache'),
                                    XDG_CONFIG_HOME=str(d / 'config')))
        assert p.returncode == 0, 'panpak resign failed: ' + p.stdout + p.stderr
        return (d / 'out.panpak').read_bytes()


def main():
    with tempfile.TemporaryDirectory(prefix="panpak-incremental-") as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / "data"))
        env['PANPAK_RANGE_LOG'] = str(tmp / 'ranges.jsonl')
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()
        if len(sys.argv) == 3:
            old, new = [Path(p).read_bytes() for p in sys.argv[1:]]
        else:
            tree = tmp / 'tree'
            tree.mkdir()
            (tree / 'hello').write_text('#!/bin/sh\nexit 0\n')
            (tree / 'hello').chmod(0o755)
            (tree / 'panpak.toml').write_text(
                '[app]\nid="org.example.incremental"\nname="Test"\nversion="1"\nentry="hello"\n'
                f'[update]\nkey="ed25519:{PUBLIC}"\n')
            # Distinct files keep unchanged chunks between two separated changes.
            for i in range(10):
                (tree / f'payload{i}').write_bytes(bytes([i]) * 180000)
            (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
            (tmp / 'secret.key').chmod(0o600)
            command = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub',
                       '--secret-file', tmp / 'secret.key', '-o', tmp / 'packed.panpak']
            run(command, env)
            old = (tmp / 'packed.panpak').read_bytes()
            for i in (2, 8):
                (tree / f'payload{i}').write_bytes(bytes([50 + i]) * 180000)
            run(command, env)
            new = (tmp / 'packed.panpak').read_bytes()
        old = resign(old, '1.0', port)
        new = resign(new, '1.1', port)
        (tmp / 'old.panpak').write_bytes(old)
        (tmp / 'remote.panpak').write_bytes(new)
        ft, chunks = index(new)
        _, old_chunks = index(old)
        available = {(h, comp, raw) for h, _, comp, raw in old_chunks}
        missing = [(off, off + comp) for h, off, comp, raw in chunks if (h, comp, raw) not in available]
        assert missing, 'test needs changed chunks'
        stub = min([c[1] for c in chunks], default=ft[3])
        old_stub = min([c[1] for c in old_chunks], default=index(old)[0][3])
        stub_reuse = old[:old_stub] == new[:stub]
        # What an update downloads: the footer, the manifest, the signature block (72 bytes), the index and the chunks that the installed version does not have.
        # The stub of the new package is never downloaded: the runtime is installed, and the store keeps no copy of the stub of a package.
        # Chunks that lie near each other come in one request, with the bytes between them (`MERGE_GAP` of panpak/src/ranges.rs), never past the first byte of the index.
        gap = eval(re.search(r'const MERGE_GAP: u64 = ([0-9 <*_]+);', (ROOT / 'panpak/src/ranges.rs').read_text())[1])
        spans = []
        for start, end in sorted(missing):
            if spans and start - spans[-1][1] <= gap:
                spans[-1][1] = max(end, spans[-1][1])
            else:
                spans.append([start, end])
        analytical = 80 + ft[4] + ft[6] + 72 + sum(end - start for start, end in spans)
        store = tmp / 'data/panpak'
        current = store / 'apps/org.example.incremental/current'
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'old.panpak'], env)
        before = current.readlink()
        for mode in ['norange', 'badrange', 'loop', 'drip', 'huge',
                     f'corrupt={ft[5] + ft[6]}', f'corrupt={ft[3]}',
                     f'corrupt={missing[0][0]}', f'truncate={missing[0][0]}', 'normal']:
            server = subprocess.Popen([sys.executable, ROOT / 'tests/range_server.py', tmp, str(port), mode],
                                      env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                time.sleep(0.3)
                log = tmp / 'ranges.jsonl'
                log.unlink(missing_ok=True)
                if mode == 'normal':
                    # Signature and root remain valid but a file of the installed tree, holding a chunk that the update would reuse, is damaged:
                    # the update must stop and say so, and `current` must stay.
                    root = current.resolve().read_bytes()[-32:].hex()
                    victim = store / 'trees' / root / 'payload0'
                    original = victim.read_bytes()
                    victim.chmod(0o644)
                    victim.write_bytes(bytes([original[0] ^ 255]) + original[1:])
                    victim.chmod(0o444)
                    failed = run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '2',
                                  'org.example.incremental'], env, ok=False)
                    assert 'panpak repair' in failed.stderr, failed.stderr
                    assert current.readlink() == before
                    victim.chmod(0o644)
                    victim.write_bytes(original)
                    victim.chmod(0o444)
                    time.sleep(0.1)
                    log.unlink(missing_ok=True)
                result = run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '2',
                              'org.example.incremental'], env, ok=mode == 'normal')
                if mode != 'normal':
                    assert current.readlink() == before, mode + ': current changed on failure'
                else:
                    rows = [json.loads(l) for l in log.read_text().splitlines()]
                    actual = sum(r['bytes'] for r in rows)
                    assert actual == analytical, (actual, analytical)
                    new_root = new[-32:].hex()
                    assert current.readlink() != before and current.resolve().name.endswith('.rec')
                    assert (store / 'trees' / new_root / '.complete').exists(), 'the tree of the new version is made by the update'
                    assert (store / 'trees' / new_root / 'payload2').read_bytes() == bytes([52]) * 180000
                    assert not (store / 'staging').exists() or not any((store / 'staging').iterdir()), 'the download folder is gone'
                    print(json.dumps({'analytical_bytes': analytical, 'downloaded_bytes': actual,
                                      'full_package_bytes': len(new), 'requests': len(rows),
                                      'missing_chunks': len(missing), 'total_chunks': len(chunks),
                                      'stub_reused': stub_reuse}, indent=2))
                print(mode, 'PASS')
            finally:
                server.terminate()
                server.wait(timeout=5)


if __name__ == '__main__':
    main()
