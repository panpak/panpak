#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""bench/shared_memory.py fails when it cannot start an app, instead of writing rows that measure nothing.

Each app of that benchmark runs in a scope of the user's systemd (`systemd-run --user --scope`). When this process cannot make one (since fd17399
tests/isolation.py, which the script imports, replaces the runtime folder and the session bus), every case used to end with ok=0 and the script
exited with status 0. Here `systemd-run` is a stand-in that fails as the real one did, first in PATH.

Checked: the exit status is 1, the message names systemd-run and the reason it gave, and no CSV file is written. Nothing else runs: the check comes
before the binaries, the inputs and Sway.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import isolation  # noqa: F401  (leaves the desktop of the person at the keyboard before anything starts)

ROOT = Path(__file__).resolve().parents[1]


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-sm-fails-') as d:
        d = Path(d)
        fake = d / 'bin'
        fake.mkdir()
        sr = fake / 'systemd-run'
        sr.write_text('#!/bin/sh\necho "Failed to connect to user scope bus via local transport: No such file or directory" >&2\nexit 1\n')
        sr.chmod(0o755)
        out = d / 'out'
        out.mkdir()
        env = dict(os.environ, PATH=f'{fake}:{os.environ["PATH"]}', PANPAK_SHARED_MEMORY_WORK=str(d / 'work'), LC_ALL='C')
        p = subprocess.run([sys.executable, str(ROOT / 'bench/shared_memory.py'), '--apps', 'qownnotes', '--reps', '1', '--out', str(out)],
                           env=env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
        text = p.stdout + p.stderr
        problems = []
        if p.returncode != 1:
            problems.append(f'exit status {p.returncode}, expected 1')
        if 'systemd-run --user cannot make a scope here' not in text or 'Failed to connect to user scope bus' not in text:
            problems.append('the message does not name systemd-run and its reason')
        if list(out.iterdir()):
            problems.append(f'files written: {sorted(x.name for x in out.iterdir())}')
        if problems:
            print('FAIL: ' + '; '.join(problems))
            print(text)
            sys.exit(1)
    print('ok: bench/shared_memory.py fails with the reason when systemd-run --user cannot make a scope')


if __name__ == '__main__':
    main()
