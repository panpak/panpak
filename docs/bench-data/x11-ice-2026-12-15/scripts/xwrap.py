#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Wrapper for docs/bench-data/x11-ice-2026-12-15 (D-N6 b). Argument 1, the case: A = as Panpak starts the app today (x11 = true: no scope of
# abstract sockets); B = adds a Landlock layer with only the scope of abstract Unix sockets; C = B and DISPLAY in the form of a path
# (/tmp/.X11-unix/X<n>), as the stub would set it. Then it runs the rest of the arguments. Prints what it did on stderr.
import ctypes, os, re, sys

case, cmd = sys.argv[1], sys.argv[2:]
def say(k, v):
    print(f"xwrap {case}: {k}: {v}", file=sys.stderr, flush=True)

l = ctypes.CDLL(None, use_errno=True)
l.syscall.restype = ctypes.c_long
say("landlock ABI", l.syscall(444, None, ctypes.c_size_t(0), ctypes.c_uint32(1)))
say("DISPLAY it got", os.environ.get("DISPLAY"))
if case in ("B", "C"):
    class Attr(ctypes.Structure):
        _fields_ = [("fs", ctypes.c_uint64), ("net", ctypes.c_uint64), ("scoped", ctypes.c_uint64)]
    a = Attr(0, 0, 1)
    fd = l.syscall(444, ctypes.byref(a), ctypes.c_size_t(ctypes.sizeof(a)), ctypes.c_uint32(0))
    if fd < 0:
        say("scope", f"create_ruleset errno {ctypes.get_errno()}"); sys.exit(97)
    if l.prctl(38, 1, 0, 0, 0) != 0:
        say("scope", f"no_new_privs errno {ctypes.get_errno()}"); sys.exit(97)
    r = l.syscall(446, ctypes.c_int(fd), ctypes.c_uint32(0))
    if r != 0:
        say("scope", f"restrict_self errno {ctypes.get_errno()}"); sys.exit(97)
    say("scope", "Landlock scope of abstract Unix sockets on")
if case == "C":
    m = re.fullmatch(r":(\d+)(\.\d+)?", os.environ.get("DISPLAY", ""))
    if not m:
        say("DISPLAY", "not of the form :N, unchanged")
    else:
        os.environ["DISPLAY"] = f"/tmp/.X11-unix/X{m.group(1)}"
        say("DISPLAY set to", os.environ["DISPLAY"] + f" (exists here: {os.path.exists(os.environ['DISPLAY'])})")
say("exec", " ".join(cmd))
os.execvp(cmd[0], cmd)
