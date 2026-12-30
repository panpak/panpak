#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A small archive of packages on https that can be slow, for the test `apt_and_a_server_that_sends_nearly_nothing` (panpak/src/source/image.rs): `slow_archive.py <folder>`.
It writes the certificate to `<folder>/ca.pem` and prints its port. How the package `big` is sent is read from `<folder>/mode` at each request: `fast`, `silent`, `drip` (a byte
each half second) or `slow` (100 kB each second). Every address that is asked for goes to `<folder>/asked`."""
import hashlib
import http.server
import pathlib
import ssl
import subprocess
import sys
import time

top = pathlib.Path(sys.argv[1])
files, index = {}, ''
for name, size in (('small', 20_000), ('big', 3_000_000)):
    tree = top / name
    (tree / 'DEBIAN').mkdir(parents=True)
    (tree / 'usr/share').mkdir(parents=True)
    # Bytes that do not get smaller in the package.
    (tree / f'usr/share/panpak-test-{name}').write_bytes(hashlib.shake_128(name.encode()).digest(size))
    fields = f'Package: panpak-test-{name}\nVersion: 1\nArchitecture: amd64\nMaintainer: test <test@example.org>\n'
    (tree / 'DEBIAN/control').write_text(fields + ('Depends: panpak-test-small\n' if name == 'big' else '') + 'Description: test\n')
    deb = f'panpak-test-{name}_1_amd64.deb'
    subprocess.run(['dpkg-deb', '--root-owner-group', '-b', tree, top / deb], check=True, capture_output=True)
    files[deb] = (top / deb).read_bytes()
    index += fields + ('Depends: panpak-test-small\n' if name == 'big' else '') + f'Filename: {deb}\nSize: {len(files[deb])}\nSHA256: {hashlib.sha256(files[deb]).hexdigest()}\nDescription: test\n\n'
files['Packages'] = index.encode()
files['Release'] = (f'Suite: x\nCodename: x\nArchitectures: amd64\nComponents: main\nDate: Wed, 30 Dec 2026 10:00:00 UTC\nSHA256:\n'
                    f' {hashlib.sha256(files["Packages"]).hexdigest()} {len(files["Packages"])} main/binary-amd64/Packages\n').encode()
subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=x', '-addext', 'subjectAltName=IP:127.0.0.1',
                '-keyout', top / 'key.pem', '-out', top / 'ca.pem'], check=True, capture_output=True)


class Archive(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        name = self.path.rsplit('/', 1)[-1]
        with open(top / 'asked', 'a') as f:
            f.write(name + '\n')
        if name not in files:
            self.send_error(404)
            return
        data, mode = files[name], (top / 'mode').read_text() if '-big_' in name else 'fast'
        if mode == 'silent':
            time.sleep(600)
        self.send_response(200)
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        step, wait = {'drip': (1, 0.5), 'slow': (20_000, 0.2)}.get(mode, (len(data), 0))
        for i in range(0, len(data), step):
            self.wfile.write(data[i:i + step])
            time.sleep(wait)


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, *_):
        pass


tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain(top / 'ca.pem', top / 'key.pem')
server = Server(('127.0.0.1', 0), Archive)
server.socket = tls.wrap_socket(server.socket, server_side=True)
print(server.server_address[1], flush=True)
server.serve_forever()
