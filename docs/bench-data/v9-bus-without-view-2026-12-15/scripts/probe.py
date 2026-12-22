#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Measurement app (docs/bench-data/v9-bus-without-view-2026-12-15): inside the sandbox, try to connect to unlisted Unix sockets and report each result.
import errno, json, os, socket, sys, time

uid = os.getuid()
targets = [
    ('a_session_bus', f'/run/user/{uid}/bus'),
    ('b_tmp_socket', '/tmp/panpak-v9probe.sock'),
    ('c_var_tmp_socket', '/var/tmp/panpak-v9probe.sock'),
]
try:
    for name in sorted(os.listdir('/tmp/.X11-unix')):
        targets.append((f'd_x11_{name}', f'/tmp/.X11-unix/{name}'))
except OSError as e:
    targets.append(('d_x11_list', f'/tmp/.X11-unix (list failed: {e!r})'))

out = {'uid': uid, 'pid': os.getpid(), 'ppid': os.getppid()}
for k in ('user', 'mnt', 'net', 'pid'):
    try:
        out[f'ns_{k}'] = os.readlink(f'/proc/self/ns/{k}')
    except OSError as e:
        out[f'ns_{k}'] = repr(e)
out['env_XDG_RUNTIME_DIR'] = os.environ.get('XDG_RUNTIME_DIR', 'UNSET')
out['env_DBUS_SESSION_BUS_ADDRESS'] = os.environ.get('DBUS_SESSION_BUS_ADDRESS', 'UNSET')
for name, path in targets:
    r = {'path': path}
    if not path.startswith('/'):
        r['connected'] = False
        r['error'] = path
        out[name] = r
        continue
    r['exists_seen_by_app'] = os.path.lexists(path)
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(5)
    try:
        s.connect(path)
        r['connected'] = True
        if name == 'a_session_bus':
            # Only the first step of the D-Bus handshake: proves the peer is the bus daemon. No message is sent after it.
            s.sendall(b'\0AUTH EXTERNAL ' + str(uid).encode().hex().encode() + b'\r\n')
            r['bus_reply'] = s.recv(256).decode(errors='replace').strip()
        else:
            try:
                r['peer_reply'] = s.recv(64).decode(errors='replace').strip()
            except OSError as e:
                r['peer_reply'] = repr(e)
    except OSError as e:
        r['connected'] = False
        r['error'] = f'{errno.errorcode.get(e.errno, e.errno)}: {e.strerror}'
    finally:
        s.close()
    out[name] = r
text = json.dumps(out, indent=1, sort_keys=True)
print(text, flush=True)
with open(os.path.join(os.environ.get('XDG_DATA_HOME', '/nonexistent'), 'report.json'), 'w') as f:
    f.write(text)
# Stay alive a little so that the outer script can read which stub runs this app.
time.sleep(int(sys.argv[1]) if len(sys.argv) > 1 else 0)
