#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The icon that `panpak pack` prepares from an SVG or from a PNG that a package cannot hold, and the files that try to abuse the program that draws it.

Usage: python3 tests/icon_pictures.py        (build the release binaries first; needs bubblewrap and the image library of the system with its reader of SVG)
Everything happens in a scratch HOME. Each picture is drawn for this test. The good ones say the colour of some points: a change that makes one of them look worse
than its author drew it fails here. The bad ones, one for each limit, must not stop the package, reach the network or a file, or take long.
"""
import base64
import gzip
import os
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402

ID = 'org.example.pictures'
RED, GREEN, BLUE, NOTHING = (255, 0, 0, 255), (0, 128, 0, 255), (0, 0, 255, 255), None


def need(cond, msg):
    if not cond:
        sys.exit('FAIL: ' + msg)


def chunk(kind, body):
    return struct.pack('>I', len(body)) + kind + body + struct.pack('>I', zlib.crc32(kind + body))


def png(w, h, depth, pixel, rows=None):
    data = b''.join(b'\0' + pixel * w for _ in range(h if rows is None else rows))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, depth, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(data)) + chunk(b'IEND', b'')


def svg(body, box='0 0 64 64', more=''):
    return f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="{box}"{more}>{body}</svg>'.encode()


def points(data):
    """A function that gives the colour of a point of an RGBA PNG of 8 bits."""
    at, idat, side = 8, b'', 0
    while at < len(data):
        n, kind = struct.unpack('>I4s', data[at:at + 8])
        body = data[at + 8:at + 8 + n]
        if kind == b'IHDR':
            side, high, depth, colour = struct.unpack('>IIBB', body[:10])
            need((side, high, depth, colour) == (512, 512, 8, 6), f'not a square RGBA PNG of 512: {side, high, depth, colour}')
        idat += body if kind == b'IDAT' else b''
        at += 12 + n
    raw, step, rows, last = zlib.decompress(idat), side * 4, [], bytes(side * 4)
    for y in range(side):
        how, line = raw[y * (step + 1)], bytearray(raw[y * (step + 1) + 1:(y + 1) * (step + 1)])
        for x in range(step):
            a, b, c = line[x - 4] if x > 3 else 0, last[x], last[x - 4] if x > 3 else 0
            p = a + b - c
            near = min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]
            line[x] = (line[x] + (0, a, b, (a + b) // 2, near)[how]) & 255
        rows.append(bytes(line))
        last = rows[-1]
    return lambda x, y: tuple(rows[y][x * 4:x * 4 + 4])


GEAR = '<defs><mask id="m" maskUnits="userSpaceOnUse"><rect x="-500" y="-500" width="1100" height="1100" fill="#fff"/><circle cx="-468" cy="32" r="8"/></mask></defs>'
GOOD = {
    'plain.svg': (svg('<path fill="#f00" d="M0 0H32V64H0Z"/><path fill="#00f" d="M32 0H64V64H32Z"/>'), {(100, 256): RED, (400, 256): BLUE}),
    'inflated.svgz': (gzip.compress(svg('<circle cx="32" cy="32" r="30" fill="#008000"/>')), {(256, 256): GREEN, (4, 4): NOTHING}),
    'gradient.svg': (svg('<linearGradient id="g"><stop stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient><rect width="64" height="64" fill="url(#g)"/>'),
                     {(2, 256): RED, (509, 256): BLUE}),
    # Not square: centred, never stretched.
    'wide.svg': (svg('<rect width="64" height="32" fill="#f00"/>', '0 0 64 32'), {(256, 256): RED, (3, 256): RED, (256, 120): NOTHING, (256, 392): NOTHING}),
    # A clip and a mask, which the drawing library of KDE does in part.
    'clip.svg': (svg('<clipPath id="c"><circle cx="32" cy="32" r="16"/></clipPath><rect width="64" height="64" fill="#00f" clip-path="url(#c)"/>'), {(256, 256): BLUE, (40, 40): NOTHING}),
    # An error of some files: a mask in the units of the drawing that says no size is cut to the area around the icon, and the shape was moved from far away.
    'mask-without-a-size.svg': (svg(GEAR + '<g transform="translate(500)"><rect x="-500" width="64" height="64" fill="#f00" mask="url(#m)"/></g>'), {(100, 100): RED, (256, 256): NOTHING}),
    'sixteen-bits.png': (png(300, 300, 16, struct.pack('>4H', 0, 0, 65535, 65535)), {(256, 256): BLUE}),
    'wide.png': (png(300, 150, 8, bytes(RED)), {(256, 256): RED, (256, 100): NOTHING}),
}


def bad(port, secret):
    use = ''.join(f'<g id="u{n}">' + f'<use xlink:href="#u{n - 1}"/>' * 10 + '</g>' for n in range(1, 9))
    big = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 30000, 30000, 1, 0, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(bytes(3751 * 30000), 9)) + chunk(b'IEND', b'')
    ent = '<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa">' + ''.join(f'<!ENTITY {chr(98 + n)} "{("&" + chr(97 + n) + ";") * 10}">' for n in range(9)) + ']>'
    return {
        'the network': svg(f'<image width="64" height="64" xlink:href="http://127.0.0.1:{port}/a.png"/>'),
        'a file of the person': svg(f'<image width="64" height="64" xlink:href="file://{secret}"/>'),
        'a size once inflated': gzip.compress(b'<svg>' + b' ' * (200 << 20)),
        'a PNG inside gzip': gzip.compress(png(5000, 5000, 8, bytes(RED))),
        'a size in pixels': png(40000, 40000, 16, b'\0' * 8, rows=0),
        'shapes that repeat': svg('<g id="u0"><path filter="url(#f)" d="M0 0H64V64Z"/></g>' + use),
        'entities': ent.encode() + svg('<text>&j;</text>'),
        # A picture inside of 30000 by 30000 pixels of one bit: 110 KB, and more than 2 GB once read.
        'a large picture inside': svg(f'<image width="64" height="64" xlink:href="data:image/png;base64,{base64.b64encode(big).decode()}"/>'),
        'the size of the PNG': svg('<filter id="f"><feTurbulence type="fractalNoise" baseFrequency="9" numOctaves="9"/></filter><rect width="64" height="64" filter="url(#f)"/>'),
        'nothing drawn': svg(''),
        'no picture': b'#!/bin/sh\n',
    }


def limits(secret):
    """What the kernel says of the program that draws, while it draws."""
    for _ in range(300):
        for p in Path('/proc').glob('[0-9]*'):
            try:
                args = (p / 'cmdline').read_bytes().split(b'\0')
                if args[0] != b'/usr/bin/python3' or b'GdkPixbuf' not in args[3]:
                    continue
                memory = next(l.split()[3] for l in (p / 'limits').read_text().splitlines() if l.startswith('Max address space'))
                filt = next(l.split()[1] for l in (p / 'status').read_text().splitlines() if l.startswith('Seccomp:'))
                parent = next(l.split()[1] for l in (p / 'status').read_text().splitlines() if l.startswith('PPid:'))
                mounts = [l.split() for l in (p / 'mountinfo').read_text().splitlines()]
                writable = sorted(m[4] for m in mounts if m[5].split(',')[0] == 'rw' and m[4] in ('/', '/dev', '/tmp', '/usr'))
                held = [os.readlink(f) for f in (p / 'fd').iterdir()]
                return dict(memory=memory, filter=filt, other_network=os.readlink(p / 'ns/net') != os.readlink('/proc/self/ns/net'), person=Path(f'{p}/root{secret}').exists(), writable=writable,
                            environment=b'PANPAK_TEST_TOKEN' in (p / 'environ').read_bytes() + Path(f'/proc/{parent}/environ').read_bytes(), folder=str(secret.parent) in held)
            except (OSError, IndexError):
                continue
        time.sleep(0.05)
    return 'it was not seen'


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-pictures-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('pictures-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'), XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_TEST_TOKEN='x')
        folder = os.open(tmp, os.O_RDONLY)

        def run(*args):
            p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=90, pass_fds=(folder,))
            need(p.returncode == 0, f'{args[1:3]} returned {p.returncode}: {p.stdout}{p.stderr}')
            return p.stdout

        key = tmp / 'secret.key'
        run(BIN / 'panpak', 'keygen', '-o', key)
        count = 0

        def icon(name, data, more=None, before=()):
            """What `pack` says, and the icon of the app once installed (None: the one with the initial)."""
            nonlocal count
            count += 1
            tree = tmp / f'tree{count}'
            (tree / 'bin').mkdir(parents=True)
            (tree / 'bin/app').write_text('#!/bin/sh\nexit 0\n')
            (tree / 'bin/app').chmod(0o755)
            (tree / name).write_bytes(data)
            names = f'"{name}"'
            if more:
                (tree / more[0]).write_bytes(more[1])
                names += f', "{more[0]}"'
            (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Pictures"\nversion = "{count}"\nentry = "bin/app"\n[desktop]\nicons = [{names}]\n[release]\nrevision = {count}\n')
            out = tmp / f'{count}.panpak'
            said = run(*before, BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', out)
            again = tmp / f'{count}b.panpak'
            run(*before, BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', again)
            need(out.read_bytes() == again.read_bytes(), f'{name}: packed again it is another package')
            run(BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', out)
            link = tmp / f'data/panpak/apps/{ID}/icon.png'
            return said, link.read_bytes() if link.exists() else None

        for name, (data, want) in GOOD.items():
            said, got = icon(name, data)
            need('prepared from the image of the app' in said and got, f'{name}: {said}')
            at = points(got)
            for (x, y), colour in want.items():
                have = at(x, y)
                ok = have[3] == 0 if colour is None else all(abs(a - b) < 9 for a, b in zip(have, colour))
                need(ok, f'{name}: the point {x},{y} is {have}, not {colour}')
            print(f'  {name}: as its author drew it: ok')

        # An SVG comes before a small PNG, and a large PNG before the SVG.
        plain = GOOD['plain.svg'][0]
        for side, first in ((128, 512), (256, 256)):
            said, got = icon('a.svg', plain, ('small.png', png(side, side, 8, bytes(GREEN))))
            need(got and struct.unpack('>I', got[16:20])[0] == first, f'an SVG and a PNG of {side}: {said}')
        print('  a large PNG, then the SVG, then a small PNG: ok')

        # What the script says when a part of the library is not there, by a stand-in of `gi`.
        script = ROOT / 'panpak/src/prepare_icon.py'
        for want, stand_in in ((3, 'sys.modules["gi"] = None'),
                               (4, 'def r(*a): raise ValueError\nsys.modules["gi"] = types.SimpleNamespace(require_version=r)'),
                               (5, 'import gi\ngi.require_version("GdkPixbuf", "2.0")\nfrom gi.repository import GdkPixbuf\nGdkPixbuf.Pixbuf.get_formats = staticmethod(lambda: [])')):
            p = subprocess.run([sys.executable, '-I', '-c', f'import sys, types\n{stand_in}\nexec(open({str(script)!r}).read())'], input=plain, capture_output=True, timeout=30)
            need(p.returncode == want, f'without a part of the library: {p.returncode}, not {want}: {p.stderr[-300:]}')
        # Without Python at all, `pack` goes on with the small PNG, or with none, and names the package.
        python = os.path.realpath('/usr/bin/python3')
        hide = ['bwrap', '--dev-bind', '/', '/', '--ro-bind', '/dev/null', python]
        for more, end in ((('small.png', png(128, 128, 8, bytes(GREEN))), 'the PNG icon of the app.'), (None, 'an icon with its initial.')):
            said, got = icon('a.svg', plain, more, hide)
            need('needs the package python3. Install it and convert again. In its place: ' + end in said and bool(got) == bool(more), f'without Python: {said}')
        print('  without a part of the library: the next icon, and the name of the package: ok')

        server = socket.create_server(('127.0.0.1', 0))
        server.setblocking(False)
        secret = tmp / 'secret.png'
        secret.write_bytes(png(64, 64, 8, bytes(RED)))
        seen = []
        for what, data in bad(server.getsockname()[1], secret).items():
            start = time.monotonic()
            if what == 'shapes that repeat':
                look = threading.Thread(target=lambda: seen.append(limits(secret)))
                look.start()
            said, got = icon('a.svg', data)
            took = time.monotonic() - start
            need('cannot be used: its file cannot be read. In its place: an icon with its initial.' in said and got is None, f'{what}: {said}')
            need(took < 70, f'{what}: two packs and an install took {took:.0f} seconds')
            print(f'  {what}: the package is made, with the initial ({took:.1f} s for two packs and an install): ok')
        look.join()
        ours = os.readlink('/proc/self/ns/net')
        need(seen == [dict(memory='1073741824', filter='2', other_network=True, person=False, writable=['/tmp'], environment=False, folder=False)], f'the program that draws is not closed as it should be: {seen} (network here: {ours})')
        print('  the program that draws: 1 GiB of memory, the filter of the apps, no network, no file, variable or open folder of the person, /tmp alone to write in: ok')
        try:
            server.accept()
            need(False, 'an SVG reached the network')
        except BlockingIOError:
            pass
    print('all picture tests passed')


if __name__ == '__main__':
    main()
