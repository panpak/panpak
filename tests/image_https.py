#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The apt of a build image on https (panpak/src/source/image.rs) stops at a server whose certificate is not valid: `image_https.py <rootfs of the image>`.
It runs in the image that `panpak build` made, with the settings that panpak wrote, no network and a server that says it is the archive."""
import subprocess
import sys

INSIDE = r'''
import socket, ssl, subprocess, threading
subprocess.run('openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=x -addext subjectAltName=DNS:snapshot.ubuntu.com -keyout /tmp/k -out /tmp/c'.split(), check=True, capture_output=True)
tls, asked, s = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER), [], socket.create_server(('127.0.0.1', 0))
tls.load_cert_chain('/tmp/c', '/tmp/k')
def serve():
    while True:
        c = s.accept()[0]
        try:
            c.recv(4096)  # the CONNECT of apt to its proxy
            c.sendall(b'HTTP/1.1 200 OK\r\n\r\n')
            c = tls.wrap_socket(c, server_side=True)
            asked.append(c.recv(4096))
            c.sendall(b'HTTP/1.1 404 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n')
        except OSError:
            pass
        c.close()
threading.Thread(target=serve, daemon=True).start()
def update(*more):
    r = subprocess.run(['apt-get', 'update', '--error-on=any', '-o', f'Acquire::https::Proxy=http://127.0.0.1:{s.getsockname()[1]}', '-o', 'Acquire::Retries=0', *more], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr
code, said = update()
assert code != 0 and 'Certificate verification failed' in said and not asked, (code, said, asked)
# The same server with a certificate that is trusted is asked for the archive: it was the certificate that stopped apt.
code, said = update('-o', 'Acquire::https::CaInfo=/tmp/c')
assert asked and b'/ubuntu/' in asked[0] and '404' in said, (code, said, asked)
'''
subprocess.run(['bwrap', '--die-with-parent', '--clearenv', '--setenv', 'PATH', '/usr/sbin:/usr/bin', '--ro-bind', sys.argv[1], '/', '--dev', '/dev', '--proc', '/proc', '--tmpfs', '/tmp', '--tmpfs', '/var/lib/apt/lists',
                '--tmpfs', '/var/cache/apt', '--ro-bind', '/etc/ssl/certs/ca-certificates.crt', '/opt/certificates.pem', '--unshare-all', '--uid', '0', '--gid', '0', 'python3', '-c', INSIDE], check=True, timeout=60)
print('a server with a certificate that is not valid stops the build image PASS')
