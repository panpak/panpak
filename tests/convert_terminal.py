#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak convert` of a terminal asks for full access to the computer (PANPAK-FORMAT.md §3.1.14, §7.9), with real binaries.

The kind of app is read from its desktop file (`TerminalEmulator`), never from its name. Checked: a terminal asks, and loses its types of file and address; an app that is no
terminal does not ask and keeps them; a browser never asks, not even with a file of permissions; a terminal whose programs name their loader below `/t` does not ask; an editor (`IDE`) can have it on request and keeps its types; the file of
permissions decides when there is one; `chrome-sandbox` is left out of every conversion; a terminal with web pages starts outside the view after a yes only where the namespaces of
its engine can be made there, and says why it does not elsewhere.
Build release binaries before. An isolated home.
"""
import ctypes
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import isolation
import appimage_head
from convert_workdir import disk_dir
from incremental import BIN

ENGINE = ('icudtl.dat', 'v8_context_snapshot.bin', 'chrome_100_percent.pak', 'resources/app.asar', 'chrome-sandbox')
APP = '#!/bin/sh\ngrep -E "^(NoNewPrivs|Seccomp):" /proc/self/status > "$HOME/status.txt"\n'


def pages_work():
    """Whether a process here can make the namespaces that Chromium makes for its pages: a user namespace, then PID and network ones in it."""
    pid = os.fork()
    if pid == 0:
        libc = ctypes.CDLL(None)
        os._exit(0 if libc.unshare(0x10000000) == 0 and libc.unshare(0x20000000 | 0x40000000) == 0 else 1)
    return os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) == 0


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-convert-terminal-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = {'PATH': os.environ['PATH'], 'HOME': str(tmp), 'LC_ALL': 'C', 'PANPAK_NO_BACKGROUND': '1', 'XDG_RUNTIME_DIR': str(tmp / 'run')}
        (tmp / 'run').mkdir(mode=0o700)

        def run(*args, ok=True):
            p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
            assert (p.returncode == 0) == ok, f'{args}: {p.returncode}\n{p.stdout}{p.stderr}'
            return p.stdout + p.stderr

        run(BIN / 'panpak', 'keygen', '-o', tmp / 'secret.key')

        def convert(name, categories, files=(), permissions=None, loader=None, ok=True):
            src = tmp / f'{name}-src'
            (src / 'usr/bin').mkdir(parents=True)
            (src / 'usr/bin/app').write_text(APP)
            (src / 'usr/bin/app').chmod(0o755)
            (src / 'a.desktop').write_text(f'[Desktop Entry]\nType=Application\nName=Some App\nExec=app\nIcon=a\nCategories={categories}\nMimeType=text/plain;x-scheme-handler/ssh;\n')
            for f in files:
                (src / f).parent.mkdir(parents=True, exist_ok=True)
                (src / f).write_text(f'{f}\n')
            if loader:
                (tmp / 'p.c').write_text('int main(void) { return 0; }\n')
                (src / 'lib').mkdir()
                (src / 'lib/ld.so').write_text('a loader\n')
                subprocess.run(['gcc', f'-Wl,--dynamic-linker={loader}', '-o', src / 'prog', tmp / 'p.c'], check=True)
            image, out = tmp / f'{name}.AppImage', tmp / f'{name}.panpak'
            subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], check=True, stdout=subprocess.DEVNULL)
            appimage_head.wrap(image)
            more = []
            if permissions:
                (tmp / f'{name}.toml').write_text(permissions)
                more = ['--permissions', tmp / f'{name}.toml']
            said = run(BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', f'org.example.{name}', '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key',
                       '--entry', 'usr/bin/app', '-o', out, *more, ok=ok)
            return said, out.read_bytes() if ok else b''

        asks, mime = b'host = "always"', b'mime_types = '
        said, pkg = convert('term', 'System;TerminalEmulator;')
        assert asks in pkg and b'on-request' not in pkg and mime not in pkg and b'ssh' not in pkg.split(b'[origin]')[0][-400:], said
        assert 'Some App is a terminal: the package will ask for full access to the computer.' in said and 'are left out' in said, said
        said, pkg = convert('editor', 'Development;IDE;NotATerminalEmulator;', ENGINE)
        assert asks not in pkg and b'host = "on-request"' in pkg and mime in pkg and 'is a terminal' not in said, said
        assert 'left out chrome-sandbox' in said, said
        said, pkg = convert('web', 'Network;WebBrowser;TerminalEmulator;', ENGINE)
        assert asks not in pkg and b'on-request' not in pkg and b'inner_sandbox_else = "ask"' in pkg, said
        said, pkg = convert('webide', 'Development;IDE;Network;WebBrowser;', ENGINE)
        assert b'on-request' not in pkg, said
        full = '[permissions]\nnetwork = true\nx11 = true\nhost = "always"\n'
        said, _ = convert('webfull', 'Network;WebBrowser;', ENGINE, full, ok=False)
        assert 'a web browser does not get full access' in said, said
        said, pkg = convert('byfile', 'System;TerminalEmulator;', permissions=full.replace('host = "always"\n', ''))
        assert asks not in pkg and mime in pkg, said
        said, _ = convert('useless', 'System;TerminalEmulator;', permissions=full)
        assert 'cannot have full access to the computer' in said, said
        said, pkg = convert('loader', 'System;TerminalEmulator;', loader='.//lib/ld.so')
        assert asks not in pkg and 'a terminal that stays in the isolated view' in said, said
        print('ok: a terminal asks, by its category; a browser and one that needs the view do not')

        said, pkg = convert('webterm', 'System;TerminalEmulator;', ENGINE)
        assert asks in pkg and 'Electron app whose code shows no page' in said, said
        works = pages_work()
        said = run(BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', tmp / 'webterm.panpak')
        assert ('Panpak will ask you at the first start.' in said) == works, (works, said)
        files = [p.name for p in (tmp / '.local/share/panpak/trees').rglob('*')]
        assert 'icudtl.dat' in files and 'chrome-sandbox' not in files, files
        if not works and subprocess.run(['bwrap', '--ro-bind', '/', '/', 'true'], capture_output=True).returncode != 0:
            isolation.skip_part('convert_terminal: a terminal with web pages', 'no isolated view here: the rule of a system without it holds')
            return
        said = run(BIN / 'panpak', 'allow', 'org.example.webterm', ok=works)
        if works:
            run(tmp / '.local/bin/org.example.webterm')
            status = (tmp / 'status.txt').read_text()
            assert status.split() == ['NoNewPrivs:', '0', 'Seccomp:', '0'], status
            print('ok: a terminal with web pages runs outside the view after a yes')
        else:
            assert 'its web pages could not be protected with full access' in said, said
            print('ok: where the web pages could not be protected a terminal that has them stays in the view, and says so')
    print('convert of terminals: all checks passed')


if __name__ == '__main__':
    main()
