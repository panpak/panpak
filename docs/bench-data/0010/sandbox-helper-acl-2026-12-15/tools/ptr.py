# SPDX-License-Identifier: MIT OR Apache-2.0
# Ptrace tests against sgcheck, run by the account under test: (1) PTRACE_TRACEME then exec; (2) PTRACE_ATTACH to a running child.
import ctypes, os, sys, time, signal
libc = ctypes.CDLL(None, use_errno=True)
P = sys.argv[1]
pid = os.fork()
if pid == 0:
    libc.ptrace(0, 0, None, None)          # PTRACE_TRACEME
    os.execv(P, [P])
os.waitpid(pid, 0)                          # stopped at exec
libc.ptrace(7, pid, None, None)             # PTRACE_CONT
_, st = os.waitpid(pid, 0)
print('traceme+exec: sgcheck exit', os.waitstatus_to_exitcode(st), flush=True)
pid = os.fork()
if pid == 0:
    os.execv(P, [P, 'sleep', '3'])
time.sleep(1)
r = libc.ptrace(16, pid, None, None)        # PTRACE_ATTACH
print('attach to running sgcheck:', r, os.strerror(ctypes.get_errno()) if r else 'attached', flush=True)
if r == 0:
    libc.ptrace(17, pid, None, None)        # PTRACE_DETACH
os.waitpid(pid, 0)
