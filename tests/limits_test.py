#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""tests/limits.py: which scopes belong to a test, the status that comes out, and what is no longer there. No limit is reached here and nothing is asked of systemd: the
cgroups are folders of this test.

Usage: python3 tests/limits_test.py
"""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import limits  # noqa: E402


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-limits-') as d:
        limits.MANAGER = Path(d)
        slice = Path(d) / 'app.slice'

        def scope(name, *pids):
            """A scope with these processes."""
            (slice / name).mkdir(parents=True)
            (slice / name / 'cgroup.procs').write_text(''.join(f'{p}\n' for p in pids))
            return slice / name
        # A program of this test, one that it starts, and one whose parent ended at once; the programs of somebody else are this test and what started it.
        limits.adopt()
        nap = subprocess.Popen(['sh', '-c', 'sleep 60 & echo $!; (sleep 60 & echo $!); wait'], stdout=subprocess.PIPE, text=True)
        child, orphan = int(nap.stdout.readline()), int(nap.stdout.readline())
        try:
            me, above = os.getpid(), os.getppid()
            until = time.monotonic() + 10
            while limits.parent(orphan) != me and time.monotonic() < until:
                time.sleep(0.01)
            assert limits.parent(orphan) == me and limits.parent(child) == nap.pid
            test = scope('app-panpak.org.example.a-0a1b2c3d.scope', nap.pid, child, orphan)
            # An app of Panpak that the person opens meanwhile, whatever its home: it has the same name and the same user.
            person = scope('app-panpak.org.example.b-0a1b2c3d.scope', above)
            mixed = scope('app-panpak.org.example.c-0a1b2c3d.scope', child, above)
            scope('app-ghostty-surface-transient-1.scope', child)
            empty = scope('app-panpak.org.example.d-0a1b2c3d.scope')
            ended = subprocess.Popen(['true'])
            ended.wait()
            gone = scope('app-panpak.org.example.e-0a1b2c3d.scope', child, ended.pid)
            assert limits.scopes() == {test, person, mixed, empty, gone}, limits.scopes()
            assert [limits.of_ours(s, me) for s in (test, person, mixed, empty, gone, slice / 'none.scope')] == [True, False, False, False, False, False]
            assert not limits.of_ours(test, nap.pid), 'the one that was left is not below it'
            # What is not surely of the command is left, and named; one with nothing in it has ended.
            limits.kill = lambda groups: killed.extend(groups)
            killed, run = [], limits.Run('panpak-heavy-1.scope')
            run.before = {empty}
            for s in (test, person, mixed, gone):
                (s / 'pids.current').write_text('0\n' if s == gone else '1\n')
            run.look()
            limits.kill(run.groups())
            # A name that is taken: nothing starts, and nothing is killed.
            real = limits.one_at_a_time, limits.limited, limits.available_mb, limits.kill
            limits.one_at_a_time, limits.limited, limits.available_mb = lambda wait: None, lambda: False, lambda: 1 << 20
            limits.kill = lambda groups: (_ for _ in ()).throw(AssertionError(groups))
            sys.argv = ['limits.py', '--unit', person.name, '--', 'true']
            try:
                limits.main()
            except SystemExit as e:
                assert e.code == limits.BUSY, e
            else:
                raise AssertionError('started')
            limits.one_at_a_time, limits.limited, limits.available_mb, limits.kill = real
            # One that somebody takes a moment later: it is not the scope of this command, whatever its name.
            late = limits.Run(mixed.name)
            late.before = {empty}
            late.look()
            assert late.own is None and mixed not in late.groups(), late.groups()
            assert mixed.name in late.left(), 'it is named'
            # The scope of the command, where programs come and go all the time: one ends while the list is read.
            busy = limits.Run(gone.name)
            busy.child = child
            busy.look()
            assert busy.own == gone and gone.name not in busy.left(), busy.own
            assert killed == [test] and run.left() == [person.name, mixed.name], (killed, run.left())
        finally:
            for pid in (child, orphan, nap.pid):
                os.kill(pid, signal.SIGKILL)
        # Each end is taken, and the one of a Popen is left to it.
        until = time.monotonic() + 10
        while limits.parent(orphan) and time.monotonic() < until:
            limits.reap(nap.pid)
            nap.poll()
            time.sleep(0.01)
        assert limits.parent(orphan) == 0 and nap.wait() == -signal.SIGKILL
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
