#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The private bus of an app (step 13p), end to end, against the real stub and the real sandbox.

Usage: python3 tests/privbus.py [work-directory]
       python3 tests/privbus.py --rawlat out.csv [work-directory]   (only the round trip of a Ping, with and without the layer; see docs/PRIVATE-BUS.md)
Build the release for the tests first, with the feature that reads fake programs (`fake_programs.RELEASE_BUILD`). Everything runs in a private session (tests/dbus_lab.py): a bus of
its own, the real xdg-desktop-portal, a fake backend, an isolated HOME. The only thing outside is the transient systemd scope of each start.

Regression tests of the findings of docs/SOURCE-BUILD.md section 4 and docs/PRIVATE-BUS.md:
  A    an app calls a name that a native process owns                        -> refused, the native process saw nothing
  B    an app owns the name of a native app that is not running              -> nobody outside reaches it, it gets nothing
  C    an app calls the name of a native program that the bus could start    -> refused, nothing started outside the sandbox
  F22  a native single-instance program (a GApplication) owns the app's id   -> the copy in the sandbox is a primary instance, not a remote of the native one
  F23  the copy is running and the native program starts                     -> the native program owns the id on the real bus, nothing reaches the copy
  F11  an app owns its own id with nothing declared                          -> it gets it
  S    two launches of the same app share one router                         -> the second finds the first (this FAILS with one router for each start)
  I    the portal knows every copy as panpak.<id>, also after the first copy ended, and answers reach the copy that asked
  L    a link goes to the opener and the app is told what happened
  M    a media player name gets one alias on the host bus; nothing else of the family
  R    the app cannot register another identity with the portal
  D    the file dialog: open, close, save and a refused link, through the real portal and its document folder
  X    the accessibility bus is filtered: the app is found by a screen reader, cannot read or command the other applications
  K    printing: the print socket passes the requests that print, answers the others, and tells the app at once when there is no cupsd
"""
import json
import signal
import socket
import os
import pwd
import resource
from pathlib import Path
import shutil
import tempfile
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
# The release build that reads a folder of fake programs: the opener of addresses gets a fake xdg-open.
BIN = fake_programs.require(fake_programs.RELEASE)
import dbus_lab  # noqa: E402
import isolation  # noqa: E402

N = 'org.keepassxc.KeePassXC'

PROBE = r'''#!/usr/bin/python3
import json, os, sys, time
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
mode, name = sys.argv[1], sys.argv[2]
secs = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0
out = os.path.join(os.environ["XDG_DATA_HOME"], "probe-%s.json" % mode)
res = {}
def done():
    with open(out, "w") as f:
        json.dump(res, f)
if mode == "print":
    # The print socket of the view (permission printing): what an app with libcups would send, and some that it must not.
    import socket
    SOCK = "/run/cups/cups.sock"
    res["exists"] = os.path.exists(SOCK)
    res["cups_server"] = os.environ.get("CUPS_SERVER", "")
    def attr(tag, name, value):
        return bytes([tag]) + len(name).to_bytes(2, "big") + name + len(value).to_bytes(2, "big") + value
    def ipp(op, attrs=b""):
        return bytes([2, 0]) + op.to_bytes(2, "big") + bytes([0, 0, 0, 9, 1]) + attrs + bytes([3])
    def post(path, op, extra="", attrs=b""):
        body = ipp(op, attrs)
        return ("POST %s HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: %d\r\n%s\r\n" % (path, len(body), extra)).encode() + body
    def conn():
        c = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        c.settimeout(10)
        c.connect(SOCK)
        return c
    def answer(c):
        buf, interim = b"", []
        while True:
            while b"\r\n\r\n" not in buf:
                d = c.recv(4096)
                if not d:
                    return {"closed_early": buf.decode("latin-1")[:80]}
                buf += d
            head, buf = buf.split(b"\r\n\r\n", 1)
            lines = head.decode("latin-1").split("\r\n")
            if lines[0].startswith("HTTP/1.1 100"):
                interim.append(lines[0])
                continue
            n = next((int(l.split(":", 1)[1]) for l in lines if l.lower().startswith("content-length:")), 0)
            while len(buf) < n:
                d = c.recv(4096)
                if not d:
                    break
                buf += d
            return {"status": lines[0], "body": buf[:n].hex(), "interim": interim}
    def closed(c):
        try:
            return c.recv(1) == b""
        except OSError:
            return True
    if res["exists"] and name == "nocups":
        c = conn()
        t0 = time.monotonic()
        try:
            c.sendall(post("/", 0x4002))
        except BrokenPipeError:
            pass   # the router has nobody to give the request to, and may have answered and closed already: the answer is still there to read
        res["nocups"] = answer(c)
        res["nocups_s"] = time.monotonic() - t0
    elif res["exists"]:
        c = conn()
        c.sendall(post("/", 0x4002, "Authorization: Basic cm9vdDpyb290\r\nCookie: a=b\r\n"))
        res["allowed"] = answer(c)
        c.sendall(post("/printers/office", 0x0008))
        res["cancel"] = answer(c)
        res["cancel_closed"] = closed(c)
        c = conn()
        c.sendall(b"GET /admin/ HTTP/1.1\r\nHost: localhost\r\n\r\n")
        res["admin"] = answer(c)
        c = conn()
        c.sendall(b"POST / HTTP/1.1\nHost: localhost\n\n")
        res["bare_lf"] = answer(c)
        c = conn()
        # A job in the name of another user (and a second value): the router puts the user's own name.
        names = (attr(0x42, b"Requesting-User-Name", b"carol") + attr(0x42, b"requesting-user-name", b"alice")
                 + attr(0x42, b"", b"bob"))
        whole = post("/printers/office", 0x0005, "Expect: 100-continue\r\n", names)
        head, body = whole.split(b"\r\n\r\n", 1)
        c.sendall(head + b"\r\n\r\n")
        first = c.recv(4096)
        res["continue"] = first.decode("latin-1")
        c.sendall(body)
        res["create"] = answer(c)
        # 33 connections at once, besides the one still open: the router takes 32 for an app and answers the next one with 503.
        many = [conn() for _ in range(33)]
        res["full"] = answer(many[-1])
        for m in many:
            m.close()
        c.close()
        time.sleep(0.5)
        c = conn()
        c.sendall(post("/", 0x4002))
        res["after_full"] = answer(c)
    done()
    sys.exit(0)
bus = os.environ.get("DBUS_SESSION_BUS_ADDRESS", "")
res["bus"] = bus
try:
    c = Gio.DBusConnection.new_for_address_sync(bus, Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
except Exception as e:
    res["connect_error"] = str(e)[:100]
    done()
    sys.exit(0)
res["unique"] = c.get_unique_name()

def call(dest, path, iface, member, args=None, sig=None, timeout=3000):
    try:
        r = c.call_sync(dest, path, iface, member, GLib.Variant(sig, args) if sig else None, None, Gio.DBusCallFlags.NONE, timeout, None)
        return "ok " + str(r.unpack())[:80]
    except GLib.Error as e:
        return "error " + e.message.split(":")[-1].strip()[:60]

def request_name(n, flags):
    r = c.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", GLib.Variant("(su)", (n, flags)), None, Gio.DBusCallFlags.NONE, 3000, None)
    return r.unpack()[0]

NODE = Gio.DBusNodeInfo.new_for_xml("""<node><interface name="org.gtk.Application"><method name="Activate"><arg type="a{sv}" direction="in"/></method></interface>
<interface name="com.example.Any"><method name="Do"/></interface></node>""")
got = []
def on_call(conn, sender, path, iface, meth, params, inv):
    got.append(iface + "." + meth)
    inv.return_value(None)
def serve(secs):
    for i in NODE.interfaces:
        c.register_object("/org/gtk/Application" if i.name == "org.gtk.Application" else "/com/example/Any", i, on_call, None, None)
    loop = GLib.MainLoop()
    GLib.timeout_add(int(secs * 1000), loop.quit)
    loop.run()

if mode == "call":
    res["calls"] = [call(name, "/", "org.freedesktop.DBus.Peer", "Ping"), call(name, "/com/example/Anything", "com.example.Secret", "GetSecret"), call(name, "/org/gtk/Application", "org.gtk.Application", "Activate", ({},), "(a{sv})")]
elif mode == "own":
    res["code"] = request_name(name, 4)
    serve(secs)
    res["received"] = got
elif mode == "gapp":
    res["code"] = request_name(name, 4)
    if res["code"] == 1:
        res["role"] = "primary"
        serve(secs)
        res["activations"] = got
    else:
        res["role"] = "remote"
        res["activate"] = call(name, "/org/gtk/Application", "org.gtk.Application", "Activate", ({},), "(a{sv})")
elif mode == "portal":
    time.sleep(secs)
    path = "/org/freedesktop/portal/desktop/request/" + res["unique"][1:].replace(".", "_") + "/tk"
    resp = []
    c.signal_subscribe("org.freedesktop.portal.Desktop", "org.freedesktop.portal.Request", "Response", path, None, Gio.DBusSignalFlags.NONE, lambda *a: resp.append(a[5].unpack()))
    r = call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Inhibit", "Inhibit", ("", 8, {"handle_token": GLib.Variant("s", "tk"), "reason": GLib.Variant("s", "t")}), "(sua{sv})")
    res["inhibit"] = r
    ctx = GLib.MainContext.default()
    t0 = time.time()
    while time.time() - t0 < 4 and not resp:
        ctx.iteration(False)
        time.sleep(0.01)
    res["response"] = resp
    res["path_matches"] = path in r
    res["register"] = call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.host.portal.Registry", "Register", ("org.mozilla.firefox", {}), "(sa{sv})")
elif mode == "link":
    # As GTK does it: a proxy with its properties, which resolves the portal's name and then talks to the owner's unique name.
    px = Gio.DBusProxy.new_sync(c, Gio.DBusProxyFlags.NONE, None, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.OpenURI", None)
    v = px.get_cached_property("version")
    res["proxy_version"] = v.unpack() if v is not None else None
    res["links"] = {}
    res["props"] = [call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.DBus.Properties", "Get", ("org.freedesktop.portal.OpenURI", "version"), "(ss)")[:60],
                    call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.DBus.Properties", "Get", ("org.freedesktop.portal.FileChooser", "version"), "(ss)")[:60]]
    answers = {}
    c.signal_subscribe("org.freedesktop.portal.Desktop", "org.freedesktop.portal.Request", "Response", None, None, Gio.DBusSignalFlags.NONE, lambda conn, snd, path, i, sig, params: answers.update({path: params.unpack()[0]}))
    ctx = GLib.MainContext.default()
    first = time.monotonic()
    for n, uri in enumerate(("https://example.org/a", "mailto:a@b.org", "https://example.org/fail", "mailto:a@b.org?attach=/etc/passwd", "file:///etc/passwd")):
        path = "/org/freedesktop/portal/desktop/request/" + res["unique"][1:].replace(".", "_") + "/lk%d" % n
        r = call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.OpenURI", "OpenURI", ("", uri, {"handle_token": GLib.Variant("s", "lk%d" % n)}), "(ssa{sv})")
        t0 = time.time()
        while time.time() - t0 < 4 and path not in answers:
            ctx.iteration(False)
            time.sleep(0.01)
        res["links"][uri] = [r[:90], [answers[path]] if path in answers else []]
    # More than an app may have opened in a row.
    many = ["/org/freedesktop/portal/desktop/request/" + res["unique"][1:].replace(".", "_") + "/many%d" % n for n in range(28)]
    # All asked for at once, without waiting for any, and then the answers.
    for n in range(28):
        args = GLib.Variant("(ssa{sv})", ("", "https://example.org/many%d" % n, {"handle_token": GLib.Variant("s", "many%d" % n)}))
        c.call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.OpenURI", "OpenURI", args, None, Gio.DBusCallFlags.NONE, 10000, None, None)
    t0 = time.time()
    while time.time() - t0 < 10 and any(p not in answers for p in many):
        ctx.iteration(False)
        time.sleep(0.01)
    res["many"] = [answers.get(p) for p in many]
    res["many_took"] = time.monotonic() - first
elif mode == "dialog":
    # The file dialog as a toolkit asks for it: OpenFile or SaveFile with a handle token, the answer as a Response signal, then the file through the address given.
    # name is the method, secs unused; the host path the dialog was told to choose is in argv[4], and the text to write for a save in argv[5].
    method, host = name, sys.argv[4][2:]
    px = Gio.DBusProxy.new_sync(c, Gio.DBusProxyFlags.NONE, None, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser", None)
    v = px.get_cached_property("version")
    res["version"] = v.unpack() if v is not None else None
    answers = []
    path = "/org/freedesktop/portal/desktop/request/" + res["unique"][1:].replace(".", "_") + "/dlg"
    c.signal_subscribe("org.freedesktop.portal.Desktop", "org.freedesktop.portal.Request", "Response", path, None, Gio.DBusSignalFlags.NONE, lambda *a: answers.append(a[5].unpack()))
    opts = {"handle_token": GLib.Variant("s", "dlg"), "modal": GLib.Variant("b", True)}
    # argv[6], when given, is a folder to start in ("f:<path>"), as a browser asks for its downloads folder.
    if len(sys.argv) > 6 and sys.argv[6].startswith("f:"):
        opts["current_folder"] = GLib.Variant("ay", sys.argv[6][2:].encode() + b"\0")
    r = call("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser", method, ("x11:1f", "Pick", opts), "(ssa{sv})", timeout=20000)
    res["call"] = r[:120]
    ctx = GLib.MainContext.default()
    t0 = time.time()
    while time.time() - t0 < 20 and not answers:
        ctx.iteration(False)
        time.sleep(0.01)
    res["answers"] = [[a[0], sorted(a[1].keys())] for a in answers]
    res["host_visible"] = os.path.exists(host)
    if answers and answers[0][0] == 0:
        uri = answers[0][1]["uris"][0]
        res["uri"] = uri
        res["count"] = len(answers[0][1]["uris"])
        if res["count"] > 1:
            res["last"] = open(answers[0][1]["uris"][-1][len("file://"):]).read()[:200]
        local = uri[len("file://"):]
        res["in_doc_folder"] = local.startswith(os.environ["XDG_RUNTIME_DIR"] + "/doc/")
        try:
            if method == "SaveFile":
                with open(local, "w") as f:
                    f.write(sys.argv[5])
                res["wrote"] = True
            else:
                res["content"] = open(local).read()[:200]
        except OSError as e:
            res["io_error"] = str(e)[:100]
        try:
            os.rename(local, local + ".moved")
            res["rename_error"] = "none"
            os.rename(local + ".moved", local)
        except OSError as e:
            res["rename_error"] = str(e)[:60]
elif mode == "docedit":
    # What an editor does with a document it was given: read it, save over it the way GLib does (a temporary file in the folder of the document, then a rename over the
    # document), and look at the files next to it. argv: the address of the document, the new text, the name of a sibling, the path of that sibling on the host.
    local, text, sibling, host_sibling = sys.argv[4], sys.argv[5], sys.argv[6], sys.argv[7][2:]  # "h:" keeps the stub from taking it for a file to share
    if local.startswith("h:"):
        local = local[2:]
    here = os.path.dirname(local)
    def attempt(f):
        try:
            return "ok:" + f()
        except OSError as e:
            return "error:" + (e.strerror or str(e))[:60]
    def read(p):
        with open(p) as f:
            return f.read()[:200]
    res["before"] = attempt(lambda: read(local))
    def replace():
        tmp = os.path.join(here, ".goutputstream-probe")
        with open(tmp, "w") as f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        os.rename(tmp, local)
        return "replaced"
    res["replace"] = attempt(replace)
    res["after"] = attempt(lambda: read(local))
    res["sibling_in_folder"] = attempt(lambda: read(os.path.join(here, sibling)))
    res["sibling_on_host"] = attempt(lambda: read(host_sibling))
    res["listing"] = attempt(lambda: ",".join(sorted(os.listdir(here))))
    res["create_next_to_it"] = attempt(lambda: open(os.path.join(here, "other-new.txt"), "w").write("x") and "created")
elif mode == "args":
    # Files given at the start: the stub shares them with the portal and puts the document paths in their place.
    args = sys.argv[4:]
    res["argv"] = args
    import resource
    res["nofile"] = resource.getrlimit(resource.RLIMIT_NOFILE)[0]
    try:
        res["first"] = open(args[0]).read() if args else None
        if len(args) > 1:
            with open(args[1], "w") as f:
                f.write("written through the document\n")
            res["wrote"] = True
    except OSError as e:
        res["io_error"] = str(e)[:100]
elif mode == "drag":
    # The files of a drag, as a toolkit takes them: is the document portal there, then RetrieveFiles with the key the drop gave (argv[4], "k:<key>");
    # each file is read, and written when argv[5] has a text. Then the calls that start a drag, which the app must not make.
    key, text = sys.argv[4][2:], sys.argv[5] if len(sys.argv) > 5 else ""
    D, DP, FT = "org.freedesktop.portal.Documents", "/org/freedesktop/portal/documents", "org.freedesktop.portal.FileTransfer"
    res["has_owner"] = call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", (D,), "(s)")
    res["owner"] = call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetNameOwner", (D,), "(s)")
    try:
        r = c.call_sync(D, DP, FT, "RetrieveFiles", GLib.Variant("(sa{sv})", (key, {})), GLib.VariantType("(as)"), Gio.DBusCallFlags.NONE, 30000, None)
        paths = r.unpack()[0]
        res["count"] = len(paths)
        res["paths"] = paths[:3]
        res["in_doc_folder"] = all(x.startswith(os.environ["XDG_RUNTIME_DIR"] + "/doc/") for x in paths)
        first = paths[0]
        if os.path.isdir(first):
            res["listing"] = sorted(os.listdir(first))[:5]
            target = os.path.join(first, "new.txt")
        else:
            res["content"] = open(first).read()[:100]
            res["last"] = open(paths[-1]).read()[:100]
            target = first
        if text:
            try:
                with open(target, "a") as f:
                    f.write(text)
                res["wrote"] = True
            except OSError as e:
                res["write_error"] = (e.strerror or str(e))[:60]
    except GLib.Error as e:
        res["error"] = e.message[:160]
    res["start"] = call(D, DP, FT, "StartTransfer", ({},), "(a{sv})")
    res["stop"] = call(D, DP, FT, "StopTransfer", (key,), "(s)")
    # The methods that name or list documents (the identifiers the portal makes), and those that add one: none reaches the portal from the app.
    DI = "org.freedesktop.portal.Documents"

    def call_fd(member, args, sig):
        fds = Gio.UnixFDList.new()
        fd = os.open("/etc/hostname", os.O_RDONLY)
        fds.append(fd)
        os.close(fd)
        try:
            c.call_with_unix_fd_list_sync(D, DP, DI, member, GLib.Variant(sig, args), None, Gio.DBusCallFlags.NONE, 3000, fds, None)
            return "ok"
        except GLib.Error as e:
            return "error " + e.message[:120]
    res["documents_calls"] = {
        "Add": call_fd("Add", (0, True, False), "(hbb)"),
        "AddNamed": call_fd("AddNamed", (0, "x", True, False), "(hsbb)"),
        "AddFull": call_fd("AddFull", ([0], 0, "", []), "(ahusas)"),
        "List": call(D, DP, DI, "List", ("",), "(s)"),
        "Lookup": call(D, DP, DI, "Lookup", ("/etc/hostname",), "(s)"),
        "Info": call(D, DP, DI, "Info", ("0",), "(s)"),
        "GetMountPoint": call(D, DP, DI, "GetMountPoint", (), "()"),
    }
elif mode == "lat":
    # Round trips: Settings.ReadOne at the portal (through the router and the proxy) and Peer.Ping to a name of the app itself (answered by the router).
    request_name(name, 4)
    lat = {}
    host = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings", "ReadOne", GLib.Variant("(ss)", ("org.freedesktop.appearance", "color-scheme")))
    own = (name, "/", "org.freedesktop.DBus.Peer", "Ping", None)
    for label, (dest, path, iface, member, args) in (("host", host), ("own", own)):
        for _ in range(200):
            c.call_sync(dest, path, iface, member, args, None, Gio.DBusCallFlags.NONE, 3000, None)
        t0 = time.perf_counter()
        n = 2000
        for _ in range(n):
            c.call_sync(dest, path, iface, member, args, None, Gio.DBusCallFlags.NONE, 3000, None)
        lat[label] = round((time.perf_counter() - t0) / n * 1e6, 1)
    res["lat_us"] = lat
elif mode == "rawlat":
    # 1000 pings to the bus daemon over a raw socket, so that no client library is measured (docs/PRIVATE-BUS.md, section Measures, says how to run it without the layer).
    import socket, struct, statistics
    def msg(serial, member, iface="org.freedesktop.DBus.Peer", path="/org/freedesktop/DBus", dest="org.freedesktop.DBus"):
        f = b""
        def fld(code, sig, val):
            nonlocal f
            while len(f) % 8: f += b"\0"
            f += bytes([code, 1]) + sig.encode() + b"\0"
            while len(f) % 4: f += b"\0"
            f += struct.pack("<I", len(val)) + val.encode() + b"\0"
        fld(1, "o", path); fld(2, "s", iface); fld(3, "s", member); fld(6, "s", dest)
        h = struct.pack("<BBBBIII", ord("l"), 1, 0, 1, 0, serial, len(f)) + f
        while len(h) % 8: h += b"\0"
        return h
    time.sleep(secs)
    sk = socket.socket(socket.AF_UNIX); sk.connect(os.environ["XDG_RUNTIME_DIR"] + "/bus")
    sk.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n" + msg(1, "Hello", "org.freedesktop.DBus", "/org/freedesktop/DBus"))
    buf = b""
    def read_msg():
        global buf
        while True:
            if b"AGREE_UNIX_FD\r\n" in buf: buf = buf.split(b"AGREE_UNIX_FD\r\n", 1)[1]
            if len(buf) >= 16 and buf[:1] == b"l":
                n_ = 16 + (-(-struct.unpack_from("<I", buf, 12)[0] // 8) * 8) + struct.unpack_from("<I", buf, 4)[0]
                if len(buf) >= n_:
                    m = buf[:n_]; buf = buf[n_:]; return m
            buf += sk.recv(65536)
    read_msg()
    ts = []
    for i in range(1100):
        t = time.perf_counter(); sk.sendall(msg(10 + i, "Ping"))
        while True:
            m = read_msg()
            if m[1] in (2, 3): break
        ts.append((time.perf_counter() - t) * 1e6)
    res["median_us"] = round(statistics.median(ts[100:]), 1)
    res["p99_us"] = round(sorted(ts[100:])[int(1000 * 0.99)], 1)
elif mode == "mpris":
    res["codes"] = [request_name("org.mpris.MediaPlayer2.vlc", 4), request_name("org.mpris.MediaPlayer2.other", 4)]
    serve(secs)
elif mode == "a11y":
    addr = os.environ.get("AT_SPI_BUS_ADDRESS")
    res["addr"] = addr
    if addr:
        a = Gio.DBusConnection.new_for_address_sync(addr, Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
        def acall(dest, path, iface, member, args=None, sig=None):
            try:
                a.call_sync(dest, path, iface, member, GLib.Variant(sig, args) if sig else None, None, Gio.DBusCallFlags.NONE, 2000, None)
                return "ok"
            except GLib.Error as e:
                return "refused" if "AccessDenied" in e.message else "error " + e.message[:40]
        R = "org.a11y.atspi.Registry"
        res["registered_events"] = acall(R, "/org/a11y/atspi/registry", R, "GetRegisteredEvents")
        res["root_children"] = acall(R, "/org/a11y/atspi/accessible/root", "org.a11y.atspi.Accessible", "GetChildren")
        res["register_event"] = acall(R, "/org/a11y/atspi/registry", R, "RegisterEvent", ("object:state-changed", [], ""), "(sass)")
        res["key_notify"] = acall(R, "/org/a11y/atspi/registry/deviceeventcontroller", "org.a11y.atspi.DeviceEventController", "NotifyListenersSync", None, None)
        res["others"] = sorted({acall(":1.%d" % n, "/org/a11y/atspi/accessible/root", "org.a11y.atspi.Accessible", "GetChildren") for n in range(1, 60)})
done()
'''


def need(cond, msg):
    if not cond:
        print(f'FAIL: {msg}')
        sys.exit(1)


class Lab:
    def __init__(self, work, fake=True, atspi=False):
        self.work = work
        self.sess = dbus_lab.Session(ROOT / 'tests', portal=True, fake=fake)
        self.home = self.sess.home
        isolation.require_isolated_home(self.home, self.sess.home.parent)
        self.env = dict(self.sess.env)
        self.stub = BIN / 'panpak-stub'
        # A stand-in for the system's xdg-open, in the folder of fake programs of the stub: it records the address and fails for one that
        # contains "fail".
        fake = fake_programs.folder(work / 'bin')
        self.opened = work / 'opened.txt'
        fake_programs.program(fake / 'xdg-open',
                              f'#!/bin/sh\necho "$1" >> {self.opened}\ncase "$1" in *fail*) echo "no browser" >&2; exit 3;; esac\nexit 0\n')
        self.env['PANPAK_TEST_TOOLS_DIR'] = str(fake)
        self.key = work / 'secret.key'
        out = self.cli('keygen', '-o', str(self.key)).stdout
        self.pub = next(line.split()[-1] for line in out.splitlines() if line.startswith('key:'))
        self.installed = set()
        if atspi:
            # The accessibility bus of the lab (the fake backend would own org.a11y.Bus, so this lab has none).
            self.sess._spawn(['/usr/libexec/at-spi-bus-launcher', '--launch-immediately'])
            time.sleep(1.5)

    def cli(self, *args, check=True):
        p = subprocess.run([str(BIN / 'panpak'), *map(str, args)], env=self.env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        if check:
            need(p.returncode == 0, f'panpak {args}: {p.stdout}{p.stderr}')
        return p

    def install(self, app_id, perms=''):
        tree = self.work / f'tree-{app_id}'
        (tree / 'bin').mkdir(parents=True, exist_ok=True)
        (tree / 'bin/probe').write_text(PROBE)
        (tree / 'bin/probe').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{app_id}"\nname = "Probe"\nversion = "1"\nentry = "bin/probe"\n{perms}\n[update]\nkey = "{self.pub}"\n')
        pkg = self.work / f'{app_id}.panpak'
        self.cli('pack', tree, '--stub', self.stub, '--secret-file', self.key, '-o', pkg)
        r = self.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', self.stub, pkg, check=False)
        need(r.returncode == 0, f'install {app_id}: {r.stdout}{r.stderr}')
        self.installed.add(app_id)

    def start(self, app_id, *args):
        """Start the probe; return the process."""
        report = self.report_path(app_id, args[0])
        report.unlink(missing_ok=True)
        return subprocess.Popen([str(self.home / '.local/bin' / app_id), *map(str, args)], env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, stdin=subprocess.DEVNULL, start_new_session=True)

    def report_path(self, app_id, mode):
        return self.home / f'.local/share/panpak/userdata/{app_id}/.local/share/probe-{mode}.json'

    def finish(self, p, app_id, mode, timeout=60):
        try:
            out = p.communicate(timeout=timeout)[0]
        except subprocess.TimeoutExpired:
            isolation.stop_group(p.pid, p, grace=5)
            need(False, f'{app_id} {mode} did not end')
        self.last_out = out
        f = self.report_path(app_id, mode)
        need(f.exists(), f'{app_id} {mode}: no report (exit {p.returncode}): {out[-400:]}')
        return json.loads(f.read_text())

    def run(self, app_id, *args, timeout=60):
        return self.finish(self.start(app_id, *args), app_id, args[0], timeout)

    def native(self, name, log):
        p = subprocess.Popen([sys.executable, str(ROOT / 'tests/fake_native.py'), name, str(log)], env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.sess.procs.append(p)
        for _ in range(100):
            if log.exists() and 'owned' in log.read_text():
                return p
            time.sleep(0.1)
        need(False, 'the fake native program did not start')

    def owner(self, name):
        rc, out = self.sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.GetNameOwner', name)
        return out if rc == 0 else None


def scenario_a(lab):
    log = lab.work / 'native-a.log'
    nat = lab.native(N, log)
    r = lab.run('org.panpaktest.Squat', 'call', N)
    need(all(c.startswith('error') for c in r['calls']), f'A: the app reached the native process: {r["calls"]}')
    need(log.read_text().split() == ['owned', N], f'A: the native process saw calls: {log.read_text()}')
    nat.terminate()
    nat.wait(timeout=10)
    print('A   an app cannot call a name that a native process owns: ok')


def scenario_b(lab):
    name = 'org.example.ClosedApp'
    p = lab.start('org.panpaktest.Squat', 'own', name, 4)
    for _ in range(100):
        if lab.owner(name) is not None or p.poll() is not None:
            break
        time.sleep(0.1)
    time.sleep(1)
    need(lab.owner(name) is None, f'B: the name is owned on the host bus: {lab.owner(name)}')
    rc, out = lab.sess.call(name, '/', 'org.freedesktop.DBus.Peer.Ping')
    need(rc != 0 and 'ServiceUnknown' in out, f'B: an outside client reached the name: {out}')
    r = lab.finish(p, 'org.panpaktest.Squat', 'own')
    need(r['code'] == 1 and r['received'] == [], f'B: {r}')
    print('B   an app owns a name on its own bus; nobody outside reaches it: ok')


def scenario_c(lab):
    log = lab.work / 'activated.log'
    services = Path(lab.env['XDG_DATA_HOME']) / 'dbus-1/services'
    services.mkdir(parents=True, exist_ok=True)
    (services / 'org.example.NativeApp.service').write_text(f'[D-BUS Service]\nName=org.example.NativeApp\nExec={sys.executable} {ROOT}/tests/fake_native.py org.example.NativeApp {log}\n')
    r = lab.run('org.panpaktest.Squat', 'call', 'org.example.NativeApp')
    time.sleep(1.5)
    need(all(c.startswith('error') for c in r['calls']), f'C: {r["calls"]}')
    need(not log.exists(), 'C: the bus started the native program for the app')
    print('C   a name the bus could activate is not started for the app: ok')


def scenario_f22_f23_f11(lab):
    gid = 'org.panpaktest.Gapp'
    lab.install(gid)
    # F11: nothing declared, the id is the app's own on its bus.
    r = lab.run(gid, 'gapp', gid, 0.5)
    need(r['role'] == 'primary', f'F11: {r}')
    print('F11 an app owns its own id without declaring it: ok')
    # F22: a native program owns the same id on the host bus; the copy is not a remote instance of it.
    log = lab.work / 'native-f22.log'
    nat = lab.native(gid, log)
    r = lab.run(gid, 'gapp', gid, 0.5)
    need(r['role'] == 'primary', f'F22: the copy became a remote instance of the native program: {r}')
    need(log.read_text().split() == ['owned', gid], f'F22: the native program was called: {log.read_text()}')
    nat.terminate()
    nat.wait(timeout=10)
    time.sleep(0.5)
    # F23: the copy is running; the native program then takes the id on the host bus, and nothing reaches the copy.
    p = lab.start(gid, 'gapp', gid, 6)
    for _ in range(100):
        if lab.report_path(gid, 'gapp').exists() or p.poll() is not None:
            break
        time.sleep(0.1)
    time.sleep(1.5)
    log2 = lab.work / 'native-f23.log'
    nat2 = lab.native(gid, log2)
    need(lab.owner(gid) is not None, 'F23: the native program does not own the id on the host bus')
    rc, out = lab.sess.call(gid, '/org/gtk/Application', 'org.gtk.Application.Activate', '{}')
    r = lab.finish(p, gid, 'gapp', 40)
    need(r['role'] == 'primary' and r['activations'] == [], f'F23: the call of the native command reached the copy: {r}')
    nat2.terminate()
    nat2.wait(timeout=10)
    print('F22 a native single-instance program and the copy do not see each other: ok')
    print('F23 a native command is not routed into a copy: ok')


def scenario_single_instance(lab):
    gid = 'org.panpaktest.Gapp'
    p1 = lab.start(gid, 'gapp', gid, 5)
    time.sleep(2.5)
    r2 = lab.run(gid, 'gapp', gid, 0)
    r1 = lab.finish(p1, gid, 'gapp')
    need(r1['role'] == 'primary' and r2['role'] == 'remote', f'S: the second launch did not find the first: {r1} {r2}')
    need(r2['activate'].startswith('ok') and r1['activations'] == ['org.gtk.Application.Activate'], f'S: the activation did not arrive once: {r1} {r2}')
    print('S   two launches share one router: the second reaches the first: ok')


def routers(lab):
    """PIDs of the router processes of this lab: the program they run is the stub installed in the lab's home folder.
    (Their descriptors cannot be read from outside: they are not dumpable.)"""
    found = []
    for d in Path('/proc').iterdir():
        if not d.name.isdigit():
            continue
        try:
            cmd = (d / 'cmdline').read_bytes().split(b'\0')
        except OSError:
            continue
        if b'--panpak-busrouter' in cmd and cmd[0].startswith(str(lab.home).encode() + b'/'):
            found.append(int(d.name))
    return found


def wait_routers(lab, n, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if len(routers(lab)) == n:
            return True
        time.sleep(0.2)
    return len(routers(lab)) == n


def scenario_lifecycle(lab):
    gid = 'org.panpaktest.Squat'  # not a single-instance app: both copies stay for the given seconds
    need(wait_routers(lab, 0, 8), f'R1: a router is left from an earlier test: {routers(lab)}')
    # Two copies that start together share one router; it ends after the last one.
    p1 = lab.start(gid, 'own', 'org.example.Life1', 9)
    p2 = lab.start(gid, 'own', 'org.example.Life2', 9)
    time.sleep(3)
    need(len(routers(lab)) == 1, f'R1: two copies started together have {len(routers(lab))} routers')
    # A copy that dies badly: the other one goes on, the router stays.
    os.killpg(p1.pid, signal.SIGKILL)
    p1.wait(timeout=10)
    time.sleep(1.5)
    need(len(routers(lab)) == 1, f'R2: after a copy was killed there are {len(routers(lab))} routers')
    r3 = lab.run('org.panpaktest.Portal', 'portal', 1)
    need(r3['inhibit'].startswith('ok'), f'R2: a new copy cannot use the bus after another one was killed: {r3}')
    # The last copy ends: the router ends with it.
    lab.finish(p2, gid, 'own', timeout=60)
    need(wait_routers(lab, 0, 8), f'R3: the router stayed after the last copy ended: {routers(lab)}')
    # All copies killed: no router left either.
    p4 = lab.start(gid, 'own', 'org.example.Life3', 30)
    time.sleep(2.5)
    need(len(routers(lab)) == 1, 'R4: no router for a single copy')
    os.killpg(p4.pid, signal.SIGKILL)
    p4.wait(timeout=10)
    need(wait_routers(lab, 0, 10), f'R4: the router stayed after its only copy was killed: {routers(lab)}')
    print('R   one router for copies started together, it survives a copy killed badly, and ends with the last copy (also when it is killed): ok')


def scenario_end_race(lab):
    """A copy that starts while the router is deciding to end must get a bus. The router is told to wait 1.5 s with its lock held between the
    decision and the end, so that the new copy surely arrives inside that window (it ends 1.5 s after the last copy left)."""
    gid = 'org.panpaktest.Squat'
    need(wait_routers(lab, 0, 8), f'E: a router is left from an earlier test: {routers(lab)}')
    lab.env['PANPAK_ROUTER_END_PAUSE_MS'] = '1500'
    try:
        # `run` would wait for the end of the router too (it holds the output pipe), so the copy is waited for by itself.
        pa = lab.start(gid, 'own', 'org.example.RaceA', 1)
        pa.wait(timeout=60)
        a = json.loads(lab.report_path(gid, 'own').read_text())
        need(a['code'] == 1, f'E: the first copy got no bus: {a}')
        time.sleep(1.7)
        need(len(routers(lab)) == 1, f'E: the router was not in its window to end: {routers(lab)}')
        lab.report_path(gid, 'own').unlink()
        pb = lab.start(gid, 'own', 'org.example.RaceB', 1)
        pb.wait(timeout=60)
        need(lab.report_path(gid, 'own').exists(), 'E: the copy that came while the router ended wrote no report')
        b = json.loads(lab.report_path(gid, 'own').read_text())
        need(b.get('unique') and b['code'] == 1, f'E: the copy that came while the router ended has no bus: {b}')
    finally:
        del lab.env['PANPAK_ROUTER_END_PAUSE_MS']
    need(wait_routers(lab, 0, 10), f'E: the router stayed after the last copy: {routers(lab)}')
    print('E   a copy that starts while the router decides to end gets a bus (a new router, or the old one stays)')


def scenario_identity(lab):
    pid = 'org.panpaktest.Portal'
    lab.install(pid, '[permissions]\nnotifications = true\n')
    lab.sess.log.write_text('')
    p1 = lab.start(pid, 'portal', '-', 1)
    time.sleep(0.8)
    p2 = lab.start(pid, 'portal', '-', 8)
    r1 = lab.finish(p1, pid, 'portal')
    # The first copy is over; the second asks the portal now.
    r2 = lab.finish(p2, pid, 'portal')
    for r, n in ((r1, 1), (r2, 2)):
        need(r['inhibit'].startswith('ok') and r['path_matches'], f'I: copy {n}: {r}')
        need(r['response'] and r['response'][0][0] == 0, f'I: copy {n} got no answer: {r}')
        need(r['register'].startswith('error'), f'I: copy {n} could register an identity: {r["register"]}')
    log = lab.sess.log.read_text()
    need(log.count(f'Inhibit app_id=panpak.{pid}') == 2, f'I: the portal did not know both copies as panpak.{pid}: {log!r}')
    print('I   the portal knows each copy as panpak.<id>, answers reach the right copy, the app cannot register an identity (R): ok')


def scenario_links(lab):
    r = lab.run('org.panpaktest.Portal', 'link', '-')
    need(r['props'][0].startswith('ok') and '3' in r['props'][0], f"L: the version of OpenURI: {r['props'][0]}")
    need(r['proxy_version'] == 3, f"L: a proxy with properties (as GTK) read the version {r['proxy_version']}")
    # The file chooser is served (version 4) when the document portal is there, and left to the host (which refuses it) when it is not.
    served = (Path(lab.sess.rt) / 'doc/by-app').is_dir()
    need(r['props'][1].startswith('ok') == served, f"L: the app read a property of the file chooser: {r['props'][1]} (document portal {served})")
    want = {'https://example.org/a': 0, 'mailto:a@b.org': 0, 'https://example.org/fail': 2, 'mailto:a@b.org?attach=/etc/passwd': 2, 'file:///etc/passwd': 2}
    for uri, code in want.items():
        got = r['links'][uri]
        need(got[0].startswith('ok ') and '/org/freedesktop/portal/desktop/request/' in got[0], f'L: {uri}: {got}')
        need(got[1] == [code], f'L: {uri}: the app was told {got[1]}, expected {code}')
    opened = lab.opened.read_text().split() if lab.opened.exists() else []
    need(opened[:3] == ['https://example.org/a', 'mailto:a@b.org', 'https://example.org/fail'], f'L: the system opener got {opened}')
    # Ten addresses in a row, the three above among them, and one more every six seconds. The same count as for xdg-open (tests/view.py).
    passed = [f'https://example.org/many{n}' for n, code in enumerate(r['many']) if code == 0]
    need(opened[3:] == passed and r['many'][:7] == [0] * 7 and len(passed) <= 8 + r['many_took'] / 6 and set(r['many']) == {0, 2}, f"L: of many addresses the app was told {r['many']}, and the system opener got {opened[3:]}")
    need('is opening too many pages. Panpak blocked some of them.' in lab.last_out, f'L: the person was not told of too many addresses: {lab.last_out[-400:]}')
    print('L   OpenURI is answered by the router, the app is told what happened, and it opens ten addresses in a row, not more: ok')


def scenario_protected_links(lab):
    """P: an app in protected mode (a floor above its revision) asks OpenURI through the router: nothing is opened, the app is told it failed (as for any
    address the system could not open), and the person is told in one line (a program of the terminal: the standard error)."""
    app = 'org.panpaktest.ProtLinks'
    lab.install(app, '[permissions]\nnotifications = true\n')
    isolation.set_floor(lab.home / '.local/share/panpak/apps' / app, 2)
    lab.opened.unlink(missing_ok=True)
    r = lab.run(app, 'link', '-')
    for uri in ('https://example.org/a', 'mailto:a@b.org', 'https://example.org/fail'):
        got = r['links'][uri]
        need(got[0].startswith('ok ') and got[1] == [2], f'P: {uri}: the app was told {got}, expected the answer 2 (it was not opened)')
    opened = lab.opened.read_text().split() if lab.opened.exists() else []
    need(opened == [], f'P: the system opener got {opened} in protected mode')
    need('is in protected mode: links do not open until you update' in lab.last_out, f'P: the person was not told: {lab.last_out[-400:]}')
    print('P   in protected mode OpenURI through the router opens nothing, the app is told, and so is the person: ok')
    # An app with the id of the window of Panpak, whoever made it: an address could carry out the list of the apps (PANPAK-FORMAT.md §9.11). Here it is not in protected mode.
    window = 'org.panpak.Panpak'
    lab.install(window)
    r = lab.run(window, 'link', '-')
    for uri in ('https://example.org/a', 'mailto:a@b.org', 'https://example.org/fail'):
        got = r['links'][uri]
        need(got[0].startswith('ok ') and got[1] == [2], f'P: {uri}: the window was told {got}, expected the answer 2 (it was not opened)')
    opened = lab.opened.read_text().split() if lab.opened.exists() else []
    need(opened == [], f'P: the system opener got {opened} from the window of Panpak')
    print('P   the window of Panpak opens no address through the bus either: ok')


docshare_link_prefix = 'the file you chose is a link to '


def scenario_dialog(lab):
    """D: the file dialog of the portal, from the app to the files: the real portal front end, the real document portal, a scripted backend."""
    rt = Path(lab.sess.rt)
    lab.sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.StartServiceByName', 'org.freedesktop.portal.Documents', '0')
    for _ in range(100):
        if (rt / 'doc/by-app').is_dir():
            break
        time.sleep(0.1)
    if not (rt / 'doc/by-app').is_dir():
        isolation.skip_part('privbus D', 'the document portal has no FUSE folder here')
        return None
    app = 'org.panpaktest.Files'
    lab.install(app)
    docs = lab.home / 'Docs'
    docs.mkdir(exist_ok=True)
    (docs / 'a.txt').write_text('hello from the host\n')
    answer = Path(str(lab.sess.log) + '.chooser')
    uri = lambda p: 'file://' + str(p)
    # Open: the app gets an address in the document folder, reads the file through it, and does not see the path of the host.
    answer.write_text(uri(docs / 'a.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    need(r.get('version') == 4, f"D: the version of FileChooser: {r}")
    need(r['answers'] and r['answers'][0][0] == 0 and 'uris' in r['answers'][0][1], f'D: the answer: {r}; the runtime said: {lab.last_out[-600:]}')
    need(r.get('in_doc_folder') and r.get('content') == 'hello from the host\n', f'D: the app read the file through the document folder: {r}')
    need(not r['host_visible'], f'D: the path of the host is visible to the app: {r}')
    log = lab.sess.log.read_text()
    need(f'OpenFile app_id=panpak.{app} parent=x11:1f' in log, f'D: what the backend was asked: {log[-400:]}')
    # The user closes the dialog.
    answer.write_text('')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    need(r['answers'] == [[1, ['uris']]], f"D: a closed dialog: {r['answers']}")  # code 1 and `uris` = []: what GTK survives
    # Save: a name that does not exist yet; the file appears on the host when the app writes.
    answer.write_text(uri(docs / 'new.txt') + '\n')
    r = lab.run(app, 'dialog', 'SaveFile', 0, 'h:' + str(docs / 'new.txt'), 'saved by the app\n')
    print('D   atomic save probe (rename in the document folder):', r.get('rename_error'), '| io:', r.get('io_error'))
    need(r.get('wrote') and (docs / 'new.txt').exists() and (docs / 'new.txt').read_text() == 'saved by the app\n', f'D: the save: {r}, host file: {(docs / "new.txt").exists()}; the runtime said: {lab.last_out[-600:]}')
    # A link chosen in the dialog, in a folder the app cannot write, to an ordinary file: the user chose it, the app gets the file it points to, under its own name.
    (docs / 'ln.txt').symlink_to(docs / 'a.txt')
    answer.write_text(uri(docs / 'ln.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    need(r['answers'] and r['answers'][0][0] == 0 and r.get('content') == 'hello from the host\n', f'D: a link to a file: {r}; the runtime said: {lab.last_out[-400:]}')
    need(r.get('uri', '').endswith('/a.txt'), f'D: the app got the name of the link and not of the file it points to: {r.get("uri")}')
    # A link to a hidden place of the home folder (here a settings file): refused, the app is told "cancelled" (1), the message names the place it points to.
    (lab.home / '.hidden').mkdir(exist_ok=True)
    (lab.home / '.hidden' / 'secret.txt').write_text('secret\n')
    (docs / 'ln-hidden.txt').symlink_to(lab.home / '.hidden' / 'secret.txt')
    answer.write_text(uri(docs / 'ln-hidden.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    need(r['answers'] == [[1, ['uris']]], f'D: a link to a hidden place: {r["answers"]}')
    need(docshare_link_prefix in lab.last_out and 'hidden place' in lab.last_out, f'D: the refusal said nothing: {lab.last_out[-400:]}')
    # Files given at the start (Open with, a double click, the command line): shared before the app runs; a link is followed in the same way, one to a hidden place is
    # dropped with the message on stderr.
    r = lab.run(app, 'args', '-', 0, docs / 'a.txt', docs / 'started.txt', docs / 'ln.txt', docs / 'ln-hidden.txt')
    doc = str(rt / 'doc') + '/'
    need(len(r['argv']) == 3 and all(a.startswith(doc) for a in r['argv']), f"D: the arguments the app got: {r['argv']}")
    need(r.get('first') == 'hello from the host\n' and r.get('wrote') and (docs / 'started.txt').read_text() == 'written through the document\n', f'D: files given at the start: {r}')
    need(docshare_link_prefix in lab.last_out and 'hidden place' in lab.last_out, f'D: the link was dropped without a word: {lab.last_out[-300:]}')
    # An app that can write the folder (a `rw` home path): what it chooses there is given as the real address, no document is made, and the app writes through that address.
    app2 = 'org.panpaktest.Files2'
    lab.install(app2, '[[permissions.home_paths]]\npath = "Docs"\naccess = "rw"\n')
    answer.write_text(uri(docs / 'a.txt') + '\n')
    r = lab.run(app2, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    real = os.path.realpath(docs / 'a.txt')
    need(r['answers'] and r['answers'][0][0] == 0 and r.get('uri') == 'file://' + real, f'D: an app that can write the folder got {r.get("uri")}, expected the real address: {r}; {lab.last_out[-400:]}')
    need(r.get('content') == 'hello from the host\n' and not r.get('in_doc_folder'), f'D: the app could not read the real path: {r}')
    held = lab.sess.call('org.freedesktop.portal.Documents', '/org/freedesktop/portal/documents', 'org.freedesktop.portal.Documents.List', f'panpak.{app2}')[1]
    need(held.endswith('{},)'), f'D: a document was made for something the app can write: {held}')
    answer.write_text(uri(docs / 'saved-by-app2.txt') + '\n')
    r = lab.run(app2, 'dialog', 'SaveFile', 0, 'h:' + str(docs / 'saved-by-app2.txt'), 'real path save\n')
    need(r.get('wrote') and (docs / 'saved-by-app2.txt').read_text() == 'real path save\n' and r.get('uri') == 'file://' + os.path.realpath(docs) + '/saved-by-app2.txt', f'D: the save of an app that can write the folder: {r}; {lab.last_out[-300:]}')
    # The folder to start in: one that the user gave the app reaches the dialog as the real path of the host (a folder below it in a folder that the app can
    # write: the given folder itself); a folder that the app was not given, and any folder for an app that was given none, are dropped.
    (docs / 'sub').mkdir(exist_ok=True)

    def started_in(app_id, folder):
        answer.write_text('')
        before = len(lab.sess.log.read_text())
        lab.run(app_id, 'dialog', 'SaveFile', 0, 'h:' + str(docs / 'x.txt'), '', 'f:' + str(folder))
        lines = [ln for ln in lab.sess.log.read_text()[before:].splitlines() if ln.startswith('SaveFile ')]
        need(len(lines) == 1, f'D: the dialog with a folder to start in was not asked once: {lines}; {lab.last_out[-300:]}')
        return lines[0].rsplit(' folder=', 1)[1]

    need(started_in(app2, docs) == os.path.realpath(docs), f'D: the dialog of an app given Docs did not start there')
    need(started_in(app2, docs / 'sub') == os.path.realpath(docs), f'D: a folder below a writable given folder did not start at the given folder')
    # A path of more than 64 bytes, on purpose: such a folder was left out in silence until 2026-12-27, and a short path of the lab hid it.
    app3, long = 'org.panpaktest.Files3', 'Docs/' + 'è' * 60 + '/' + 'x' * 100
    (lab.home / long).mkdir(parents=True)
    lab.install(app3, '[[permissions.home_paths]]\npath = "Docs"\naccess = "ro"\n')
    need(len(str(lab.home / long).encode()) > 240 and started_in(app3, lab.home / long) == os.path.realpath(lab.home / long), f'D: the dialog did not start in a folder with a long path: {lab.last_out[-400:]}')
    need(started_in(app2, lab.home / '.hidden') == '-', f'D: a folder that the app was not given reached the dialog')
    need(started_in(app, docs) == '-', f'D: a folder reached the dialog of an app given no folder')
    # The launcher starts an app with ONE existing file as `run <app> --panpak-open <file> <file>` (the older way of giving one file). With the document portal served the file is
    # shared as a document with the other arguments, the host path gets no rule of its own and nothing is said about one.
    store = lab.home / '.local/share/panpak'
    report = lab.report_path(app, 'args')
    report.unlink(missing_ok=True)
    p = subprocess.run([str(store / 'bin/panpak-stub'), 'run', str(store / 'apps' / app / 'current'), '--panpak-open', str(docs / 'a.txt'), 'args', '-', '0', str(docs / 'a.txt')],
                       env=lab.env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    need(report.exists(), f'D: the start with one file left no report: {p.stdout[-300:]}{p.stderr[-300:]}')
    argv = json.loads(report.read_text())['argv']
    need(len(argv) == 1 and argv[0].startswith(doc) and argv[0].endswith('/a.txt'), f'D: the argument of a start with one file: {argv}')
    need('may read' not in p.stderr and 'read access' not in p.stderr, f'D: the old rule of the host path was added and announced: {p.stderr[-300:]}')
    # More files than one part of an answer holds, in a dialog and at a start: all of them, in order, and the limit of descriptors of the app is not touched.
    many = lab.home / 'Many'
    many.mkdir()
    files = [many / f'f{i:04}.txt' for i in range(4097)]
    for i, f in enumerate(files):
        f.write_text(f'file {i}\n')
    for n in (65, 100, 1000):
        answer.write_text('\n'.join(map(uri, files[:n])) + '\n')
        t0 = time.monotonic()
        r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(files[0]), '', timeout=120)
        print(f'D   {n} files chosen at once: {time.monotonic() - t0:.2f} s for the start of the app and the dialog')
        need((r.get('count'), r.get('content'), r.get('last')) == (n, 'file 0\n', f'file {n - 1}\n'), f'D: {n} files in a dialog: {str(r)[:600]}; the runtime said: {lab.last_out[-600:]}')
        report.unlink()
        p = subprocess.run([str(store / 'bin/panpak-stub'), 'run', str(store / 'apps' / app / 'current'), 'args', '-', '0', *map(str, files[:n])], env=lab.env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        got = json.loads(report.read_text())
        argv = got['argv']
        need(len(argv) == n and argv[0].endswith('/f0000.txt') and argv[-1].endswith(f'/f{n - 1:04}.txt') and all(a.startswith(doc) for a in argv), f'D: {n} files at a start: {len(argv)}; {p.stderr[-400:]}')
        need(got['nofile'] == resource.getrlimit(resource.RLIMIT_NOFILE)[0], f'D: the app has another limit of descriptors: {got["nofile"]}')
    # More than the ceiling: a dialog gives nothing and a start gives the first ones, and both say it.
    answer.write_text('\n'.join(map(uri, files)) + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(files[0]), '', timeout=120)
    need(r['answers'] == [[1, ['uris']]] and 'more than 4096' in lab.last_out, f'D: 4097 files in a dialog: {str(r)[:300]}; {lab.last_out[-400:]}')
    report.unlink()
    p = subprocess.run([str(store / 'bin/panpak-stub'), 'run', str(store / 'apps' / app / 'current'), 'args', '-', '0', *map(str, files)], env=lab.env, capture_output=True, text=True, timeout=300, stdin=subprocess.DEVNULL)
    argv = json.loads(report.read_text())['argv']
    need(len(argv) == 4096 and argv[-1].endswith('/f4095.txt') and '1 of 4097 files were left out' in p.stderr, f'D: 4097 files at a start: {len(argv)}; {p.stderr[-400:]}')
    # The portal now holds more than 4096 documents for the app: a dialog still gives a file, a file that is gone is told, and the removal below takes them all back.
    answer.write_text(uri(docs / 'a.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '', timeout=120)
    need(r.get('content') == 'hello from the host\n', f'D: a dialog of an app with thousands of documents: {str(r)[:300]}; {lab.last_out[-400:]}')
    answer.write_text(uri(docs / 'a.txt') + '\n' + uri(docs / 'gone.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '', timeout=120)
    need(r['answers'] == [[1, ['uris']]] and 'no longer exists' in lab.last_out, f'D: a chosen file that is gone: {str(r)[:300]}; {lab.last_out[-400:]}')
    # With the portal, `--write-rename` is not used (the portal gives the file with the user's rights and lets the app save by replacing it): the stub says so, and the
    # folder of the file is not opened (no warning of a grant on the folder).
    p = subprocess.run([str(store / 'bin/panpak-stub'), 'run', str(store / 'apps' / app / 'current'), '--panpak-open', str(docs / 'a.txt'), '--panpak-open-rename', 'args', '-', '0', str(docs / 'a.txt')],
                       env=lab.env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    need('--write-rename is not used' in p.stderr and 'folder is not opened' in p.stderr and 'WARNING: WRITE access' not in p.stderr, f'D: the flag of the folder with the portal: {p.stderr[-400:]}')
    # Removing the app takes the grants back and leaves the user's files alone.
    listing = lambda: lab.sess.call('org.freedesktop.portal.Documents', '/org/freedesktop/portal/documents', 'org.freedesktop.portal.Documents.List', f'panpak.{app}')[1]
    need(not listing().endswith('{},)'), f'D: the portal holds nothing for the app before the removal: {listing()}')
    # The menu action "Uninstall" is started by the shell in a scope called `app-gnome-panpak.<id>-N.scope`. From 1.19 or so the portals take that name as the identity of the caller (when the
    # menu entry exists), and the document portal refuses an app to revoke its own documents. First see whether the portal of this lab does that (a revoke from such a scope); then the
    # removal started from the same kind of scope must still take the grants back (it leaves the scope of the app: `remove.rs`, `leave_app_scope`).
    import re
    some = re.search(r"['\"]([A-Za-z0-9_-]{8,})['\"]", listing())
    def in_scope(unit, *argv):
        """Run argv inside the transient scope `unit` (what the shell makes for a menu action): the process waits for a line, is moved into the scope by the user's systemd
        (asked on $XDG_RUNTIME_DIR/bus, as the runtime does; `systemd-run` does not find it there), then runs argv."""
        p = subprocess.Popen(['sh', '-c', 'read _; exec "$@"', 'sh', *argv], env=lab.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        m = subprocess.run(['gdbus', 'call', '--address', f'unix:path={lab.sess.rt}/bus', '--dest', 'org.freedesktop.systemd1', '--object-path', '/org/freedesktop/systemd1',
                            '--method', 'org.freedesktop.systemd1.Manager.StartTransientUnit', unit, 'fail', f"[('Description', <'panpak test'>), ('PIDs', <[uint32 {p.pid}]>)]", '[]'],
                           capture_output=True, text=True, timeout=30)
        if m.returncode:
            p.kill()
            need(False, f'D: the user manager did not make the scope {unit}: {m.stderr[-200:]}')
        time.sleep(0.5)
        out, err = p.communicate('\n', timeout=120)
        return subprocess.CompletedProcess(argv, p.returncode, out, err)

    if some and shutil.which('gdbus'):
        t = in_scope(f'app-gnome-panpak.{app}-{os.getpid()}.scope', 'gdbus', 'call', '--session', '--dest', 'org.freedesktop.portal.Documents', '--object-path', '/org/freedesktop/portal/documents',
                     '--method', 'org.freedesktop.portal.Documents.RevokePermissions', some.group(1), f'panpak.{app}', "['read', 'write', 'grant-permissions', 'delete']")
        print('D   a revoke from the scope of the app:', 'refused (the portal takes the identity from the scope name)' if 'permission' in (t.stdout + t.stderr).lower() else 'allowed (this portal does not use the name of the scope)')
    if shutil.which('gdbus'):
        r = in_scope(f'app-gnome-panpak.{app}-{os.getpid() + 1}.scope', str(BIN / 'panpak'), 'remove', app)
        out = r.stdout
        need(r.returncode == 0, f'D: remove from the scope of the app failed: {r.stdout[-300:]}{r.stderr[-300:]}')
    else:
        out = lab.cli('remove', app).stdout
    need('file grants of the document portal' in out, f'D: remove says nothing about the grants: {out}')
    need(listing().endswith('{},)'), f'D: the grants are still there after the removal: {listing()}')
    need((docs / 'a.txt').read_text() == 'hello from the host\n' and (docs / 'new.txt').exists(), 'D: the files of the user were touched by the removal')
    print('D   the file dialog: open, close, save and a refused link, through the real portal and the document folder (a link to an ordinary file is followed, one to a hidden place is refused); remove takes the grants back: ok')


SENDER = r'''
# A file manager that starts a drag, as GTK 4 and Qt 6.12 do: StartTransfer (writable, autostop), AddFiles in groups of 16 descriptors; then it keeps its
# connection (the portal ends a transfer whose sender is gone) until its standard input closes. Prints the key. argv: writable (0 or 1), the paths.
import os, sys
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
N, P, I = "org.freedesktop.portal.Documents", "/org/freedesktop/portal/documents", "org.freedesktop.portal.FileTransfer"
opts = {"writable": GLib.Variant("b", sys.argv[1] == "1"), "autostop": GLib.Variant("b", True)}
key = bus.call_sync(N, P, I, "StartTransfer", GLib.Variant("(a{sv})", (opts,)), GLib.VariantType("(s)"), 0, 10000, None).unpack()[0]
paths = sys.argv[2:]
for i in range(0, len(paths), 16):
    fdl, idx = Gio.UnixFDList(), []
    for p in paths[i:i + 16]:
        fd = os.open(p, os.O_PATH | os.O_CLOEXEC)
        idx.append(fdl.append(fd))
        os.close(fd)
    bus.call_with_unix_fd_list_sync(N, P, I, "AddFiles", GLib.Variant("(saha{sv})", (key, idx, {})), None, 0, 10000, fdl, None)
print(key, flush=True)
sys.stdin.read()
'''


DOC_ADD = r'''
# Make a document of the portal for a file, as an app of Flatpak holds one: Documents.Add from the host. Prints the id. argv: the path.
import os, sys
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
fdl = Gio.UnixFDList()
fd = os.open(sys.argv[1], os.O_PATH | os.O_CLOEXEC)
idx = fdl.append(fd)
os.close(fd)
r, _ = bus.call_with_unix_fd_list_sync("org.freedesktop.portal.Documents", "/org/freedesktop/portal/documents", "org.freedesktop.portal.Documents", "Add",
                                       GLib.Variant("(hbb)", (idx, True, False)), GLib.VariantType("(s)"), 0, 10000, fdl, None)
print(r.unpack()[0], flush=True)
'''


def scenario_drag(lab):
    """G: files dropped on the app (drag and drop): a sender as GTK starts the transfer on the host, the app retrieves the files through the router and the actor."""
    rt = Path(lab.sess.rt)
    lab.sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.StartServiceByName', 'org.freedesktop.portal.Documents', '0')
    for _ in range(100):
        if (rt / 'doc/by-app').is_dir():
            break
        time.sleep(0.1)
    if not (rt / 'doc/by-app').is_dir():
        isolation.skip_part('privbus G', 'the document portal has no FUSE folder here')
        return None
    app = 'org.panpaktest.Drop'
    lab.install(app)
    src = lab.home / 'Dragged'
    (src / 'folder').mkdir(parents=True, exist_ok=True)
    (src / 'a.txt').write_text('dragged from the host\n')
    (src / 'ro.txt').write_text('read only for the user\n')
    (src / 'ro.txt').chmod(0o444)
    (src / 'b.txt').write_text('sent read only\n')
    (src / 'folder' / 'inside.txt').write_text('in a folder\n')
    many = src / 'many'
    many.mkdir(exist_ok=True)
    for i in range(300):
        (many / f'f{i:03}.txt').write_text(f'file {i}\n')
    sender_py = lab.work / 'sender.py'
    sender_py.write_text(SENDER)

    def drag(writable, *paths):
        p = subprocess.Popen([sys.executable, '-I', str(sender_py), '1' if writable else '0', *map(str, paths)], env=lab.env, stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        key = p.stdout.readline().strip()
        need(key, f'G: the sender gave no key: {p.stderr.read() if p.poll() is not None else "still running"}')
        return p, key

    def end(p):
        p.stdin.close()
        p.wait(timeout=10)

    # One file outside the view: the app gets a path in its document folder, reads the file and, since the user can write it, saves into it (as an
    # app of Flatpak may with a drag of GTK or Qt 6.12; the portal does not tell the runtime what the transfer asked, THREAT-MODEL.md).
    p, key = drag(True, src / 'a.txt')
    # The shape of the key says which portal this is: decimal digits before xdg-desktop-portal 1.22.1, 22 characters of base64 from it (THREAT-MODEL.md KL-7).
    print(f'G   the key of a drag on this portal: {len(key)} characters, {"decimal digits only" if key.isdigit() else "not only digits"}')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, 'appended by the app\n')
    need(r.get('has_owner') == 'ok (True,)' and r.get('owner') == "ok (':panpak.documents',)", f'G: the document portal for the app: {r}')
    need(r.get('count') == 1 and r.get('in_doc_folder') and r.get('content') == 'dragged from the host\n', f'G: one file: {r}; the runtime said: {lab.last_out[-400:]}')
    need(r.get('wrote') and (src / 'a.txt').read_text() == 'dragged from the host\nappended by the app\n', f'G: the app could not save into a file the user can write: {r}')
    need(r.get('start', '').startswith('error') and r.get('stop', '').startswith('error'), f'G: StartTransfer and StopTransfer were not refused: {r}')
    need(all('ServiceUnknown' in str(v) for v in r.get('documents_calls', {'x': 'missing'}).values()), f'G: a method of the document portal that names or adds documents was not refused by the proxy: {r.get("documents_calls")}')
    print('G   the naming methods of the document portal, from the app:', '; '.join(f'{k}: {str(v)[:90]}' for k, v in r['documents_calls'].items()))
    # The same key again: the transfer stopped at the first retrieval (autostop).
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('error' in r and 'count' not in r, f'G: the same key twice: {r}')
    end(p)
    # A transfer the sender opened read only, of a file the user can write: the app can write it too. The portal does not tell a host caller what
    # the sender asked, so the runtime follows the file dialog (a known limit, THREAT-MODEL.md KL-7; Flatpak would give it read only).
    p, key = drag(False, src / 'b.txt')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, 'appended by the app\n')
    need(r.get('in_doc_folder') and r.get('wrote') and (src / 'b.txt').read_text() == 'sent read only\nappended by the app\n', f'G: a read-only transfer of a writable file: {r}')
    end(p)
    # A file the user cannot write: read only for the app too.
    p, key = drag(False, src / 'ro.txt')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, 'appended by the app\n')
    need(r.get('content') == 'read only for the user\n' and not r.get('wrote') and r.get('write_error'), f'G: a file the user cannot write: {r}')
    need((src / 'ro.txt').read_text() == 'read only for the user\n', 'G: a read-only file changed')
    end(p)
    # A folder: the app lists it and makes a file in it.
    p, key = drag(True, src / 'folder')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, 'new in the folder\n')
    need(r.get('count') == 1 and r.get('listing') == ['inside.txt'], f'G: a folder: {r}; the runtime said: {lab.last_out[-400:]}')
    need(r.get('wrote') and (src / 'folder' / 'new.txt').read_text() == 'new in the folder\n', f'G: a file made in a dropped folder: {r}')
    end(p)
    # Three hundred files in one drag: they come in several parts and groups of descriptors, in order.
    files = sorted(many.iterdir())
    p, key = drag(False, *files)
    t0 = time.monotonic()
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '', timeout=120)
    print(f'G   300 files in one drag: {time.monotonic() - t0:.2f} s for the start of the app and the retrieval')
    need(r.get('count') == 300 and r.get('in_doc_folder') and r.get('content') == 'file 0\n' and r.get('last') == 'file 299\n', f'G: 300 files: {r}; the runtime said: {lab.last_out[-3000:]}')
    end(p)
    # A key that is not of a drag: nothing is given.
    before = len(list((rt / 'doc/by-app' / f'panpak.{app}').iterdir()))
    r = lab.run(app, 'drag', '-', 0, 'k:Nn0tAKeyOfAnyDrag0000', '')
    need('error' in r and len(list((rt / 'doc/by-app' / f'panpak.{app}').iterdir())) == before, f'G: an invented key: {r}')
    # The destination decides, never a link (the sender has already followed it): a link the app could have planted, to a hidden file, to a hidden folder or to a
    # whole main folder, gives nothing; so does the whole main folder itself. The runtime says why on its standard error (and in a notification, not seen here).
    (lab.home / '.hidden-g' / 'conf').mkdir(parents=True, exist_ok=True)
    (lab.home / '.hidden-g' / 'secret.txt').write_text('secret\n')
    (lab.home / 'Pictures').mkdir(exist_ok=True)
    (lab.home / 'Pictures' / 'p.txt').write_text('a picture\n')
    for name, target, said in (('to-hidden-file', lab.home / '.hidden-g' / 'secret.txt', 'hidden or inside a hidden folder'), ('to-hidden-folder', lab.home / '.hidden-g' / 'conf', 'hidden or inside a hidden folder'),
                               ('to-pictures', lab.home / 'Pictures', 'whole Pictures folder'), (None, lab.home / 'Pictures', 'whole Pictures folder'),
                               (None, lab.home, 'whole home folder')):
        path = target
        if name:
            path = src / f'link-{name}'
            if not path.is_symlink():
                path.symlink_to(target)
        p, key = drag(True, path)
        r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
        need('count' not in r and 'error' in r, f'G: {path} -> {target} was given: {r}')
        need(said in lab.last_out, f'G: the runtime did not say why {path} was refused: {lab.last_out[-400:]}')
        end(p)
    # An app that can write Pictures (its permission `xdg_dirs` pictures rw) gets the whole folder: it reaches it already.
    lab.install('org.panpaktest.DropPics', '[[permissions.xdg_dirs]]\nname = "pictures"\naccess = "rw"\n')
    p, key = drag(True, lab.home / 'Pictures')
    r = lab.run('org.panpaktest.DropPics', 'drag', '-', 0, 'k:' + key, '')
    need(r.get('count') == 1 and r.get('listing') == ['p.txt'], f'G: Pictures for an app that can write it: {r}; the runtime said: {lab.last_out[-400:]}')
    end(p)
    # A drag of 20 files whose 18th is refused (a link to a hidden file) gives nothing: not even the first 17, though the files go to the portal
    # 16 at a time.
    part = src / 'part'
    part.mkdir(exist_ok=True)
    for k in range(20):
        f = part / f'p{k:02}.txt'
        if k == 17:
            if not f.is_symlink():
                f.symlink_to(lab.home / '.hidden-g' / 'secret.txt')
        else:
            f.write_text(f'part {k}\n')
    docs_before = sorted(x.name for x in (rt / 'doc/by-app' / f'panpak.{app}').iterdir())
    p, key = drag(True, *sorted(part.iterdir()))
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'error' in r, f'G: a drag with a refused 18th file gave files: {r}')
    need(sorted(x.name for x in (rt / 'doc/by-app' / f'panpak.{app}').iterdir()) == docs_before, 'G: a refused drag left documents for the app')
    end(p)
    # A folder the app has read only is refused whole: the drag would give it write.
    lab.install('org.panpaktest.DropPicsRo', '[[permissions.xdg_dirs]]\nname = "pictures"\naccess = "ro"\n')
    p, key = drag(True, lab.home / 'Pictures')
    r = lab.run('org.panpaktest.DropPicsRo', 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'whole Pictures folder' in lab.last_out, f'G: Pictures for an app that has it read only: {r}; {lab.last_out[-300:]}')
    end(p)
    # The runtime folder of the user and all it holds are part of the system: a file there is refused.
    (rt / 'dragged-from-run.txt').write_text('in the runtime folder\n')
    p, key = drag(True, rt / 'dragged-from-run.txt')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'part of the system' in lab.last_out, f'G: a file of the runtime folder was given: {r}; {lab.last_out[-300:]}')
    end(p)
    # The gvfs folder of the runtime folder counts as a tree of shares only when it is a FUSE mount (GVfs): a plain folder with that name is part
    # of the runtime folder, refused with all it holds. A real share is tested on a VM (docs/bench-data/drag-and-drop-2026-12-21).
    share = rt / 'gvfs' / 'sftp:host=localhost'
    share.mkdir(parents=True, exist_ok=True)
    (share / 'remote.txt').write_text('on a share\n')
    for path in (share / 'remote.txt', rt / 'gvfs'):
        p, key = drag(True, path)
        r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
        need('count' not in r and 'part of the system' in lab.last_out, f'G: {path} in a plain gvfs folder was given: {r}; {lab.last_out[-300:]}')
        end(p)
    # A file on a removable drive passes (/run/media/<user> or /media/<user>, when a drive the user can write is mounted there; else skipped).
    user = os.environ.get('USER') or pwd.getpwuid(os.getuid()).pw_name
    media = next((d for base in (Path('/run/media') / user, Path('/media') / user)
                  if base.is_dir() for d in sorted(base.iterdir()) if d.is_dir() and os.access(d, os.W_OK)), None)
    if media is None:
        isolation.skip_part('privbus G: a file on a removable drive', 'no drive the user can write under /run/media or /media')
    else:
        f = media / f'panpak-drag-test-{os.getpid()}.txt'
        f.write_text('on a removable drive\n')
        try:
            p, key = drag(True, f)
            r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
            need(r.get('count') == 1 and r.get('content') == 'on a removable drive\n', f'G: a file on a removable drive: {r}; {lab.last_out[-300:]}')
            end(p)
        finally:
            f.unlink()
    # A file inside a main folder passes.
    p, key = drag(True, lab.home / 'Pictures' / 'p.txt')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need(r.get('count') == 1 and r.get('content') == 'a picture\n', f'G: a file in a main folder: {r}; the runtime said: {lab.last_out[-400:]}')
    end(p)
    def refused(path, said, what, writable=True):
        p, key = drag(writable, path)
        r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
        need('count' not in r and 'error' in r, f'G: {what} ({path}) was given: {r}')
        need(said in lab.last_out, f'G: {what} ({path}): the runtime did not say {said!r}: {lab.last_out[-400:]}')
        end(p)

    def given(path, content, what):
        p, key = drag(True, path)
        r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
        # The app reads the start of a file only: a longer file is compared on that start.
        got = r.get('content')
        need(r.get('count') == 1 and got and content.startswith(got) and (got == content or len(got) >= 64), f'G: {what} ({path}): {r}; the runtime said: {lab.last_out[-400:]}')
        end(p)

    def put(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    hidden, programs, system, wide = 'hidden or inside a hidden folder', 'programs keep their settings and data there', 'part of the system', 'far more than one task needs'
    # Rows 7, 8, 21: a hidden name at any depth (a project's .env, the trash folder of a drive), not only in the home folder.
    refused(put(src / 'project' / '.env', 'TOKEN=x\n'), hidden, 'a hidden file in a project')
    refused(put(src / 'drive' / '.Trash-1000' / 'files' / 'old.txt', 'deleted\n'), hidden, 'a file in the trash of a drive')
    # Row 10: the visible parts of ~/snap pass, the hidden ones do not.
    given(put(lab.home / 'snap' / 'firefox' / 'common' / 'Downloads' / 'got.txt', 'downloaded by a snap\n'), 'downloaded by a snap\n', 'a visible file in ~/snap')
    refused(put(lab.home / 'snap' / 'firefox' / 'common' / '.mozilla' / 'key4.db', 'keys\n'), hidden, 'a hidden folder in ~/snap')
    # Rows 9 and 11: where programs keep their data: ~/.var/app (also its visible parts) and the data folder of the user, Panpak's own included.
    refused(put(lab.home / '.var' / 'app' / 'org.example.App' / 'Documents' / 'work.txt', 'work\n'), programs, 'a file in ~/.var/app')
    refused(put(lab.home / '.local' / 'share' / 'panpak' / 'g-data.txt', 'data\n'), programs, 'a file of the data folder')
    # Row 33: folders whose programs the system runs, files inside included.
    refused(put(lab.home / 'bin' / 'tool', '#!/bin/sh\n'), 'a folder of programs that your system runs', 'a file in ~/bin')
    refused(put(lab.home / 'Applications' / 'x.AppImage', 'image\n'), 'a folder of programs that your system runs', 'a file in ~/Applications')
    # Row 6: the home folder and every folder that holds it, the root included.
    for path in (lab.home.parent, Path('/')):
        refused(path, 'whole home folder, or a folder that contains it', 'a folder that holds the home folder')
    # Rows 17, 22, 32: folders that hold far more than a task needs, as a whole; their files pass.
    refused(Path('/var/tmp'), wide, '/var/tmp as a whole')
    refused(Path('/etc'), wide, '/etc as a whole')
    if Path('/mnt').is_dir():
        refused(Path('/mnt'), wide, '/mnt as a whole')
    given(Path('/etc/os-release'), Path('/etc/os-release').read_text(), 'a file of /etc')
    # Rows 23, 30, 31: the runtime folder as a whole, the rest of /run, the kernel and the devices.
    for path in (rt, Path('/run/lock'), Path('/proc/version'), Path('/dev/shm')):
        refused(path, system, 'a place of the system')
    # Row 19: a folder of the user in /tmp that holds a socket (here in the lab's home folder, when it is under /tmp).
    if str(lab.home).startswith(('/tmp/', '/var/tmp/')):
        socks = src / 'agent-sockets'
        socks.mkdir(exist_ok=True)
        sock = socket.socket(socket.AF_UNIX)
        if not (socks / 'agent.sock').exists():
            sock.bind(str(socks / 'agent.sock'))
        refused(socks, system, 'a folder of sockets in /tmp')
        sock.close()
    else:
        isolation.skip_part('privbus G: a folder of sockets in /tmp', 'the home folder of the lab is not under /tmp')
    # P1: a main folder that is a link to another disk: the sender opens it through the link, the portal gives the real path, the files pass and
    # the folder as a whole is refused as a main folder. A file swapped for a link after the sender offered it is refused.
    disk = lab.home / 'disk' / 'Music'
    put(disk / 'song.txt', 'a song\n')
    if not (lab.home / 'Music').is_symlink():
        (lab.home / 'Music').symlink_to(disk)
    given(lab.home / 'Music' / 'song.txt', 'a song\n', 'a file of a main folder that is a link')
    refused(lab.home / 'Music', 'whole Music folder', 'a main folder that is a link')
    swap = put(src / 'swapped.txt', 'the file the sender offered\n')
    p, key = drag(True, swap)
    swap.unlink()
    swap.symlink_to(lab.home / '.hidden-g' / 'secret.txt')
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'it was replaced by a link while it was being passed' in lab.last_out, f'G: a file swapped for a link: {r}; {lab.last_out[-400:]}')
    end(p)
    swap.unlink()
    # P5: a file deleted after the sender offered it, and more than 4096 files: nothing is given, and the runtime says why.
    gone = put(src / 'gone.txt', 'soon deleted\n')
    p, key = drag(True, gone)
    gone.unlink()
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'did not receive the files: the file no longer exists' in lab.last_out, f'G: a deleted file: {r}; {lab.last_out[-400:]}')
    end(p)
    lots = src / 'lots'
    lots.mkdir(exist_ok=True)
    for i in range(4097):
        f = lots / f'{i:04}'
        if not f.exists():
            f.write_text('x')
    p, key = drag(False, *sorted(lots.iterdir()))
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '', timeout=300)
    need('count' not in r and 'there are more than 4096 of them' in lab.last_out, f'G: 4097 files: {r}; {lab.last_out[-400:]}')
    end(p)
    # H6: a file the runtime cannot open (its mode changed after the sender offered it): nothing is given, and the runtime says why.
    locked = put(src / 'locked.txt', 'soon unreadable\n')
    p, key = drag(False, locked)
    locked.chmod(0)
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, '')
    need('count' not in r and 'did not receive the files: Panpak cannot open one of the files' in lab.last_out, f'G: a file that cannot be opened: {r}; {lab.last_out[-400:]}')
    end(p)
    locked.chmod(0o600)
    # H1: a folder that holds a protected place below its top is not given whole: a main folder (Music on ~/disk, above), a folder of programs on
    # PATH, a folder of program data moved there (here PASSWORD_STORE_DIR: the data folder cannot move in the lab, Panpak keeps its apps there; the
    # rule reads both the same way). Their other files and folders pass.
    refused(lab.home / 'disk', 'it holds ~/disk/Music', 'a folder that holds a main folder')
    tools_bin = lab.home / 'src' / 'tools' / 'bin'
    put(tools_bin / 'run.sh', '#!/bin/sh\n')
    put(lab.home / 'src' / 'tools' / 'README', 'tools\n')
    put(lab.home / 'sync' / 'pass' / 'site.gpg', 'a password\n')
    put(lab.home / 'sync' / 'notes' / 'n.txt', 'a note\n')
    saved = dict(lab.env)
    lab.env['PATH'] = f'{lab.env.get("PATH", "/usr/bin:/bin")}:{tools_bin}'
    lab.env['PASSWORD_STORE_DIR'] = str(lab.home / 'sync' / 'pass')
    try:
        refused(lab.home / 'src' / 'tools', 'it holds ~/src/tools/bin', 'a folder that holds a folder of programs on PATH')
        refused(lab.home / 'src', 'it holds ~/src/tools/bin', 'a folder above a folder of programs on PATH')
        refused(tools_bin / 'run.sh', 'a folder of programs that your system runs', 'a file in a folder of programs on PATH')
        given(lab.home / 'src' / 'tools' / 'README', 'tools\n', 'a file next to a folder of programs')
        refused(lab.home / 'sync', 'it holds ~/sync/pass', 'a folder that holds moved program data')
        refused(lab.home / 'sync' / 'pass' / 'site.gpg', programs, 'a file of moved program data')
        given(lab.home / 'sync' / 'notes' / 'n.txt', 'a note\n', 'a file next to moved program data')
    finally:
        lab.env.clear()
        lab.env.update(saved)
    # H2: launchers directly on the desktop are run by the desktop: refused; other files there pass.
    refused(put(lab.home / 'Desktop' / 'g-app.desktop', '[Desktop Entry]\nType=Application\nExec=true\n'), 'a folder of programs that your system runs', 'a launcher on the desktop')
    given(put(lab.home / 'Desktop' / 'g-note.txt', 'on the desktop\n'), 'on the desktop\n', 'a file on the desktop')
    # Row 16: a work folder of File Roller (made here by hand): its files pass, hidden names in it do not.
    given(put(lab.home / '.fr-AbC123' / 'photo.txt', 'out of an archive\n'), 'out of an archive\n', 'a file in a work folder of File Roller')
    refused(put(lab.home / '.fr-AbC123' / '.secret', 'hidden\n'), hidden, 'a hidden file in a work folder of File Roller')
    # Rows 17, 18, 22: /tmp, /media and /run/media as a whole (the lab's home under /tmp makes /tmp a folder that holds the home folder); a file of
    # /var/tmp passes.
    refused(Path('/tmp'), 'whole home folder' if str(lab.home).startswith('/tmp/') else wide, '/tmp as a whole')
    for path in (Path('/media'), Path('/run/media'), Path('/media') / user, Path('/run/media') / user):
        if path.is_dir():
            refused(path, wide, f'{path} as a whole')
    vt = Path('/var/tmp') / f'panpak-drag-test-{os.getpid()}.txt'
    vt.write_text('in /var/tmp\n')
    try:
        given(vt, 'in /var/tmp\n', 'a file of /var/tmp')
    finally:
        vt.unlink()
    # Row 27: a document of the portal (a drag from an app of Flatpak) stands for its real file: a document of a plain file passes, read only; one of
    # a hidden file is refused. Portals before 1.19 do not say the real file: refused.
    doc_add = lab.work / 'doc_add.py'
    doc_add.write_text(DOC_ADD)
    def document(path):
        out = subprocess.run([sys.executable, '-I', str(doc_add), str(path)], env=lab.env, capture_output=True, text=True, timeout=30)
        need(out.returncode == 0, f'G: the document portal did not add {path}: {out.stderr}')
        return rt / 'doc' / out.stdout.strip() / path.name
    plain = put(src / 'shared-by-flatpak.txt', 'shared through the portal\n')
    via_doc = document(plain)
    old_portal = 'this version of the portal does not say which real file it is'
    p, key = drag(True, via_doc)
    r = lab.run(app, 'drag', '-', 0, 'k:' + key, 'appended by the app\n')
    if old_portal in lab.last_out:
        isolation.skip_part('privbus G: a document of the portal is given', 'this portal does not say which real file it is (before 1.19): the drag is refused, as it must be there')
        end(p)
    else:
        need(r.get('count') == 1 and r.get('content') == 'shared through the portal\n' and not r.get('wrote'), f'G: a document of a plain file: {r}; {lab.last_out[-400:]}')
        need(plain.read_text() == 'shared through the portal\n', 'G: a document given read only was changed')
        end(p)
        refused(document(lab.home / '.hidden-g' / 'secret.txt'), hidden, 'a document of a hidden file')
        # M1: a folder of the portal's own tree (the folder of one document) is part of the system: the portal would name for it the folder that
        # holds the file.
        refused(via_doc.parent, system, 'the folder of a document in the tree of the portal')
    print('G   drag and drop: a file saved into, a read-only transfer, a read-only file, a folder, 300 files, the key used twice, an invented key, the calls that start a drag,'
          ' links to hidden places and to a main folder, a main folder and the home refused, a main folder given to an app that can write it and refused to one that reads it, a refused 18th file that gives nothing, a file of the runtime folder refused, a plain gvfs folder and its files refused, a file on a removable drive given (or skipped, above), a file in a main folder given,'
          ' hidden names at any depth, ~/snap, ~/.var/app, the data folder, ~/bin and ~/Applications, the folders that hold the home, /var/tmp, /etc and /mnt whole, a file of /etc, the runtime folder, /run/lock, /proc and /dev, a folder of sockets, a main folder that is a link, a file swapped for a link, a deleted file, 4097 files, a file that cannot be opened,'
          ' folders that hold a main folder, a folder of programs on PATH or moved program data, a launcher on the desktop, a work folder of File Roller, /tmp, /media and /run/media whole, a file of /var/tmp, documents of the portal and the folder of a document')


def scenario_editor(lab):
    """T: a text editor with no folder permission, through the document portal: open, change, save, save as, close and open it again from its recent files; the
    second document in the same folder stays out of reach."""
    rt = Path(lab.sess.rt)
    lab.sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.StartServiceByName', 'org.freedesktop.portal.Documents', '0')
    for _ in range(100):
        if (rt / 'doc/by-app').is_dir():
            break
        time.sleep(0.1)
    if not (rt / 'doc/by-app').is_dir():
        isolation.skip_part('privbus T', 'the document portal has no FUSE folder here')
        return None
    app = 'org.panpaktest.Editor'
    lab.install(app)  # no xdg_dirs, no home_paths: the dialog is the only way to a file
    docs = lab.home / 'EditorDocs'
    docs.mkdir(exist_ok=True)
    (docs / 'a.txt').write_text('first document\n')
    (docs / 'b.txt').write_text('second document, not chosen\n')
    answer = Path(str(lab.sess.log) + '.chooser')
    uri = lambda p: 'file://' + str(p)
    unreachable = lambda v: str(v).startswith('error:')
    def edit(path, text):
        # The host path goes with a prefix: an argument that is an existing file would be shared by the stub (files given at the start).
        return lab.run(app, 'docedit', '-', 0, path, text, 'b.txt', 'h:' + str(docs / 'b.txt'))
    # Open a.txt with the dialog.
    answer.write_text(uri(docs / 'a.txt') + '\n')
    r = lab.run(app, 'dialog', 'OpenFile', 0, 'h:' + str(docs / 'a.txt'), '')
    need(r['answers'] and r['answers'][0][0] == 0 and r.get('in_doc_folder') and r.get('content') == 'first document\n', f'T: open: {r}; {lab.last_out[-300:]}')
    a_doc = r['uri'][len('file://'):]
    # Change and save over it (a temporary file and a rename in the folder of the document, as GLib does).
    r = edit(a_doc, 'first document, edited\n')
    need(r['before'] == 'ok:first document\n' and r['replace'] == 'ok:replaced' and r['after'] == 'ok:first document, edited\n', f'T: save over the document: {r}')
    need((docs / 'a.txt').read_text() == 'first document, edited\n', 'T: the file on the host after the save')
    # The second document in the same folder is out of reach: by the address of the document, by its path on the host, in the listing, and nothing can be made next to it.
    need(unreachable(r['sibling_in_folder']) and unreachable(r['sibling_on_host']), f'T: the second document is reachable: {r}')
    need(r['listing'] == 'ok:a.txt', f'T: the folder of the document lists more than the document: {r["listing"]}')
    need(unreachable(r['create_next_to_it']) or not (docs / 'other-new.txt').exists(), f'T: a file was made next to the document: {r["create_next_to_it"]}')
    need((docs / 'b.txt').read_text() == 'second document, not chosen\n' and not (docs / 'other-new.txt').exists(), 'T: the second document was touched')
    # Save as: a new name, chosen in the dialog, in the same folder.
    answer.write_text(uri(docs / 'c.txt') + '\n')
    r = lab.run(app, 'dialog', 'SaveFile', 0, 'h:' + str(docs / 'c.txt'), 'saved as\n')
    need(r.get('wrote') and (docs / 'c.txt').read_text() == 'saved as\n' and r.get('in_doc_folder'), f'T: save as: {r}; {lab.last_out[-300:]}')
    c_doc = r['uri'][len('file://'):]
    r = edit(c_doc, 'saved as, edited\n')
    need(r['replace'] == 'ok:replaced' and (docs / 'c.txt').read_text() == 'saved as, edited\n', f'T: save over the new file: {r}')
    need(unreachable(r['sibling_in_folder']) and unreachable(r['sibling_on_host']) and r['listing'] == 'ok:c.txt', f'T: next to the new file: {r}')
    # Close and open again from the recent files of the app (a new process with no dialog): the addresses it kept still work, and still only for these files.
    for doc, host, before, after in ((a_doc, 'a.txt', 'first document, edited\n', 'first document, edited again\n'), (c_doc, 'c.txt', 'saved as, edited\n', 'saved as, edited again\n')):
        r = edit(doc, after)
        need(r['before'] == 'ok:' + before, f'T: reopened {host} from its recent files: {r}; the runtime said: {lab.last_out[-300:]}')
        need(r['replace'] == 'ok:replaced' and (docs / host).read_text() == after, f'T: save after the reopen of {host}: {r}')
        need(unreachable(r['sibling_in_folder']) and unreachable(r['sibling_on_host']), f'T: the second document after the reopen of {host}: {r}')
    # The control that shows the test can tell: an app that was given the folder (what the old recipe did with `xdg_dirs = documents`) reads the second document and makes files.
    app2 = 'org.panpaktest.Editor2'
    lab.install(app2, '[[permissions.home_paths]]\npath = "EditorDocs"\naccess = "rw"\n')
    r = lab.run(app2, 'docedit', '-', 0, 'h:' + str(docs / 'a.txt'), 'control\n', 'b.txt', 'h:' + str(docs / 'b.txt'))
    need(r['sibling_in_folder'] == 'ok:second document, not chosen\n' and r['sibling_on_host'].startswith('ok:'), f'T: the control (an app that has the folder) does not reach the second document: {r}')
    (docs / 'a.txt').write_text('first document, edited again\n')
    (docs / 'other-new.txt').unlink(missing_ok=True)
    print('T   an editor with no folder permission: open, change and save over, save as, and open again from its recent files, through the document portal; the second document in the folder stays out of reach: ok')


def scenario_mpris(lab):
    mid = 'org.panpaktest.Player'
    lab.install(mid, '[permissions]\nmpris = true\n')
    alias = 'org.mpris.MediaPlayer2.panpak.org_panpaktest_Player'
    p = lab.start(mid, 'mpris', '-', 5)
    for _ in range(100):
        if lab.owner(alias) is not None or p.poll() is not None:
            break
        time.sleep(0.1)
    need(lab.owner(alias) is not None, 'M: no alias on the host bus')
    need(lab.owner('org.mpris.MediaPlayer2.vlc') is None and lab.owner('org.mpris.MediaPlayer2.other') is None, 'M: a name the app chose is on the host bus')
    r = lab.finish(p, mid, 'mpris')
    need(r['codes'] == [1, 1], f'M: {r}')
    print('M   a media player gets one alias with the id, never its own name: ok')


class FakeCupsd:
    """A stand-in for cupsd on a socket of the lab: it records every request that reaches it and answers each with IPP success."""

    def __init__(self, path):
        import socket
        import threading
        self.path, self.got = path, []
        path.unlink(missing_ok=True)
        self.srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.srv.bind(str(path))
        self.srv.listen(128)
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        import threading
        while True:
            try:
                c, _ = self.srv.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(c,), daemon=True).start()

    def serve(self, c):
        buf = b''
        c.settimeout(20)
        try:
            while True:
                while b'\r\n\r\n' not in buf:
                    d = c.recv(65536)
                    if not d:
                        return
                    buf += d
                head, buf = buf.split(b'\r\n\r\n', 1)
                n = next((int(line.split(b':', 1)[1]) for line in head.split(b'\r\n') if line.lower().startswith(b'content-length:')), 0)
                while len(buf) < n:
                    d = c.recv(65536)
                    if not d:
                        return
                    buf += d
                body, buf = buf[:n], buf[n:]
                self.got.append(head + b'\r\n\r\n' + body)
                ipp = bytes([2, 0, 0, 0]) + body[4:8] + bytes([1, 0x47, 0, 18]) + b'attributes-charset' + bytes([0, 5]) + b'utf-8' + bytes([3])
                c.sendall(b'HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: %d\r\n\r\n' % len(ipp) + ipp)
        except OSError:
            return
        finally:
            c.close()

    def close(self):
        self.srv.close()
        self.path.unlink(missing_ok=True)


def scenario_printing(lab):
    app = 'org.panpaktest.Printer'
    lab.install(app, '[permissions]\nprinting = true\n')
    fake = FakeCupsd(lab.work / 'cupsd.sock')
    lab.env['CUPS_SERVER'] = str(fake.path)
    try:
        r = lab.run(app, 'print', 'full')
    finally:
        fake.close()
    need(r['exists'], f'K: no print socket in the view of an app with the permission: {r}')
    need(r['cups_server'] == '/run/cups/cups.sock', f'K: CUPS_SERVER of the app: {r["cups_server"]!r}')
    need(r['allowed'].get('status') == 'HTTP/1.1 200 OK' and r['allowed']['body'][4:8] == '0000', f'K: CUPS-Get-Printers: {r["allowed"]}')
    need(r['cancel'].get('status') == 'HTTP/1.1 200 OK' and r['cancel']['body'][4:8] == '0401' and r['cancel_closed'], f'K: Cancel-Job: {r["cancel"]} closed {r["cancel_closed"]}')
    need(r['admin'].get('status') == 'HTTP/1.1 403 Forbidden', f'K: GET /admin/: {r["admin"]}')
    need(r['bare_lf'].get('status') == 'HTTP/1.1 400 Bad Request', f'K: a request with bare line feeds: {r["bare_lf"]}')
    need(r['continue'] == 'HTTP/1.1 100 Continue\r\n\r\n' and r['create'].get('status') == 'HTTP/1.1 200 OK', f'K: Create-Job with Expect: {r["continue"]!r} {r["create"]}')
    import pwd
    user = pwd.getpwuid(os.getuid()).pw_name.encode()
    name_attr = bytes([0x42, 0, 20]) + b'requesting-user-name' + len(user).to_bytes(2, 'big') + user
    heads = [g.split(b'\r\n\r\n', 1)[0].decode('latin-1') for g in fake.got]
    bodies = [g.split(b'\r\n\r\n', 1)[1] for g in fake.got]
    need(heads == ['POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: %d' % (10 + len(name_attr)),
                   'POST /printers/office HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: %d' % (10 + len(name_attr)),
                   'POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: %d' % (10 + len(name_attr))],
         f'K: what reached cupsd: {heads}')
    need([b[2:4] for b in bodies] == [b'\x40\x02', b'\x00\x05', b'\x40\x02'], f'K: the operations that reached cupsd: {fake.got}')
    # Every request carries the user's name, once, and the names the app wrote do not reach cupsd (KL-46 is closed).
    need(all(b[8:9] == b'\x01' and b[9:] == name_attr + b'\x03' for b in bodies), f'K: the user name in the requests: {bodies}')
    need(r['full'].get('status') == 'HTTP/1.1 503 Service Unavailable', f'K: a connection beyond the 32 of an app: {r["full"]}')
    need(r['after_full'].get('status') == 'HTTP/1.1 200 OK', f'K: a connection after the others closed: {r["after_full"]}')
    # No cupsd: the app is told at once.
    lab.env['CUPS_SERVER'] = str(lab.work / 'no-cupsd.sock')
    r = lab.run(app, 'print', 'nocups')
    need(r['nocups'].get('status') == 'HTTP/1.1 503 Service Unavailable' and r['nocups_s'] < 2, f'K: no cupsd: {r["nocups"]} after {r["nocups_s"]:.2f} s')
    waited = r['nocups_s']
    del lab.env['CUPS_SERVER']
    # An app without the permission has no print socket.
    r = lab.run('org.panpaktest.Squat', 'print', 'full')
    need(not r['exists'], 'K: an app without the permission has a print socket')
    print(f'K   printing: the filter passes the print requests, answers the others, says at once that cupsd is missing (answer after {waited:.3f} s): ok')


def scenario_a11y(lab):
    r = lab.run('org.panpaktest.Portal', 'a11y', '-')
    if not r.get('addr'):
        isolation.skip_part('privbus X', 'no accessibility bus on this machine')
        return
    need(r['registered_events'] == 'ok', f'X: {r}')
    need(r['root_children'] == 'refused' and r['register_event'] == 'refused' and r['key_notify'] == 'refused', f'X: the app could do more than it should: {r}')
    need('ok' not in r['others'], f'X: other applications could be called: {r["others"]}')
    print('X   the app finds the accessibility bus and cannot read or command other applications: ok')


def skip(why):
    """The lab cannot run here: a message and success, unless the job requires it (PANPAK_REQUIRE_LAB=1)."""
    if dbus_lab.required():
        print(f'FAIL: the lab is required here (PANPAK_REQUIRE_LAB=1): {why}')
        sys.exit(1)
    isolation.skip(why)


def load_1min():
    return float(open('/proc/loadavg').read().split()[0])


def cpu_pressure_some_avg10():
    """`some avg10` of /proc/pressure/cpu (percent of time some task waited for a CPU, last 10 s), or None when the kernel does not give the file."""
    try:
        for line in open('/proc/pressure/cpu'):
            if line.startswith('some '):
                return float(dict(kv.split('=') for kv in line.split()[1:])['avg10'])
    except OSError:
        pass
    return None


def wait_for_quiet(limit=0.5, pressure_limit=1.0, wait_s=300):
    """The load average of the last minute and the CPU pressure (`some avg10`), read just before a run. A bench does not start above `limit` or above
    `pressure_limit`: it waits, then stops and says so. Without /proc/pressure/cpu only the load is checked, and it says so (once). Returns (load, pressure or None)."""
    t_end = time.time() + wait_s
    if cpu_pressure_some_avg10() is None and not getattr(wait_for_quiet, 'said', False):
        print('/proc/pressure/cpu is not available: only the load average is checked')
        wait_for_quiet.said = True
    while True:
        load, psi = load_1min(), cpu_pressure_some_avg10()
        if load <= limit and (psi is None or psi < pressure_limit):
            return load, psi
        if time.time() > t_end:
            raise SystemExit(f'the machine is not quiet: load average {load} (limit {limit}), CPU pressure some avg10 {psi} (limit {pressure_limit}) for {wait_s} s; no measure was made')
        time.sleep(10)


def bench_rawlat(lab, csv_path, rounds=3):
    """The round trip of a `Ping` to the bus daemon of the lab over a raw socket, 1000 counted pings per run: with no layer (the probe outside, on the bus
    of the lab) and through the layer (the probe in the sandbox of an app), alternating, `rounds` times, in this one session. Adds a series to the CSV
    (an existing file keeps its series). The load average of the last minute and the CPU pressure (`some avg10`) are read before every run; a run does not start above load 0.5 or pressure 1.0."""
    import csv
    import hashlib
    import platform
    probe = lab.work / 'rawlat-probe.py'
    probe.write_text(PROBE)
    nolayer_rt = Path(tempfile.mkdtemp(prefix='rl-', dir=f'/run/user/{os.getuid()}'))
    try:
        (nolayer_rt / 'bus').symlink_to(lab.sess.addr[len('unix:path='):])
        data = lab.work / 'rawlat-data'
        data.mkdir()
        rows = []
        for rnd in range(1, rounds + 1):
            load, psi = wait_for_quiet()
            env = dict(lab.env, XDG_RUNTIME_DIR=str(nolayer_rt), XDG_DATA_HOME=str(data))
            subprocess.run([sys.executable, str(probe), 'rawlat', 'x', '0'], env=env, check=True, timeout=120, stdin=subprocess.DEVNULL)
            r = json.loads((data / 'probe-rawlat.json').read_text())
            rows.append((rnd, 'no layer', load, psi, r['median_us'], r['p99_us']))
            load, psi = wait_for_quiet()
            r = lab.run('org.panpaktest.Squat', 'rawlat', 'x', 0)
            rows.append((rnd, 'through the layer (product)', load, psi, r['median_us'], r['p99_us']))
    finally:
        subprocess.run(['chmod', '-R', 'u+rwX', str(nolayer_rt)], capture_output=True)
        isolation.safe_rmtree(nolayer_rt, nolayer_rt.parent)
    cpu = next((l.split(':', 1)[1].strip() for l in open('/proc/cpuinfo') if l.startswith('model name')), '?')
    meta = (time.strftime('%Y-%m-%d'), f'{cpu} / {platform.release()} / {os.cpu_count()} threads')
    cmd = 'python3 tests/privbus.py --rawlat docs/bench-data/privbus-rawlat.csv'
    # The build the product figures belong to: the commit as `git describe` says it now ("-dirty" if the tree has changes), the last commit that touched the
    # code, and the hash of the two binaries. Build the release from that commit just before the series, so that they agree.
    describe = subprocess.run(['git', 'describe', '--always', '--dirty'], cwd=ROOT, capture_output=True, text=True).stdout.strip() or '?'
    code_commit = subprocess.run(['git', 'log', '-1', '--format=%h', '--', 'panpak', 'panpak-core', 'panpak-stub', 'Cargo.toml', 'Cargo.lock'], cwd=ROOT, capture_output=True, text=True).stdout.strip() or '?'
    sums = ' '.join(hashlib.sha256((BIN / b).read_bytes()).hexdigest() for b in ('panpak', 'panpak-stub'))
    old = []
    if Path(csv_path).exists():
        with open(csv_path, newline='') as f:
            old = list(csv.reader(f))[1:]
    series = 1 + max([int(r[0]) for r in old] or [0])
    header = ['series', 'date', 'machine', 'command', 'build', 'last_code_commit', 'binary_sha256_panpak_and_stub', 'round', 'configuration', 'load_1min_before', 'median_us', 'p99_us', 'cpu_pressure_some_avg10_before']
    date, machine = meta
    with open(csv_path, 'w', newline='') as f:
        w = csv.writer(f, lineterminator='\n')
        w.writerow(header)
        # Series made before this column existed keep what was written then; the new column says so.
        w.writerows(r + ['not recorded'] * (len(header) - len(r)) for r in old)
        for rnd, cfg, load, psi, med, p99 in rows:
            w.writerow([series, date, machine, cmd, describe, code_commit, sums, rnd, cfg, load, med, p99, 'not available' if psi is None else psi])
    for rnd, cfg, load, psi, med, p99 in rows:
        print(f'series {series} round {rnd}  {cfg:30s} load {load:4.2f} psi {psi}  median {med:6.1f} us  p99 {p99:6.1f} us')


def main():
    # `--only A,B,C,F` runs those scenarios: A, B, C, F (F11, F22 and F23), S, R (life cycle), E, I, L, P, D, G (drag and drop), T, M, K, X. Default: all.
    args = sys.argv[1:]
    only = None
    if args[:1] == ['--only']:
        only = set(args[1].split(','))
        args = args[2:]
    want = lambda k: only is None or k in only
    rawlat_csv = None
    if args[:1] == ['--rawlat']:
        rawlat_csv, args = Path(args[1]).resolve(), args[2:]
    diagnose = args[:1] == ['--diagnose']
    if diagnose:
        args = args[1:]
    why = dbus_lab.missing()
    if why:
        return skip(why)
    work = Path(args[0]).resolve() if args else ROOT / 'target/privbus-test'
    if work.exists():
        isolation.require_inside(work, work.parent, 'work')
        subprocess.run(['chmod', '-R', 'u+w', str(work)], check=True)
        isolation.safe_rmtree(work, work.parent)
    work.mkdir(parents=True)
    (work / 'one').mkdir()
    lab = Lab(work / 'one')
    try:
        lab.install('org.panpaktest.Squat')
        lab.install('org.panpaktest.Portal', '[permissions]\nnotifications = true\n')
        if diagnose:
            # What a start of the portal probe prints with the debug output of the runtime and the router (for a machine that cannot be watched).
            lab.env['PANPAK_DEBUG'] = '1'
            p = lab.start('org.panpaktest.Portal', 'portal', '-', 0)
            print(p.communicate(timeout=90)[0][-6000:])
            f = lab.report_path('org.panpaktest.Portal', 'portal')
            print('report:', f.read_text() if f.exists() else 'none')
            return
        if rawlat_csv:
            lab.run('org.panpaktest.Squat', 'rawlat', 'x', 0)  # a first start, so the caches of the runtime are warm for the series
            return bench_rawlat(lab, rawlat_csv)
        smoke = lab.run('org.panpaktest.Squat', 'call', 'org.example.Nobody')
        if 'connect_error' in smoke or not smoke.get('unique'):
            # Say why: the start again with the debug output of the runtime.
            lab.env['PANPAK_DEBUG'] = '1'
            p = lab.start('org.panpaktest.Squat', 'call', 'org.example.Nobody')
            print('--- the start again, with PANPAK_DEBUG=1:')
            print(p.communicate(timeout=60)[0][-3000:])
            return skip(f'the app got no bus here (no systemd user session for its scope, or no xdg-dbus-proxy): {smoke}')
        for key, fn in (('A', scenario_a), ('B', scenario_b), ('C', scenario_c), ('F', scenario_f22_f23_f11), ('S', scenario_single_instance),
                        ('R', scenario_lifecycle), ('E', scenario_end_race), ('I', scenario_identity), ('L', scenario_links), ('P', scenario_protected_links), ('D', scenario_dialog), ('G', scenario_drag), ('T', scenario_editor), ('M', scenario_mpris),
                        ('K', scenario_printing)):
            if want(key):
                fn(lab)
    finally:
        lab.sess.close()
    if want('X'):
        if Path('/usr/libexec/at-spi-bus-launcher').exists():
            (work / 'two').mkdir()
            lab = Lab(work / 'two', fake=False, atspi=True)
            try:
                lab.install('org.panpaktest.Portal')
                scenario_a11y(lab)
            finally:
                lab.sess.close()
        else:
            isolation.skip_part('privbus X', 'at-spi-bus-launcher is not installed')
    print('all private bus tests passed' if only is None else f'private bus tests passed: {",".join(sorted(only))}')


if __name__ == '__main__':
    main()
