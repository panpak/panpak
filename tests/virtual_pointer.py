#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Gives the headless Sway of tests/window.sh a pointer, as long as this runs: a seat with no device tells the programs that it has none, and then a click of `swaymsg seat - cursor`
reaches nobody. It speaks the few words of Wayland that this takes (`zwlr_virtual_pointer_manager_v1`), prints `ready` and waits for the end of its input."""
import os
import socket
import struct
import sys


def message(obj, op, body=b''):
    return struct.pack('=IHH', obj, op, 8 + len(body)) + body


def string(s):
    b = s.encode() + b'\0'
    return struct.pack('=I', len(b)) + b + b'\0' * (-len(b) % 4)


s = socket.socket(socket.AF_UNIX)
s.connect(os.path.join(os.environ['XDG_RUNTIME_DIR'], os.environ['WAYLAND_DISPLAY']))
s.settimeout(10)
WANTED = 'zwlr_virtual_pointer_manager_v1'
# The registry is object 2; the answer of `sync`, object 3, comes after every global.
s.sendall(message(1, 1, struct.pack('=I', 2)) + message(1, 0, struct.pack('=I', 3)))


def until(end):
    """The messages up to the one of the object `end`."""
    data = b''
    while True:
        while len(data) >= 8 and len(data) >= (size := struct.unpack_from('=IHH', data)[2]):
            obj, op, _ = struct.unpack_from('=IHH', data)
            yield obj, op, data[8:size]
            data = data[size:]
            if obj == end:
                return
        more = s.recv(65536)
        if not more:
            sys.exit('the compositor ended the connection')
        data += more


found = None
for obj, op, body in until(3):
    if obj == 1 and op == 0:
        sys.exit(f'the compositor refused: {body!r}')
    if obj == 2 and op == 0:
        name, n = struct.unpack_from('=II', body)
        if body[8:8 + n - 1].decode() == WANTED:
            found = name
if found is None:
    sys.exit(f'the compositor has no {WANTED}')
s.sendall(message(2, 0, struct.pack('=I', found) + string(WANTED) + struct.pack('=II', 1, 4)) + message(4, 0, struct.pack('=II', 0, 5)) + message(1, 0, struct.pack('=I', 6)))
for obj, op, body in until(6):
    if obj == 1 and op == 0:
        sys.exit(f'the compositor refused: {body!r}')
print('ready', flush=True)
sys.stdin.read()
