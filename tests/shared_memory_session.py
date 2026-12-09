#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""bench/shared_memory.py gives the session to systemd-run only with --use-my-session.

The script imports tests/isolation.py, which replaces the runtime folder and the session bus. `--use-my-session` gives the ones the process was
started with back to `systemd-run`, for measurements by hand. Here the "session" is a folder of the test (never the real one), `systemd-run` is a
stand-in first in PATH that writes the two variables it got and fails, and the script is started without the marker of the test runner, so that
tests/isolation.py does its replacing in it.

Checked: without the option the stand-in gets neither the folder nor the bus of the session (the tool stays isolated); with it, it gets both.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import isolation  # noqa: F401  (leaves the desktop of the person at the keyboard before anything starts)

ROOT = Path(__file__).resolve().parents[1]


def run(d, session, bus, extra):
    seen = d / 'seen.txt'
    seen.unlink(missing_ok=True)
    env = {k: v for k, v in os.environ.items() if k != 'PANPAK_CANARY_BUS'}
    env.update(PATH=f'{d / "bin"}:{os.environ["PATH"]}', PANPAK_SHARED_MEMORY_WORK=str(d / 'work'), LC_ALL='C', XDG_RUNTIME_DIR=str(session),
               DBUS_SESSION_BUS_ADDRESS=bus)
    p = subprocess.run([sys.executable, str(ROOT / 'bench/shared_memory.py'), '--apps', 'qownnotes', '--reps', '1', '--out', str(d / 'out'), *extra],
                       env=env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    if not seen.exists():
        return None, p.stdout + p.stderr
    rt, b = seen.read_text().splitlines()[:2]
    return (rt, b), p.stdout + p.stderr


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-sm-session-') as d:
        d = Path(d)
        (d / 'bin').mkdir()
        (d / 'out').mkdir()
        sr = d / 'bin' / 'systemd-run'
        sr.write_text(f'#!/bin/sh\nprintf "%s\\n%s\\n" "$XDG_RUNTIME_DIR" "$DBUS_SESSION_BUS_ADDRESS" > {d / "seen.txt"}\necho "stand-in" >&2\nexit 1\n')
        sr.chmod(0o755)
        session = d / 'session'
        session.mkdir(mode=0o700)
        bus = f'unix:path={session}/bus'
        problems = []
        got, text = run(d, session, bus, [])
        if got is None:
            problems.append('without the option systemd-run was not run: ' + text[-300:])
        elif got[0] == str(session) or got[1] == bus:
            problems.append(f'without the option systemd-run got the session: XDG_RUNTIME_DIR={got[0]} DBUS_SESSION_BUS_ADDRESS={got[1]}')
        if 'replaces it and the session bus' not in text:
            problems.append('without the option the message does not name tests/isolation.py and --use-my-session')
        got, text = run(d, session, bus, ['--use-my-session'])
        if got != (str(session), bus):
            problems.append(f'with --use-my-session systemd-run got {got}, expected the session {(str(session), bus)}: ' + text[-300:])
        if "given by --use-my-session): is the user's systemd running?" not in text:
            problems.append('with the option the message does not say that the session was given')
        if list((d / 'out').iterdir()):
            problems.append('files written')
        if problems:
            print('FAIL: ' + '; '.join(problems))
            sys.exit(1)
    print('ok: bench/shared_memory.py gives the session to systemd-run only with --use-my-session')


if __name__ == '__main__':
    main()
