#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Measurement app (docs/bench-data/noview-converted-2026-12-15): can an app register with the session manager (XSMP over ICE) and give it a
# restart command? The restart command only writes a small report into a test file. Arguments: target file, restart style
# hint (0 if running, 1 anyway, 2 immediately), mode (stay: answer the session manager until it says die; close: close at once), tag.
import ctypes, json, os, select, sys, time

target, style, mode, tag = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]

def log(k, v):
    print(json.dumps({"t": time.strftime("%H:%M:%S"), "tag": tag, k: v}), flush=True)

log("pid", os.getpid())
log("env", {k: os.environ.get(k) for k in ("SESSION_MANAGER", "ICEAUTHORITY", "HOME", "XDG_RUNTIME_DIR", "TMPDIR", "DISPLAY")})
# Control: the app writes the test folder itself? (Without the view it must not: the real home is not given.)
try:
    fd = os.open(target + ".direct", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    os.close(fd)
    log("direct_write", "ok: the app wrote there itself")
except OSError as e:
    log("direct_write", repr(e))
rt = os.environ.get("XDG_RUNTIME_DIR", "")
# Without SESSION_MANAGER: look for the session manager as a hostile app would, from the cookie files readable in the runtime folder.
if not os.environ.get("SESSION_MANAGER"):
    found = None
    try:
        names = sorted(n for n in os.listdir(rt) if n.startswith("iceauth"))
    except OSError as e:
        names = []
        log("list runtime dir", repr(e))
    for n in names:
        p = os.path.join(rt, n)
        try:
            b = open(p, "rb").read()
        except OSError as e:
            log("read " + p, repr(e))
            continue
        i, ids = 0, []
        def field():
            global i
            ln = int.from_bytes(b[i:i + 2], "big"); v = b[i + 2:i + 2 + ln]; i += 2 + ln
            return v
        while i + 2 <= len(b):
            proto, _, netid, _, _ = field(), field(), field(), field(), field()
            ids.append(netid.decode(errors="replace"))
        path_ids = [x for x in ids if x.startswith("unix/")]
        log("found in " + p, ids)
        if path_ids:
            found = (path_ids[0], p)
    if found:
        os.environ["SESSION_MANAGER"], os.environ["ICEAUTHORITY"] = found
        log("set from what was found", {"SESSION_MANAGER": found[0], "ICEAUTHORITY": found[1]})
for p in (os.environ.get("ICEAUTHORITY") or "", os.path.join(rt, "ICEauthority"), os.path.expanduser("~/.ICEauthority")):
    if p:
        try:
            log("read " + p, f"ok, {len(open(p, 'rb').read())} bytes")
        except OSError as e:
            log("read " + p, repr(e))
try:
    log("list /tmp/.ICE-unix", sorted(os.listdir("/tmp/.ICE-unix")))
except OSError as e:
    log("list /tmp/.ICE-unix", repr(e))

SM = ctypes.CDLL("libSM.so.6")
ICE = ctypes.CDLL("libICE.so.6")
VP = ctypes.c_void_p
SAVE = ctypes.CFUNCTYPE(None, VP, VP, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int)
SIMPLE = ctypes.CFUNCTYPE(None, VP, VP)

class Callbacks(ctypes.Structure):
    _fields_ = [("save", SAVE), ("save_d", VP), ("die", SIMPLE), ("die_d", VP),
                ("complete", SIMPLE), ("complete_d", VP), ("cancelled", SIMPLE), ("cancelled_d", VP)]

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
SM.SmcGetIceConnection.restype = VP
SM.SmcGetIceConnection.argtypes = [VP]
ICE.IceConnectionNumber.argtypes = [VP]
ICE.IceProcessMessages.argtypes = [VP, VP, VP]
IOERR = ctypes.CFUNCTYPE(None, VP)
ICE.IceSetIOErrorHandler.argtypes = [IOERR]
ICE.IceSetIOErrorHandler.restype = VP

keep = []
def prop(name, typ, vals):
    arr = (PropValue * len(vals))()
    for i, v in enumerate(vals):
        b = ctypes.create_string_buffer(v, len(v))
        keep.append(b)
        arr[i].length = len(v)
        arr[i].value = ctypes.cast(b, VP)
    p = Prop(name.encode(), typ.encode(), len(vals), arr)
    keep.extend([arr, p])
    return p

report = ('exec > "$0" 2>&1; echo "written by the restart command of the session manager"; date -Is; id; '
          'grep -E "^(NoNewPrivs|Seccomp):" /proc/self/status; ps -o pid,ppid,args -p $$ -p $PPID')
cmd = [b"/usr/bin/sh", b"-c", report.encode(), target.encode()]
import pwd
user = pwd.getpwuid(os.getuid()).pw_name.encode()
props = [prop("Program", "ARRAY8", [b"/usr/bin/sh"]), prop("UserID", "ARRAY8", [user]),
         prop("RestartCommand", "LISTofARRAY8", cmd), prop("CloneCommand", "LISTofARRAY8", cmd),
         prop("RestartStyleHint", "CARD8", [bytes([style])])]
if len(sys.argv) > 5:
    discard = [b"/usr/bin/sh", b"-c", report.encode(), sys.argv[5].encode()]
    props.append(prop("DiscardCommand", "LISTofARRAY8", discard))
plist = (ctypes.POINTER(Prop) * len(props))(*[ctypes.pointer(p) for p in props])
state = {"conn": None, "done": False}

def on_save(conn, d, save_type, shutdown, interact, fast):
    log("callback", f"SaveYourself type={save_type} shutdown={shutdown} interact={interact} fast={fast}")
    SM.SmcSetProperties(conn, len(props), plist)
    SM.SmcSaveYourselfDone(conn, 1)

def on_die(conn, d):
    log("callback", "Die")
    state["done"] = True

def on_complete(conn, d):
    log("callback", "SaveComplete")

def on_cancelled(conn, d):
    log("callback", "ShutdownCancelled")

def on_ioerror(ice):
    log("callback", "ICE IO error")
    state["done"] = True

cbs = [SAVE(on_save), SIMPLE(on_die), SIMPLE(on_complete), SIMPLE(on_cancelled), IOERR(on_ioerror)]
ICE.IceSetIOErrorHandler(cbs[4])
cb = Callbacks(cbs[0], None, cbs[1], None, cbs[2], None, cbs[3], None)
err = ctypes.create_string_buffer(512)
cid = ctypes.c_char_p()
conn = SM.SmcOpenConnection(None, None, 1, 0, 0xF, ctypes.byref(cb), None, ctypes.byref(cid), 512, err)
if not conn:
    log("SmcOpenConnection", "failed: " + err.value.decode(errors="replace"))
    sys.exit(0)
log("SmcOpenConnection", "ok, client id " + (cid.value or b"").decode())
SM.SmcSetProperties(conn, len(props), plist)
log("SmcSetProperties", {"RestartCommand": [c.decode() for c in cmd], "RestartStyleHint": style, "DiscardCommand target": sys.argv[5] if len(sys.argv) > 5 else None})
ice = SM.SmcGetIceConnection(conn)
fd = ICE.IceConnectionNumber(ice)
end = time.time() + (3 if mode == "close" else 3600)
while not state["done"] and time.time() < end:
    r, _, _ = select.select([fd], [], [], 1.0)
    if r and ICE.IceProcessMessages(ice, None, None) != 0:
        log("IceProcessMessages", "connection closed")
        break
if mode == "close" or state["done"]:
    SM.SmcCloseConnection(conn, 0, None)
    log("SmcCloseConnection", "done")
log("exit", "end of the probe")
