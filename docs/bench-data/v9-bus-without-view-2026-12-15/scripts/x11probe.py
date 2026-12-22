#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Measurement app 2 (docs/bench-data/v9-bus-without-view-2026-12-15): can the app complete the X11 connection setup with the servers in /tmp/.X11-unix?
# Only the setup is sent; the connection is closed right after the first byte of the reply. No request is made.
import json, os, socket, struct, sys

uid = os.getuid()
out = {}
rt = f'/run/user/{uid}'
try:
    out['run_user_listing'] = sorted(os.listdir(rt))
except OSError as e:
    out['run_user_listing'] = repr(e)

def cookies():
    found = []
    try:
        names = [n for n in os.listdir(rt) if n.startswith('xauth')]
    except OSError:
        names = []
    for n in names:
        p = os.path.join(rt, n)
        try:
            b = open(p, 'rb').read()
        except OSError as e:
            out[f'read_{n}'] = repr(e)
            continue
        out[f'read_{n}'] = f'ok, {len(b)} bytes'
        i = 0
        while i + 2 <= len(b):
            fam = struct.unpack('>H', b[i:i + 2])[0]; i += 2
            fields = []
            for _ in range(4):
                (l,) = struct.unpack('>H', b[i:i + 2]); i += 2
                fields.append(b[i:i + l]); i += l
            found.append((p, fields[1].decode(errors='replace'), fields[2], fields[3]))
    return found

def setup(path, name=b'', data=b''):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(5)
    try:
        s.connect(path)
    except OSError as e:
        return f'connect failed: {e!r}'
    pad = lambda x: x + b'\0' * (-len(x) % 4)
    s.sendall(struct.pack('<BxHHHHxx', 0x6c, 11, 0, len(name), len(data)) + pad(name) + pad(data))
    try:
        r = s.recv(8)
    except OSError as e:
        return f'no reply: {e!r}'
    finally:
        s.close()
    if not r:
        return 'closed without reply'
    return {0: 'Failed (refused)', 1: 'Success (connection accepted)', 2: 'Authenticate'}.get(r[0], f'byte {r[0]}')

cs = cookies()
out['cookies_found'] = [(p, disp, n.decode(errors='replace')) for p, disp, n, _ in cs]
try:
    socks = sorted(os.listdir('/tmp/.X11-unix'))
except OSError as e:
    socks = []
    out['x11_list'] = repr(e)
for sname in socks:
    path = f'/tmp/.X11-unix/{sname}'
    out[f'{sname}_no_auth'] = setup(path)
    for p, disp, n, d in cs:
        if n == b'MIT-MAGIC-COOKIE-1':
            out[f'{sname}_cookie_{os.path.basename(p)}_display{disp}'] = setup(path, n, d)
print(json.dumps(out, indent=1, sort_keys=True), flush=True)
