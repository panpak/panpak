# SPDX-License-Identifier: MIT OR Apache-2.0
# X11 probe: lists the X extensions (SECURITY?), then reads CLIPBOARD and PRIMARY through Xwayland, with an unmapped window
# (never in front), every 4 s for 24 s. Prints only the first 60 characters of what it gets.
import ctypes, os, time
X = ctypes.CDLL("libX11.so.6")
vp, ul, c_int = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int
X.XOpenDisplay.restype = vp; X.XOpenDisplay.argtypes = [ctypes.c_char_p]
X.XDefaultRootWindow.restype = ul; X.XDefaultRootWindow.argtypes = [vp]
X.XCreateSimpleWindow.restype = ul
X.XCreateSimpleWindow.argtypes = [vp, ul, c_int, c_int, ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ul, ul]
X.XInternAtom.restype = ul; X.XInternAtom.argtypes = [vp, ctypes.c_char_p, c_int]
X.XConvertSelection.argtypes = [vp, ul, ul, ul, ul, ul]
X.XPending.argtypes = [vp]; X.XNextEvent.argtypes = [vp, vp]; X.XFlush.argtypes = [vp]
X.XGetSelectionOwner.restype = ul; X.XGetSelectionOwner.argtypes = [vp, ul]
X.XGetWindowProperty.argtypes = [vp, ul, ul, ctypes.c_long, ctypes.c_long, c_int, ul, ctypes.POINTER(ul), ctypes.POINTER(c_int),
                                 ctypes.POINTER(ul), ctypes.POINTER(ul), ctypes.POINTER(ctypes.c_void_p)]
X.XListExtensions.restype = ctypes.POINTER(ctypes.c_char_p); X.XListExtensions.argtypes = [vp, ctypes.POINTER(c_int)]
print("DISPLAY=" + repr(os.environ.get("DISPLAY")), "XAUTHORITY=" + repr(os.environ.get("XAUTHORITY")), flush=True)
d = X.XOpenDisplay(None)
if not d:
    print("clip: cannot open the display", flush=True); raise SystemExit(1)
n = c_int(); ex = X.XListExtensions(d, ctypes.byref(n))
names = sorted(ex[i].decode() for i in range(n.value))
print("extensions:", " ".join(names), flush=True)
print("SECURITY extension:", "yes" if "SECURITY" in names else "no", flush=True)
w = X.XCreateSimpleWindow(d, X.XDefaultRootWindow(d), 0, 0, 1, 1, 0, 0, 0)
utf8 = X.XInternAtom(d, b"UTF8_STRING", 0); prop = X.XInternAtom(d, b"PANPAK_PROBE", 0)
ev = ctypes.create_string_buffer(192)
def read(selname):
    sel = X.XInternAtom(d, selname, 0)
    owner = X.XGetSelectionOwner(d, sel)
    X.XConvertSelection(d, sel, utf8, prop, w, 0); X.XFlush(d)
    end = time.time() + 3
    while time.time() < end:
        while X.XPending(d):
            X.XNextEvent(d, ev)
            if int.from_bytes(ev.raw[:4], "little") == 31:  # SelectionNotify
                at, fmt, nitems, after, data = ul(), c_int(), ul(), ul(), ctypes.c_void_p()
                X.XGetWindowProperty(d, w, prop, 0, 4096, 1, 0, ctypes.byref(at), ctypes.byref(fmt), ctypes.byref(nitems),
                                     ctypes.byref(after), ctypes.byref(data))
                if not data.value or nitems.value == 0:
                    return "owner=%#x, refused or empty" % owner
                text = ctypes.string_at(data.value, nitems.value).decode("utf-8", "replace")
                return "owner=%#x, READ %r" % (owner, text[:60])
        time.sleep(0.05)
    return "owner=%#x, no answer in 3 s" % owner
for i in range(6):
    print("t=%2ds CLIPBOARD: %s | PRIMARY: %s" % (i * 4, read(b"CLIPBOARD"), read(b"PRIMARY")), flush=True)
    time.sleep(1)
