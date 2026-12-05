#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Where the time of an update goes: runs a command, stamps every line it prints (stdout and stderr together) with the time since the start, and every 50 ms records
the bytes received by the network interface, the CPU time (user, system) and the bytes written to disk by the command and every process born from it, and the
I/O wait of the machine. Usage: phases.py <out.json> -- <command ...>"""
import json, os, re, subprocess, sys, threading, time
from pathlib import Path

out = sys.argv[1]
cmd = sys.argv[sys.argv.index('--') + 1:]
TICK = os.sysconf('SC_CLK_TCK')
dev = re.search(r'dev (\S+)', subprocess.run(['ip', '-o', 'route', 'get', '1.1.1.1'], capture_output=True, text=True, env=dict(os.environ, LC_ALL='C')).stdout).group(1)


def rx():
    return int(Path(f'/sys/class/net/{dev}/statistics/rx_bytes').read_text())


def iowait():
    f = Path('/proc/stat').read_text().split('\n')[0].split()
    return int(f[5]) / TICK


def tree(root):
    kids = {}
    for p in os.listdir('/proc'):
        if p.isdigit():
            try:
                st = Path(f'/proc/{p}/stat').read_text()
                kids.setdefault(int(st.rsplit(')', 1)[1].split()[1]), []).append(int(p))
            except (OSError, IndexError, ValueError):
                pass
    out, todo = [], [root]
    while todo:
        p = todo.pop()
        out.append(p)
        todo += kids.get(p, [])
    return out


seen = {}  # pid -> (cpu_user, cpu_sys, write_bytes, comm, ppid): the last values seen, kept after the process ends
# `/proc/<pid>/io` of a process also counts the I/O of the children it has reaped: an ended process whose parent is counted too is left out of the bytes
# written (its parent holds them once it has reaped it), or they would be counted twice. CPU (utime, stime of the process itself) has no such sum.


def sample(root):
    for p in tree(root):
        try:
            st = Path(f'/proc/{p}/stat').read_text()
            f = st.rsplit(')', 1)[1].split()
            comm = st[st.index('(') + 1:st.rindex(')')]
            io = dict(l.split(': ') for l in Path(f'/proc/{p}/io').read_text().splitlines())
            seen[p] = (int(f[11]) / TICK, int(f[12]) / TICK, int(io['write_bytes']), comm, int(f[1]))
        except (OSError, IndexError, ValueError, KeyError):
            pass
    u = sum(v[0] for v in seen.values())
    s = sum(v[1] for v in seen.values())
    alive = set(tree(root))
    w = sum(v[2] for q, v in seen.items() if q in alive or v[4] not in seen)
    return u, s, w


t0 = time.monotonic()
rx0, io0 = rx(), iowait()
p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
lines, samples = [], []


def reader():
    for l in p.stdout:
        lines.append({'t': round(time.monotonic() - t0, 3), 'line': l.rstrip('\n')[:400]})


th = threading.Thread(target=reader)
th.start()
while p.poll() is None:
    u, s, w = sample(p.pid)
    samples.append({'t': round(time.monotonic() - t0, 3), 'rx': rx() - rx0, 'cpu_user': round(u, 2), 'cpu_sys': round(s, 2), 'written': w, 'iowait': round(iowait() - io0, 2)})
    time.sleep(0.05)
th.join()
wall = time.monotonic() - t0
by_comm = {}
for q, v in seen.items():
    c = by_comm.setdefault(v[3], [0.0, 0.0, 0])
    c[0] += v[0]; c[1] += v[1]
    c[2] += v[2] if v[4] not in seen else 0  # an ended child of a counted process: its parent holds its bytes
Path(out).write_text(json.dumps({'cmd': cmd, 'rc': p.returncode, 'wall': round(wall, 3), 'rx': rx() - rx0, 'lines': lines, 'samples': samples,
                                 'by_comm': {k: {'cpu_user': round(a, 2), 'cpu_sys': round(b, 2), 'written': w} for k, (a, b, w) in by_comm.items()}}))
for l in lines:
    print(l['line'])
sys.exit(p.returncode)
