#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Warm cache never bypasses signature/stub/pin. A hit runs no other process: the system library inventory (`ldconfig -p`) is only read on a miss,
and the key follows the identity of /etc/ld.so.cache (the unit tests of the stub cover every part of the key)."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import PUBLIC, run
import fake_programs
# The release build that reads a folder of fake programs: the stub takes `ldconfig` from there, and the fake records each run.
BIN = fake_programs.require(fake_programs.RELEASE)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-cache-e2e-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'), PANPAK_ABI_TRACE='1')
        tree = tmp / 'tree'
        tree.mkdir()
        (tree / 'go').write_text('#!/bin/sh\necho verified-app\n')
        (tree / 'go').chmod(0o755)
        (tree / 'panpak.toml').write_text('[app]\nid="org.example.cache"\nname="cache"\nversion="1"\nentry="go"\n'
                                        f'[update]\nkey="ed25519:{PUBLIC}"\n')
        pkg = tmp / 'cache.panpak'
        (tmp / 'secret.key').write_text((bytes([41]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', pkg], env)
        run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
        # A fake `ldconfig`, to see when the stub asks the system for the inventory: on a miss only. It counts its runs.
        inventory = subprocess.run(['ldconfig', '-p'], capture_output=True, check=True).stdout
        (tmp / 'inventory').write_bytes(inventory)
        runs = tmp / 'ldconfig-runs'
        tools = fake_programs.folder(tmp / 'tools')
        fake_programs.program(tools / 'ldconfig', f'#!/bin/sh\necho run >> "{runs}"\nexec /bin/cat "{tmp}/inventory"\n')
        env['PANPAK_TEST_TOOLS_DIR'] = str(tools)
        count = lambda: len(runs.read_text().splitlines()) if runs.exists() else 0
        command = [BIN / 'panpak-stub', 'run', pkg]
        assert 'cache miss' in run(command, env).stderr
        # The miss asked the fake: the checks below would hold with no fake at all otherwise.
        assert count() >= 1, 'the stub did not run the fake ldconfig on a miss'
        after_miss = count()
        assert 'cache hit' in run(command, env).stderr
        # A hit does not run `ldconfig`: other output from it changes nothing until /etc/ld.so.cache itself changes.
        with (tmp / 'inventory').open('ab') as f: f.write(b'\n')
        assert 'cache hit' in run(command, env).stderr
        assert count() == after_miss, f'a hit ran ldconfig ({count() - after_miss} time(s))'
        data = pkg.read_bytes()
        damaged = bytearray(data)
        damaged[-81] ^= 1  # signature
        pkg.write_bytes(damaged)
        p = run(command, env, ok=False)
        assert 'cache hit' not in p.stderr and 'verified-app' not in p.stdout
        damaged = bytearray(data)
        damaged[1] ^= 1  # stub
        pkg.write_bytes(damaged)
        p = run(command, env, ok=False)
        assert 'cache hit' not in p.stderr and 'verified-app' not in p.stdout
        pkg.write_bytes(data)
        assert 'cache hit' in run(command, env).stderr
        pin = tmp / 'data/panpak/apps/org.example.cache/trust'
        pin.write_text('root=different-key\n')
        p = run(command, env, ok=False)
        assert 'cache hit' not in p.stderr and 'verified-app' not in p.stdout
        print('ABI cache: miss/hit/signature/stub/pin PASS')


if __name__ == '__main__':
    main()
