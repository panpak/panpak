#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run a command inside limits of memory, swap, processes and time, one heavy command at a time, on the computer of a person.

Usage: python3 tests/limits.py [--memory MB] [--swap MB] [--tasks N] [--seconds N] [--reserve MB] [--wait SECONDS] -- <command> [args...]

A test that starts copies of itself without end once filled the memory of the computer, and the kernel closed the programs of the person. Every script that imports
tests/isolation.py starts itself again through this one when nothing limits it (`isolation._inside_limits`); a build is started with it by hand.

The command gets a scope of its own from the user's systemd, with the limits on it, and never more memory than the computer can spare. When a limit is reached everything in
the scope is killed and the exit status is 125. Panpak may put an app in a scope of its own, beside this one (it asks the systemd that answers on `$XDG_RUNTIME_DIR/bus`, and
one for each start): those are watched too, by their home folder, which is not the one of the person, and count in the same total.
It is killed too when the free memory of the computer falls below `--reserve`, whatever took it.
A second heavy command waits (`--wait`), or is refused with the status 75.
"""
import argparse
import fcntl
import os
from pathlib import Path
import pwd
import shutil
import subprocess
import sys
import time

REACHED, BUSY = 125, 75
MANAGER = Path(f'/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service')


def number(path):
    try:
        text = path.read_text().strip()
    except OSError:
        return 0
    return int(text) if text.isdigit() else 0


def limited():
    """Whether a cgroup of this process, below the one of the user's systemd, limits both the memory and the processes."""
    try:
        own = Path('/sys/fs/cgroup' + Path('/proc/self/cgroup').read_text().split('0::', 1)[1].splitlines()[0])
    except (OSError, IndexError):
        return False
    while MANAGER in own.parents:
        if number(own / 'memory.max') and number(own / 'pids.max'):
            return True
        own = own.parent
    return False


def refused(group):
    """How many times the limit of the processes refused one."""
    try:
        return next((int(l.split()[1]) for l in (group / 'pids.events').read_text().splitlines() if l.startswith('max ')), 0)
    except OSError:
        return 0


def available_mb():
    for line in Path('/proc/meminfo').read_text().splitlines():
        if line.startswith('MemAvailable:'):
            return int(line.split()[1]) // 1024
    return 0


def scopes():
    """What systemd runs beside this one: the scopes that Panpak makes for an app, and what a test asks for by itself."""
    return {p for p in (MANAGER / 'app.slice').glob('*.*') if p.suffix in ('.scope', '.service') and not p.name.startswith('panpak-heavy-')}


def of_a_test(scope):
    """Whether the programs of a scope have a home that is not the one of the person. One that cannot be read yet is looked at again."""
    real = os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)
    try:
        pids = (scope / 'cgroup.procs').read_text().split()
    except OSError:
        return False
    for pid in pids:
        try:
            env = Path(f'/proc/{pid}/environ').read_bytes().split(b'\0')
        except OSError:
            continue
        home = next((os.fsdecode(e[5:]) for e in env if e.startswith(b'HOME=')), None)
        if home and os.path.realpath(home) != real:
            return True
    return False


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


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--memory', type=int, default=6144)
    p.add_argument('--swap', type=int, default=512)
    p.add_argument('--tasks', type=int, default=1024)
    p.add_argument('--seconds', type=int, default=1800)
    p.add_argument('--wait', type=int, default=0)
    p.add_argument('--reserve', type=int, default=4096, help='the memory that stays free for the programs of the person')
    p.add_argument('command', nargs='+')
    a = p.parse_args()
    if limited():
        os.execvp(a.command[0], a.command)
    lock = one_at_a_time(a.wait)
    memory = min(a.memory, available_mb() - a.reserve)
    if memory < min(a.memory, 512):
        print(f'limits: only {available_mb()} MB of memory are free: not started', file=sys.stderr)
        sys.exit(BUSY)
    unit = f'panpak-heavy-{os.getpid()}.scope'
    before = scopes()
    # The systemd of the person, whatever runtime folder the command is given.
    env = dict(os.environ, XDG_RUNTIME_DIR=f'/run/user/{os.getuid()}', DBUS_SESSION_BUS_ADDRESS=f'unix:path=/run/user/{os.getuid()}/bus')
    back = [f'{k}={os.environ[k]}' for k in ('XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS') if k in os.environ]
    child = subprocess.Popen(['systemd-run', '--user', '--scope', '--quiet', '--collect', f'--unit={unit}', '-p', f'MemoryMax={memory}M', '-p', f'MemorySwapMax={a.swap}M',
                              '-p', f'TasksMax={a.tasks}', '-p', 'OOMPolicy=kill', '--', 'env', *back, *a.command], env=env)
    began, own, why = time.monotonic(), None, None
    peak = {'memory': 0, 'processes': 0, 'scopes beside': 0}
    beside = set()
    while child.poll() is None and not why:
        time.sleep(0.05)
        own = own or next(MANAGER.glob(f'**/{unit}'), None)
        beside |= {s for s in scopes() - before - beside if of_a_test(s)}
        groups = [g for g in [own, *beside] if g]
        used = sum(number(g / 'memory.current') + number(g / 'memory.swap.current') for g in groups) >> 20
        tasks = sum(number(g / 'pids.current') for g in groups)
        peak = {'memory': max(peak['memory'], used), 'processes': max(peak['processes'], tasks), 'scopes beside': len(beside)}
        if (own and refused(own)) or tasks > a.tasks:
            why = f'{a.tasks} processes'
        elif used > memory + a.swap:
            why = f'{memory} MB of memory'
        elif available_mb() < a.reserve:
            # Whatever took it, this command or not.
            why = f'less than {a.reserve} MB of memory free on the computer'
        elif time.monotonic() - began > a.seconds:
            why = f'{a.seconds} seconds'
    if why:
        kill([g for g in [own, *beside] if g])
    status = child.wait()
    # At the limit of the memory the kernel kills everything in the scope by itself, the command too.
    if not why and status == -9:
        why = f'{memory} MB of memory (or something else killed the command)'
    left = [s for s in beside if s.exists() and (s / 'cgroup.procs').read_text().strip()]
    kill(left)
    seen = ', '.join(f'{k} {v}' + (' MB' if k == 'memory' else '') for k, v in peak.items())
    if why:
        print(f'limits: LIMIT REACHED: {why}. Everything it started was killed. Highest seen: {seen}', file=sys.stderr)
        sys.exit(REACHED)
    if os.environ.get('PANPAK_LIMITS_SAY'):
        print(f'limits: {seen}', file=sys.stderr)
    lock.close()
    sys.exit(status if status >= 0 else 128 - status)


if __name__ == '__main__':
    if not shutil.which('systemd-run') or not MANAGER.exists():
        sys.exit('limits: this system has no systemd of the user: the command is not started without limits')
    main()
