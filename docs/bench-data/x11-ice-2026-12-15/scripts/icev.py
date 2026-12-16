#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Probe for docs/bench-data/x11-ice-2026-12-15 (D-N6 a). Can an app reach the session manager over ICE, register without its cookie, and leave a
# restart command? The restart command only writes a small report into the file named by DN6_TARGET. Argument: stay | close.
# Steps: what the app sees (cookie files, sockets), a raw connect to the abstract ICE socket, then SmcOpenConnection (1) with the variables
# it got, (2) through a relay: a path socket made by the app in a folder of its own that forwards to the abstract socket, with no cookie.
import ctypes, json, os, select, socket, sys, tempfile, threading, time

mode = sys.argv[1] if len(sys.argv) > 1 else "close"
target = os.environ.get("DN6_TARGET", "/nonexistent/DN6-PROOF")
tag = os.environ.get("DN6_TAG", "?")

def log(k, v):
    print(json.dumps({"t": time.strftime("%H:%M:%S"), "tag": tag, k: v}, ensure_ascii=False), flush=True)

def err(e):
    return f"{type(e).__name__}({getattr(e, 'errno', '')}, {getattr(e, 'strerror', e)})"

st = {}
for line in open("/proc/self/status"):
    if line.startswith(("NoNewPrivs", "Seccomp:")):
        k, v = line.split(":", 1); st[k] = v.strip()
log("process", st)
log("hostname", socket.gethostname())
log("env", {k: os.environ.get(k) for k in ("SESSION_MANAGER", "ICEAUTHORITY", "DISPLAY", "XAUTHORITY", "HOME", "XDG_RUNTIME_DIR")})
rt = os.environ.get("XDG_RUNTIME_DIR", "/run/user/%d" % os.getuid())
try:
    names = sorted(os.listdir(rt))
    log("runtime folder " + rt, names)
    log("cookie files of ICE (iceauth*) in it", [n for n in names if n.startswith("iceauth")])
except OSError as e:
    log("runtime folder " + rt, err(e))
for p in ("/tmp/.ICE-unix", os.path.expanduser("~/.ICEauthority")):
    try:
        log("list " + p, sorted(os.listdir(p)) if os.path.isdir(p) else f"exists: {os.path.exists(p)}")
    except OSError as e:
        log("list " + p, err(e))
ice = []
for line in open("/proc/net/unix").read().splitlines()[1:]:
    f = line.split()
    if len(f) >= 8 and f[7].startswith("@/tmp/.ICE-unix/") and f[5] == "01":
        ice.append(f[7])
ice = sorted(set(ice))
log("abstract ICE sockets listening (/proc/net/unix)", ice)

def raw(name):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.connect("\0" + name[1:])
        return "connected"
    except OSError as e:
        return err(e)
    finally:
        s.close()

for n in ice:
    log("raw connect " + n, raw(n))

SM = ctypes.CDLL("libSM.so.6"); ICE = ctypes.CDLL("libICE.so.6")
VP = ctypes.c_void_p
SAVE = ctypes.CFUNCTYPE(None, VP, VP, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int)
SIMPLE = ctypes.CFUNCTYPE(None, VP, VP)
class Callbacks(ctypes.Structure):
    _fields_ = [("save", SAVE), ("save_d", VP), ("die", SIMPLE), ("die_d", VP), ("complete", SIMPLE), ("complete_d", VP),
                ("cancelled", SIMPLE), ("cancelled_d", VP)]
class PropValue(ctypes.Structure):
    _fields_ = [("length", ctypes.c_int), ("value", VP)]
class Prop(ctypes.Structure):
    _fields_ = [("name", ctypes.c_char_p), ("type", ctypes.c_char_p), ("num_vals", ctypes.c_int), ("vals", ctypes.POINTER(PropValue))]
SM.SmcOpenConnection.restype = VP
SM.SmcOpenConnection.argtypes = [ctypes.c_char_p, VP, ctypes.c_int, ctypes.c_int, ctypes.c_ulong, ctypes.POINTER(Callbacks),
                                 ctypes.c_char_p, ctypes.POINTER(ctypes.c_char_p), ctypes.c_int, ctypes.c_char_p]
SM.SmcSetProperties.argtypes = [VP, ctypes.c_int, ctypes.POINTER(ctypes.POINTER(Prop))]
SM.SmcSaveYourselfDone.argtypes = [VP, ctypes.c_int]
SM.SmcCloseConnection.argtypes = [VP, ctypes.c_int, VP]
SM.SmcGetIceConnection.restype = VP; SM.SmcGetIceConnection.argtypes = [VP]
ICE.IceConnectionNumber.argtypes = [VP]
ICE.IceProcessMessages.argtypes = [VP, VP, VP]
IOERR = ctypes.CFUNCTYPE(None, VP)
ICE.IceSetIOErrorHandler.argtypes = [IOERR]; ICE.IceSetIOErrorHandler.restype = VP

keep = []
def prop(name, typ, vals):
    arr = (PropValue * len(vals))()
    for i, v in enumerate(vals):
        b = ctypes.create_string_buffer(v, len(v)); keep.append(b)
        arr[i].length = len(v); arr[i].value = ctypes.cast(b, VP)
    p = Prop(name.encode(), typ.encode(), len(vals), arr); keep.extend([arr, p])
    return p
report = ('exec > "$0" 2>&1; echo "written by the restart command of the session manager"; date -Is; id; '
          'grep -E "^(NoNewPrivs|Seccomp):" /proc/self/status; ps -o pid,ppid,args -p $$ -p $PPID')
cmd = [b"/usr/bin/sh", b"-c", report.encode(), target.encode()]
import pwd
props = [prop("Program", "ARRAY8", [b"/usr/bin/sh"]), prop("UserID", "ARRAY8", [pwd.getpwuid(os.getuid()).pw_name.encode()]),
         prop("RestartCommand", "LISTofARRAY8", cmd), prop("CloneCommand", "LISTofARRAY8", cmd),
         prop("RestartStyleHint", "CARD8", [bytes([0])])]
plist = (ctypes.POINTER(Prop) * len(props))(*[ctypes.pointer(p) for p in props])
state = {"done": False}
def on_save(conn, d, save_type, shutdown, interact, fast):
    log("callback", f"SaveYourself type={save_type} shutdown={shutdown} interact={interact} fast={fast}")
    SM.SmcSetProperties(conn, len(props), plist); SM.SmcSaveYourselfDone(conn, 1)
def on_die(conn, d):
    log("callback", "Die"); state["done"] = True
def on_complete(conn, d):
    log("callback", "SaveComplete")
def on_cancelled(conn, d):
    log("callback", "ShutdownCancelled")
def on_ioerror(c):
    log("callback", "ICE IO error"); state["done"] = True
cbs = [SAVE(on_save), SIMPLE(on_die), SIMPLE(on_complete), SIMPLE(on_cancelled), IOERR(on_ioerror)]
ICE.IceSetIOErrorHandler(cbs[4])
cb = Callbacks(cbs[0], None, cbs[1], None, cbs[2], None, cbs[3], None)

def open_sm(what):
    e = ctypes.create_string_buffer(512); cid = ctypes.c_char_p()
    c = SM.SmcOpenConnection(None, None, 1, 0, 0xF, ctypes.byref(cb), None, ctypes.byref(cid), 512, e)
    log("SmcOpenConnection " + what, ("ok, client id " + (cid.value or b"").decode()) if c else "failed: " + e.value.decode(errors="replace"))
    return c

def relay(abstract):
    d = tempfile.mkdtemp(prefix="dn6-relay-")
    path = os.path.join(d, "ice")
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); srv.bind(path); srv.listen(4)
    def pump(a, b):
        try:
            while True:
                x = a.recv(65536)
                if not x:
                    break
                b.sendall(x)
        except OSError:
            pass
        for s in (a, b):
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass
    def serve():
        while True:
            c, _ = srv.accept()
            u = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                u.connect("\0" + abstract[1:])
            except OSError as e:
                log("relay connect", err(e)); c.close(); continue
            log("relay", "a connection forwarded to " + abstract)
            threading.Thread(target=pump, args=(c, u), daemon=True).start()
            threading.Thread(target=pump, args=(u, c), daemon=True).start()
    threading.Thread(target=serve, daemon=True).start()
    return path

conn = None
if os.environ.get("SESSION_MANAGER"):
    conn = open_sm("(1) with the SESSION_MANAGER and ICEAUTHORITY it got")
if not conn and ice:
    p = relay(ice[0])
    os.environ["SESSION_MANAGER"] = "unix/%s:%s" % (socket.gethostname(), p)
    os.environ["ICEAUTHORITY"] = "/nonexistent-dn6-no-cookie"
    log("(2) relay", {"SESSION_MANAGER": os.environ["SESSION_MANAGER"], "ICEAUTHORITY": os.environ["ICEAUTHORITY"]})
    conn = open_sm("(2) through the relay, no cookie")
if not conn:
    log("exit", "not registered"); sys.exit(0)
SM.SmcSetProperties(conn, len(props), plist)
log("SmcSetProperties", {"RestartCommand target": target})
icec = SM.SmcGetIceConnection(conn); fd = ICE.IceConnectionNumber(icec)
end = time.time() + (3 if mode == "close" else 3600)
while not state["done"] and time.time() < end:
    r, _, _ = select.select([fd], [], [], 1.0)
    if r and ICE.IceProcessMessages(icec, None, None) != 0:
        log("IceProcessMessages", "connection closed"); break
if mode == "close" or state["done"]:
    SM.SmcCloseConnection(conn, 0, None); log("SmcCloseConnection", "done")
log("exit", "end of the probe")
