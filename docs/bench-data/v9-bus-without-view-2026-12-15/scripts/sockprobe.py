#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Measurement app 3 (docs/bench-data/v9-bus-without-view-2026-12-15): try connect() to every Unix socket the app can see under /run/user/UID and /tmp
# (two levels). Nothing is sent; each socket is closed right after connect().
import errno, json, os, socket, stat

uid = os.getuid()
out = {}
def walk(top, depth):
    found = []
    try:
        names = sorted(os.listdir(top))
    except OSError as e:
        out[f'list {top}'] = f'{errno.errorcode.get(e.errno, e.errno)}'
        return found
    for n in names:
        p = os.path.join(top, n)
        try:
            st = os.lstat(p)
        except OSError:
            continue
        if stat.S_ISSOCK(st.st_mode):
            found.append(p)
        elif stat.S_ISDIR(st.st_mode) and depth > 1:
            found += walk(p, depth - 1)
    return found
for p in walk(f'/run/user/{uid}', 3) + walk('/tmp', 2):
    for kind, t in (('stream', socket.SOCK_STREAM), ('seqpacket', socket.SOCK_SEQPACKET)):
        s = socket.socket(socket.AF_UNIX, t)
        s.settimeout(3)
        try:
            s.connect(p)
            out[p] = f'connected ({kind})'
            break
        except OSError as e:
            out[p] = f'{errno.errorcode.get(e.errno, e.errno)}: {e.strerror} ({kind})'
            if e.errno != errno.EPROTOTYPE:
                break
        finally:
            s.close()
print(json.dumps(out, indent=1, sort_keys=True), flush=True)
