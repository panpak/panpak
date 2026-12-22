#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# docs/bench-data/libxcb-path-2026-12-19: does the libxcb of this system reach the X server through the path socket when Landlock scopes abstract Unix
# sockets? Calls xcb_connect of the system's libxcb.so.1 directly (no program of an app), for each form of DISPLAY, in a child process
# without and with the scope. Also: the version of the package, the file of the library, and how many times the bytes "unix:" are in it.
import ctypes, ctypes.util, os, subprocess, sys

FORMS = [":0", "unix:0", "/tmp/.X11-unix/X0", "unix:/tmp/.X11-unix/X0"]
ERR = {0: "connected", 1: "XCB_CONN_ERROR (socket)", 2: "ext not supported", 3: "mem", 4: "req len",
       5: "XCB_CONN_CLOSED_PARSE_ERR (display not parsed)", 6: "invalid screen", 7: "fd passing"}

def child(form, scoped):
    l = ctypes.CDLL(None, use_errno=True)
    l.syscall.restype = ctypes.c_long
    if scoped:
        class Attr(ctypes.Structure):
            _fields_ = [("fs", ctypes.c_uint64), ("net", ctypes.c_uint64), ("scoped", ctypes.c_uint64)]
        a = Attr(0, 0, 1)
        fd = l.syscall(444, ctypes.byref(a), ctypes.c_size_t(ctypes.sizeof(a)), ctypes.c_uint32(0))
        if fd < 0 or l.prctl(38, 1, 0, 0, 0) != 0 or l.syscall(446, ctypes.c_int(fd), ctypes.c_uint32(0)) != 0:
            print(f"scope could not be set: errno {ctypes.get_errno()}"); sys.exit(97)
    x = ctypes.CDLL("libxcb.so.1")
    x.xcb_connect.restype = ctypes.c_void_p
    x.xcb_connect.argtypes = [ctypes.c_char_p, ctypes.c_void_p]
    x.xcb_connection_has_error.argtypes = [ctypes.c_void_p]
    c = x.xcb_connect(form.encode(), None)
    e = x.xcb_connection_has_error(c)
    print(ERR.get(e, f"error {e}"))

if len(sys.argv) == 3:
    child(sys.argv[1], sys.argv[2] == "1"); sys.exit(0)

l = ctypes.CDLL(None); l.syscall.restype = ctypes.c_long
print("kernel:", os.uname().release, "| landlock ABI:", l.syscall(444, None, ctypes.c_size_t(0), ctypes.c_uint32(1)))
for q in (["dpkg-query", "-W", "-f", "${Package} ${Version}\n", "libxcb1"], ["rpm", "-q", "libxcb"]):
    try:
        r = subprocess.run(q, capture_output=True, text=True)
        if r.returncode == 0: print("package:", r.stdout.strip())
    except FileNotFoundError:
        pass
ctypes.CDLL("libxcb.so.1")
lib = next(line.split()[-1] for line in open("/proc/self/maps") if "libxcb.so.1" in line)
real = os.path.realpath(lib)
data = open(real, "rb").read()
print(f"library: {lib} -> {real}, {len(data)} bytes, 'unix:' {data.count(b'unix:')} time(s), 'unix:' NUL-ended {data.count(bytes([0])+b'unix:'+bytes([0]))} time(s)")
print("DISPLAY of the session:", os.environ.get("DISPLAY"), "| /tmp/.X11-unix:", sorted(os.listdir("/tmp/.X11-unix")) if os.path.isdir("/tmp/.X11-unix") else "none")
print("abstract X sockets listening:", sorted({ln.split()[-1] for ln in open("/proc/net/unix") if ln.split()[-1].startswith("@/tmp/.X11-unix")}))
for form in FORMS:
    row = []
    for scoped in (False, True):
        r = subprocess.run([sys.executable, "-I", os.path.abspath(__file__), form, "1" if scoped else "0"], capture_output=True, text=True, timeout=20)
        row.append((r.stdout.strip() or r.stderr.strip()[-120:]))
    print(f"DISPLAY={form!r:28} without scope: {row[0]:45} with scope: {row[1]}")
