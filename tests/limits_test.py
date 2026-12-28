#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""tests/limits.py: which scopes belong to a test, the status that comes out, and what is no longer there. No limit is reached here and nothing is asked of systemd: the
cgroups are folders of this test.

Usage: python3 tests/limits_test.py
"""
import os
from pathlib import Path
import pwd
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import limits  # noqa: E402

REAL = pwd.getpwuid(os.getuid()).pw_dir


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-limits-') as d:
        limits.MANAGER = Path(d)
        slice = Path(d) / 'app.slice'

        def scope(name, *homes):
            """A scope with a program for each home."""
            (slice / name).mkdir(parents=True)
            procs = [subprocess.Popen(['sleep', '60'], env={'PATH': os.environ['PATH'], 'HOME': h}) for h in homes]
            started.extend(procs)
            (slice / name / 'cgroup.procs').write_text(''.join(f'{p.pid}\n' for p in procs))
            return slice / name
        started = []
        try:
            test = scope('app-panpak.org.example.a-0a1b2c3d.scope', '/tmp/x/home', '/tmp/x/home')
            person = scope('app-panpak.org.example.b-0a1b2c3d.scope', REAL)
            mixed = scope('app-panpak.org.example.c-0a1b2c3d.scope', '/tmp/x/home', REAL)
            # A snap has a home of its own, and a terminal may hold a command with another home: they are the person's.
            scope('snap.firefox.firefox-1.scope', REAL + '/snap/firefox/1')
            scope('app-ghostty-surface-transient-1.scope', REAL, '/tmp/x/home')
            empty = scope('app-panpak.org.example.d-0a1b2c3d.scope')
            assert limits.scopes() == {test, person, mixed, empty}, limits.scopes()
            assert [limits.of_a_test(s) for s in (test, person, mixed, empty, slice / 'gone.scope')] == [True, False, False, False, False]
        finally:
            for p in started:
                p.kill()
                p.wait()
        (test / 'pids.events').write_text('max 3\n')
        assert limits.value(test / 'pids.events', 'max') == 3 and limits.value(test / 'gone', 'max') == 0 and limits.value(slice / 'gone' / 'pids.current') == 0
        # The status of the command, as a shell gives it; then with a cgroup that says that a process was refused, or killed for the memory.
        limits.own_cgroup = lambda: test
        (test / 'pids.events').write_text('max 0\n')
        assert [limits.inside(['sh', '-c', c]) for c in ('exit 0', 'exit 7', 'kill -TERM $$')] == [0, 7, 143]
        (test / 'pids.events').write_text('max 1\n')
        assert limits.inside(['true']) == limits.REACHED
        (test / 'pids.events').write_text('max 0\n')
        (test / 'memory.events').write_text('low 0\nhigh 0\nmax 9\noom 1\noom_kill 1\n')
        assert limits.inside(['true']) == limits.REACHED
        assert not limits.limited()
        limits.own_cgroup = lambda: Path('/sys/fs/cgroup/x/panpak-heavy-12.scope/more')
        assert limits.limited()
        limits.own_cgroup = lambda: Path('/sys/fs/cgroup/x/app-panpak.org.example.budget-0000a001.scope')
        assert not limits.limited()
        os.environ['PANPAK_LIMITS_UNIT'] = 'app-panpak.org.example.budget-0000a001.scope'
        assert limits.limited()
    print('limits: whose scope it is, and the status PASS')


if __name__ == '__main__':
    main()
