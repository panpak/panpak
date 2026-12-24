#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The process of the sound filter (`panpak-stub --panpak-soundfilter`, THREAT-MODEL.md KL-30) between a client and a server that this test plays.

- Bytes of any length, cut anywhere, arrive as they were sent in both directions; only the numbers of the commands that load and unload a module change.
- A command that has no number where the protocol has it ends its connection, and no byte of that piece reaches the server.
- Descriptors and credentials that the client sends never reach the server, and none stays in the filter.
- 64 connections at once; one more is closed and the others go on. A side that does not read makes the filter wait, not grow.
- The process has no rights (seccomp, no new privileges), and ends with the stub.
"""
import os
import random
import select
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

COMMANDS = 0xffffffff


def packet(channel, body, flags=0):
    return struct.pack('>IIIII', len(body), channel, 0, 0, flags) + body


def command(number, rest=b''):
    return packet(COMMANDS, b'L' + struct.pack('>I', number) + b'L\0\0\0\x07' + rest)


class Filter:
    def __init__(self):
        self.control, theirs = socket.socketpair()
        self.p = subprocess.Popen([BIN / 'panpak-stub', '--panpak-soundfilter'], stdin=theirs, stdout=subprocess.DEVNULL)
        theirs.close()

    def join(self):
        """A new connection: the end of the client and the end of the server."""
        app, a = socket.socketpair()
        server, s = socket.socketpair()
        a.setblocking(False)
        s.setblocking(False)
        socket.send_fds(self.control, [b'\0'], [a.fileno(), s.fileno()])
        a.close()
        s.close()
        for k in (app, server):
            k.settimeout(10)
        return app, server

    def status(self, key):
        for line in Path(f'/proc/{self.p.pid}/status').read_text().splitlines():
            if line.startswith(key + ':'):
                return line.split()[1]
        raise AssertionError(key)


def take(k, n):
    b = b''
    while len(b) < n:
        d = k.recv(n - len(b))
        assert d, f'ended after {len(b)} of {n}'
        b += d
    return b


def ended(k):
    try:
        return k.recv(1) == b''
    except ConnectionError:
        return True


def main():
    rnd = random.Random(1)
    f = Filter()

    def stream(first, second):
        return b''.join([command(8, b'x' * 300), command(first, b'tmodule-null-sink\0t\0'), packet(3, command(51)), packet(3, b'ab'), command(second), command(13)])

    app, server = f.join()
    for cut in list(range(1, 60)) + [4096]:
        sent, want = stream(51, 52), stream(1, 1)
        got = b''
        for i in range(0, len(sent), cut):
            app.sendall(sent[i:i + cut])
            # Read along the way: a socket holds few pieces of one byte, and the filter waits for a server that does not read.
            while select.select([server], [], [], 0)[0]:
                got += server.recv(1 << 16)
        assert got + take(server, len(want) - len(got)) == want, cut
    print('only the numbers of the two commands change, however the bytes are cut PASS')

    # Both directions at once, with a lot of sound in packets of every size.
    up = b''.join(packet(rnd.randrange(9), rnd.randbytes(rnd.randrange(1, 90000))) for _ in range(200))
    down = rnd.randbytes(8 << 20)
    todo, got = {app: up, server: down}, {app: bytearray(), server: bytearray()}
    end = time.monotonic() + 60
    while (len(got[server]), len(got[app])) != (len(up), len(down)):
        assert time.monotonic() < end, 'too slow'
        r, w, _ = select.select([app, server], [k for k in todo if todo[k]], [], 5)
        for k in r:
            got[k] += k.recv(1 << 16)
        for k in w:
            todo[k] = todo[k][k.send(todo[k][:rnd.randrange(1, 100000)], socket.MSG_DONTWAIT):]
    assert got[server] == up and got[app] == down
    print(f'{len(up) >> 20} MiB up and {len(down) >> 20} MiB down at once arrive as they were PASS')

    for body in (b'', b'L\0\0\0', b'Z\0\0\0\x33L\0\0\0\x07', b'\0L\0\0\0\x33'):
        a, s = f.join()
        a.sendall(command(8) + packet(COMMANDS, body))
        assert ended(a), body
        rest = b''
        while not ended(s):
            rest += b'.'
        assert rest == b'', 'a piece with such a command went on'
    app.sendall(command(13))
    assert take(server, len(command(13))) == command(13)
    print('a command without its number ends its connection, and only that one PASS')

    fd = os.memfd_create('shared')
    server.setsockopt(socket.SOL_SOCKET, socket.SO_PASSCRED, 1)
    me = struct.pack('3i', os.getpid(), os.getuid(), os.getgid())
    for _ in range(1000):
        app.sendmsg([command(13)], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack('i', fd))])
        data, fds, _, _ = socket.recv_fds(server, 4096, 4)
        assert data == command(13) and not fds
    app.sendmsg([command(13)], [(socket.SOL_SOCKET, socket.SCM_CREDENTIALS, me)])
    _, anc, _, _ = server.recvmsg(4096, 256)
    assert [struct.unpack('3i', d)[0] for _, t, d in anc if t == socket.SCM_CREDENTIALS] == [f.p.pid], 'the server sees the filter, not the client'
    a, s = f.join()  # its table of files (512) is not full
    a.sendall(command(13))
    assert take(s, len(command(13))) == command(13)
    a.close()
    assert ended(s)
    print('descriptors and credentials stay out, and none is kept PASS')

    conns = [f.join() for _ in range(63)]
    extra, _ = f.join()
    assert ended(extra)
    before = int(f.status('VmRSS'))
    for a, _ in conns:  # no server reads
        a.setblocking(False)
        try:
            while True:
                a.send(packet(3, b'\x33' * 60000))
        except BlockingIOError:
            pass
    time.sleep(0.5)
    grown = int(f.status('VmRSS')) - before
    assert grown < 63 * 160, f'{grown} kB'
    app.sendall(command(13))
    assert take(server, len(command(13))) == command(13)
    print(f'64 connections, one more is closed; {grown} kB for 63 servers that do not read PASS')

    assert (f.status('Seccomp'), f.status('NoNewPrivs')) == ('2', '1')
    f.control.close()
    assert f.p.wait(10) == 0
    assert ended(app) and ended(server)
    print('no rights, and the end with the stub PASS')


if __name__ == '__main__':
    main()
