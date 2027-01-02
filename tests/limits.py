#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run a command inside limits of memory, swap, processes and time, one heavy command at a time, on the computer of a person.

Usage: python3 tests/limits.py [--memory MB] [--swap MB] [--tasks N] [--seconds N] [--reserve MB] [--wait SECONDS] [--unit NAME] -- <command> [args...]

A test that starts copies of itself without end once filled the memory of the computer, and the kernel closed the programs of the person. A script that imports
tests/isolation.py starts itself again through this one when nothing limits it (`isolation._inside_limits`); a build is started with it by hand.

The command gets a scope of its own from the user's systemd, with the limits on it. When a limit is reached, or less than `--reserve` MB of the computer are free, whatever took
them, everything in the scope is killed and the exit status is 125. So it is when this script is told to end, with the status of that signal; and what the command leaves running
is killed when it ends. Otherwise the status is the one of the command.
Panpak may put a protected app in a scope of its own, beside this one (it asks the systemd that answers on `$XDG_RUNTIME_DIR/bus`, one scope for each start): those whose
programs were all started by the command are watched too, and count in the same total. That is known from the parents of a program, never from its name, its home or its path: a
program whose parents ended has this script as its parent (`adopt`). Nothing else outside the scope is ever touched, also an app of Panpak that the person opens meanwhile with
another home. A scope of Panpak that came meanwhile, and is not surely of the command, is left open and named at the end.
What the command asks the systemd of the person to start (a service, `systemd-run` without `--scope`) is a child of that one, and a scope with another name is not looked at: they do
not count, are not killed and are not named, so a command can leave something running that way.
A second heavy command waits (`--wait`), or is refused with the status 75, as one for which there is too little memory. Inside a run the options of another one do nothing.
`--unit` names the scope of the command, for a measurement that has to run in one that the portals read as the app (tests/startup_budget.py).
"""
import argparse
import contextlib
import ctypes
import fcntl
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

REACHED, BUSY = 125, 75
MANAGER = Path(f'/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service')


def own_cgroup():
    try:
        return Path('/sys/fs/cgroup' + Path('/proc/self/cgroup').read_text().split('0::', 1)[1].splitlines()[0])
    except (OSError, IndexError):
        return Path('/')


def limited():
    """Whether this process is in a scope of this script: by its name, or by the one that was asked for (`--unit`)."""
    return any(p.startswith('panpak-heavy-') or p == os.environ.get('PANPAK_LIMITS_UNIT') for p in own_cgroup().parts)


def value(path, key=None):
    """The number in a file of a cgroup, or the one of a key; 0 when it is not there (any more)."""
    try:
        text = path.read_text()
    except OSError:
        return 0
    words = text.split()
    if key:
        words = [w for k, w in zip(words[::2], words[1::2]) if k == key]
    return int(words[0]) if words and words[0].isdigit() else 0


def available_mb():
    for line in Path('/proc/meminfo').read_text().splitlines():
        if line.startswith('MemAvailable:'):
            return int(line.split()[1]) // 1024
    return 0


def scopes():
    """The scopes that Panpak makes for an app that no desktop started. A desktop may give such a name too, to an app of Panpak that the person opened."""
    return set((MANAGER / 'app.slice').glob('app-panpak.*.scope'))


def adopt():
    """From now on a program started below this process, whose parents ended, becomes a child of this process and not of the systemd of the person: it stays known as ours."""
    PR_SET_CHILD_SUBREAPER = 36
    if ctypes.CDLL(None, use_errno=True).prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0:
        sys.exit('limits: this process cannot know what it started: the command is not started')


def reap(but):
    """Take the end of the programs that came here by `adopt`; the one of `but` is for its Popen."""
    while True:
        try:
            done = os.waitid(os.P_ALL, 0, os.WEXITED | os.WNOHANG | os.WNOWAIT)
        except ChildProcessError:
            return
        if done is None or done.si_pid == but:
            return
        os.waitpid(done.si_pid, 0)


def parent(pid):
    """The parent of a process; 0 when it ended."""
    try:
        return int(Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()[1])
    except (OSError, IndexError, ValueError):
        return 0


def started_by(pid, root):
    """Whether the process `root` started `pid`, by way of any others."""
    seen = set()
    while pid > 1 and pid not in seen:
        if pid == root:
            return True
        seen.add(pid)
        pid = parent(pid)
    return False


def programs(scope):
    try:
        return [int(p) for p in (scope / 'cgroup.procs').read_text().split()]
    except OSError:
        return []


def of_ours(scope, root):
    """Whether a scope has programs, and `root` started every one. A program that ends meanwhile makes it a no: the scope is looked at again."""
    pids = programs(scope)
    return bool(pids) and all(started_by(p, root) for p in pids)


def kill(groups):
    for g in groups:
        try:
            (g / 'cgroup.kill').write_text('1')
        except OSError:
            pass


def one_at_a_time(wait):
    lock = open(f'/run/user/{os.getuid()}/panpak-heavy.lock', 'a+')
    end = time.monotonic() + wait
    while True:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            lock.seek(0)
            lock.truncate()
            lock.write(' '.join(sys.argv[1:])[:300])
            lock.flush()
            return lock
        except BlockingIOError:
            if time.monotonic() >= end:
                lock.seek(0)
                print(f'limits: another heavy command runs: {lock.read()}', file=sys.stderr)
                sys.exit(BUSY)
            time.sleep(1)


def inside(command):
    """In the scope, above the command: its status, or 125 when the kernel refused it a process or killed one for the memory, also if the command took no notice."""
    # Ctrl-C reaches the command by itself.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    status = subprocess.Popen(command, preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_DFL)).wait()
    group = own_cgroup()
    if value(group / 'pids.events', 'max') or value(group / 'memory.events', 'oom_kill'):
        return REACHED
    return status if status >= 0 else 128 - status


class Run:
    """The scope of the command and the ones beside it."""

    def __init__(self, unit):
        self.unit, self.own, self.before, self.beside = unit, None, scopes(), set()
        self.memory = self.tasks = self.child = 0

    def named(self):
        """What has the name of the scope of the command. It is that one when the command is in it: `systemd-run --scope` becomes the command, so it is there from the start, however
        many others come and go. Another one may have taken the name."""
        return list(MANAGER.glob(f'**/{self.unit}'))

    def look(self):
        """Find what is new; how much memory and how many processes everything has now."""
        reap(self.child)
        self.own = self.own or next((s for s in self.named() if self.child in programs(s) or of_ours(s, os.getpid())), None)
        new = {s for s in scopes() - self.before - self.beside - {self.own} if s.name != self.unit and of_ours(s, os.getpid())}
        self.beside |= new
        groups = self.groups()
        used = sum(value(g / 'memory.stat', 'anon') + value(g / 'memory.stat', 'shmem') + value(g / 'memory.swap.current') for g in groups) >> 20
        tasks = sum(value(g / 'pids.current') for g in groups)
        self.memory, self.tasks = max(self.memory, used), max(self.tasks, tasks)
        return used, tasks, bool(new)

    def groups(self):
        return [g for g in [self.own, *self.beside] if g]

    def end(self, ended):
        """Kill everything; `ended` says whether the command has. A program that dies may have started another in a scope of its own a moment before: look again until nothing new came for a second."""
        quiet, last = time.monotonic() + (1 if self.beside else 0), time.monotonic() + 10
        while True:
            if ended():
                self.child = 0
            _, tasks, new = self.look()
            kill(self.groups())
            now = time.monotonic()
            if new or tasks:
                quiet = max(quiet, now + (1 if self.beside else 0.05))
            if now >= last:
                print('limits: some programs do not end (stuck in the kernel?)', file=sys.stderr)
            if now >= min(quiet, last):
                return
            time.sleep(0.02)

    def left(self):
        """The scopes of Panpak that came during the run and are not surely of the command: they are left open."""
        beside = {s for s in scopes() - self.before - self.beside if s.name != self.unit}
        return sorted(s.name for s in beside.union([] if self.own else self.named()) if value(s / 'pids.current'))

    def __str__(self):
        return f'memory {self.memory} MB, processes {self.tasks}, scopes beside {len(self.beside)}'


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--memory', type=int, default=6144)
    p.add_argument('--swap', type=int, default=512)
    p.add_argument('--tasks', type=int, default=1024)
    p.add_argument('--seconds', type=int, default=1800)
    p.add_argument('--wait', type=int, default=0)
    p.add_argument('--reserve', type=int, default=4096)
    p.add_argument('--unit', default=f'panpak-heavy-{os.getpid()}.scope')
    p.add_argument('command', nargs='+')
    a = p.parse_args()
    if limited():
        os.execvp(a.command[0], a.command)
    lock = one_at_a_time(a.wait)
    memory = min(a.memory, available_mb() - a.reserve)
    if memory < min(a.memory, 512):
        print(f'limits: {available_mb()} MB of memory are free, and {a.reserve} stay for the programs of the person: not started', file=sys.stderr)
        sys.exit(BUSY)
    adopt()
    if next(MANAGER.glob(f'**/{a.unit}'), None):
        print(f'limits: {a.unit} is there already, and is not of this command: not started', file=sys.stderr)
        sys.exit(BUSY)
    run = Run(a.unit)
    # The systemd of the person, whatever runtime folder the command is given; the command gets the one it had.
    names = ('XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS')
    env = dict(os.environ, XDG_RUNTIME_DIR=f'/run/user/{os.getuid()}', DBUS_SESSION_BUS_ADDRESS=f'unix:path=/run/user/{os.getuid()}/bus', PANPAK_LIMITS_UNIT=a.unit)
    back = [w for k in names if k not in os.environ for w in ('-u', k)] + [f'{k}={os.environ[k]}' for k in names if k in os.environ]

    def told(sig, _):
        raise SystemExit(128 + sig)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, told)
    child, why, status = None, None, None
    try:
        child = subprocess.Popen(['systemd-run', '--user', '--scope', '--quiet', '--collect', f'--unit={run.unit}', '-p', f'MemoryMax={memory}M', '-p', f'MemorySwapMax={a.swap}M',
                                  '-p', f'TasksMax={a.tasks}', '-p', 'OOMPolicy=kill', '--', 'env', *back, sys.executable, '-I', os.path.abspath(__file__), '--inside', *a.command], env=env)
        run.child = child.pid
        began = time.monotonic()
        while child.poll() is None and not why:
            time.sleep(0.05)
            used, tasks, _ = run.look()
            if tasks > a.tasks or (run.own and value(run.own / 'pids.events', 'max')):
                why = f'{a.tasks} processes'
            elif used > memory + a.swap:
                why = f'{memory} MB of memory'
            elif available_mb() < a.reserve:
                why = f'less than {a.reserve} MB of memory free on the computer'
            elif time.monotonic() - began > a.seconds:
                why = f'{a.seconds} seconds'
        status = child.poll()
    except SystemExit:
        # Told to end: a command that got the signal too (Ctrl-C) has a moment to clean up.
        end = time.monotonic() + 1.5
        while child and child.poll() is None and time.monotonic() < end:
            time.sleep(0.05)
        raise
    finally:
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(sig, signal.SIG_IGN)
        run.end(lambda: not child or child.poll() is not None)
        if child and child.poll() is None:
            child.kill()
            child.wait()
        lock.close()
        # Also when this script was told to end.
        for name in run.left():
            with contextlib.suppress(OSError):  # the terminal may be gone
                print(f'limits: left open, not surely started by this command: {name}', file=sys.stderr)
    if not why and status in (REACHED, -signal.SIGKILL):
        why = f'{memory} MB of memory or {a.tasks} processes'
    if why:
        print(f'limits: LIMIT REACHED: {why}. What it started was killed. Highest seen: {run}', file=sys.stderr)
        sys.exit(REACHED)
    if os.environ.get('PANPAK_LIMITS_SAY'):
        print(f'limits: {run}', file=sys.stderr)
    sys.exit(status if status >= 0 else 128 - status)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--inside']:
        sys.exit(inside(sys.argv[2:]))
    if not shutil.which('systemd-run') or not MANAGER.exists():
        sys.exit('limits: this system has no systemd of the user: the command is not started without limits')
    main()
