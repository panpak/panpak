#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak convert` against an AppImage whose links lead out of the tree only together (P2-03), with real binaries.

`convert` unpacks the AppImage into a private temporary folder and then reads the desktop file and the icons from it by path. The check of a link was lexical, one
link at a time. Here two links are each inside the tree, and together they leave it:

    d/e/l       -> ..                     (lexically `d`, really `d/e/..`, which is `d`)
    app.desktop -> d/e/l/../../secret     (lexically `d/secret`, really the `secret` next to the tree)

The tree is unpacked in `$XDG_CACHE_HOME/panpak/convert/`, which this test owns, with a file `secret` next to it (a desktop file with a name that must never reach a package). Before the
fix the name of that file went into the manifest. Now the link is not taken, and the note says so.

Checked: the output names nothing of the secret, the manifest of the package neither, and the note lists `app.desktop` among the links that were not taken. A link that stays
inside the tree after going through another link is still taken (the desktop file is read through it).
"""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

def disk_dir():
    """A folder on disk for the work of the test: `convert` refuses a cache folder that is in memory, and /tmp is in memory on many machines."""
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


ID = 'org.example.leak'
SECRET = '[Desktop Entry]\nName=LEAKED-FROM-A-HOST-FILE\nExec=app\nVersion=9.9\n'
GOOD = '[Desktop Entry]\nName=Honest Name\nExec=app\nVersion=1.2\n'


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120)
    if ok:
        assert p.returncode == 0, p.stdout + p.stderr
    return p


def manifest_of(package, tmp, env):
    out = tmp / (package.name + '.toml')
    run([BIN / 'panpak', 'dump-manifest', package, out], env)
    return out.read_text()


def squash(src, out):
    run(['mksquashfs', src, out, '-noappend', '-no-progress', '-quiet', '-all-root'], os.environ)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-convert-links-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        # The tree is unpacked in a folder of this work folder, and `secret` is in the folder that holds it.
        scratch = tmp / 'cache' / 'panpak' / 'convert'
        scratch.mkdir(parents=True, mode=0o700)
        (scratch / 'secret').write_text(SECRET)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   LC_ALL='C')
        (tmp / 'secret.key').write_text((bytes([43]) * 32).hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)

        # The hostile AppImage.
        evil = tmp / 'evil-src'
        (evil / 'usr/bin').mkdir(parents=True)
        (evil / 'usr/bin/app').write_text('#!/bin/sh\necho hi\n')
        (evil / 'usr/bin/app').chmod(0o755)
        (evil / 'd/e').mkdir(parents=True)
        os.symlink('..', evil / 'd/e/l')
        os.symlink('d/e/l/../../secret', evil / 'app.desktop')
        squash(evil, tmp / 'evil.squashfs')
        out = tmp / 'evil.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'evil.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--entry', 'usr/bin/app', '-o', out], env)
        said = p.stdout + p.stderr
        manifest = manifest_of(out, tmp, env)
        assert 'LEAKED' not in said and 'LEAKED' not in manifest, f'a line of a file outside the tree reached the output:\n{said}\n{manifest}'
        assert 'app.desktop' in said, f'the link that leaves the tree is not listed among the links that were not taken:\n{said}'
        print('  two links that leave the tree together: not taken, nothing of the file outside reaches the package')

        # A chain of links that stays inside is still read.
        fine = tmp / 'fine-src'
        (fine / 'usr/bin').mkdir(parents=True)
        (fine / 'usr/bin/app').write_text('#!/bin/sh\necho hi\n')
        (fine / 'usr/bin/app').chmod(0o755)
        (fine / 'usr/share').mkdir(parents=True)
        (fine / 'usr/share/real.desktop').write_text(GOOD)
        os.symlink('usr/share/real.desktop', fine / 'mid.desktop')
        os.symlink('mid.desktop', fine / 'app.desktop')
        squash(fine, tmp / 'fine.squashfs')
        out2 = tmp / 'fine.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'fine.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out2], env)
        manifest = manifest_of(out2, tmp, env)
        assert 'Honest Name' in manifest, f'a chain of links inside the tree is no longer read:\n{p.stdout}{p.stderr}\n{manifest}'
        print('  a chain of links that stays inside the tree: read as before')

        # Exec= names a relative link inside the tree (LibreOffice: usr/bin/libreoffice26.8 -> ../../opt/libreoffice26.8/program/soffice.bin): the entry is the
        # program it leads to, as the AppRun of the AppImage runs it. Before the fix the entry was the link, and pack refused it.
        lnk = tmp / 'link-src'
        (lnk / 'usr/bin').mkdir(parents=True)
        (lnk / 'opt/tool/program').mkdir(parents=True)
        real = lnk / 'opt/tool/program/tool.bin'
        real.write_bytes(Path('/usr/bin/true').read_bytes())
        real.chmod(0o755)
        os.symlink('../../opt/tool/program/tool.bin', lnk / 'usr/bin/tool')
        (lnk / 'tool.desktop').write_text('[Desktop Entry]\nName=Tool\nExec=tool %U\nVersion=1.0\n')
        squash(lnk, tmp / 'link.squashfs')
        out3 = tmp / 'link.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'link.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out3], env)
        manifest = manifest_of(out3, tmp, env)
        assert 'entry = "opt/tool/program/tool.bin"' in manifest, f'the entry is not the file the link leads to:\n{p.stdout}{p.stderr}\n{manifest}'
        print('  Exec= names a relative link: the entry is the program it leads to')

        # The program is <name>.bin and the authors put the script that starts it next to it (LibreOffice: soffice next to soffice.bin): the
        # script is the entry, through bin/.panpak-run since it is not an ELF program; --entry still chooses another.
        script = lnk / 'opt/tool/program/tool'
        script.write_text('#!/bin/sh\nexec "$(dirname "$0")/tool.bin" "$@"\n')
        script.chmod(0o755)
        squash(lnk, tmp / 'script.squashfs')
        out4 = tmp / 'script.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'script.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out4], env)
        manifest = manifest_of(out4, tmp, env)
        assert 'entry = "bin/.panpak-run"' in manifest, f'the script next to tool.bin is not the entry:\n{p.stdout}{p.stderr}\n{manifest}'
        assert 'the script next to opt/tool/program/tool.bin that starts it' in p.stdout, f'convert does not say which script it took:\n{p.stdout}{p.stderr}'
        out5 = tmp / 'script-entry.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'script.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--entry', 'opt/tool/program/tool.bin', '-o', out5], env)
        manifest = manifest_of(out5, tmp, env)
        assert 'entry = "opt/tool/program/tool.bin"' in manifest, f'--entry no longer wins over the script:\n{p.stdout}{p.stderr}\n{manifest}'
        print('  a script next to <name>.bin: it is the entry, and --entry still chooses another')
        # The version (PANPAK-FORMAT.md §7.9): the highest of the AppStream file of the app, X-AppImage-Version= (cut after the numbers) and the name
        # of the file, never Version= (the version of the Desktop Entry specification); none: made from the date of the conversion.
        cases = iter(range(100))

        def converted_version(desktop, *extra, metainfo=None):
            n = next(cases)
            src = tmp / f'ver-src-{n}'
            (src / 'usr/bin').mkdir(parents=True)
            if metainfo is not None:
                (src / 'usr/share/metainfo').mkdir(parents=True)
                (src / 'usr/share/metainfo/app.metainfo.xml').write_text(metainfo)
            (src / 'usr/bin/app').write_bytes(Path('/usr/bin/true').read_bytes())
            (src / 'usr/bin/app').chmod(0o755)
            (src / 'app.desktop').write_text('[Desktop Entry]\nName=Ver\nExec=app\n' + desktop)
            squash(src, tmp / f'ver-{n}.squashfs')
            out = tmp / f'ver-{n}.panpak'
            p = run([BIN / 'panpak', 'convert', tmp / f'ver-{n}.squashfs', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', *extra,
                     '-o', out], env, ok=False)
            if p.returncode != 0:
                return None, p.stdout + p.stderr
            return [l for l in manifest_of(out, tmp, env).splitlines() if l.startswith('version = ')][0], p.stdout
        v, said = converted_version('Version=1.0\nX-AppImage-Version=26.8.3.1.basic\n')
        assert v == 'version = "26.8.3.1"', (v, said)
        v, said = converted_version('X-AppImage-Version=v0.12.6\n')
        assert v == 'version = "0.12.6"', (v, said)
        v, said = converted_version('X-AppImage-Version=26.8.3.1.basic\n', '--version', '7.1')
        assert v == 'version = "7.1"', (v, said)
        dated = re.compile(r'version = "0\.20[0-9]{6}\.[0-9]{6}"')
        for desktop in ('Version=1.5\n', 'X-AppImage-Version=autoUpdateMode.glibc2.17\n'):
            v, said = converted_version(desktop)
            assert v is not None and dated.fullmatch(v), (desktop, v, said)
            assert 'the AppImage says no version (no AppStream release, no X-AppImage-Version, none in the file name)' in said, said
        print('  no version said: one made from the date of the conversion, and said')
        meta = '<component><id>app</id><releases><release version="{}"/></releases></component>'
        v, said = converted_version('X-AppImage-Version=1.5\n', metainfo=meta.format('2.0.1'))
        assert v == 'version = "2.0.1"' and 'AppStream 2.0.1, desktop file 1.5, file name none' in said, (v, said)
        v, said = converted_version('X-AppImage-Version=6.0.5\n', metainfo=meta.format('5.3.5'))
        assert v == 'version = "6.0.5"', (v, said)
        v, said = converted_version('', metainfo=meta.format('3.1'))
        assert v == 'version = "3.1"', (v, said)
        print('  the highest of AppStream and X-AppImage-Version= (an AppStream file left behind does not lower it)')
        # Qt (PANPAK-FORMAT.md §7.9): the plugins of the tree and the program that Exec names, also when a wrapper of fixed arguments takes its place.
        def qt_manifest(name, plugins, entry_sets, exec_args=''):
            src = tmp / f'qt-src-{name}'
            (src / 'usr/bin').mkdir(parents=True)
            (src / 'usr/plugins/platforms').mkdir(parents=True)
            (src / 'usr/bin/app').write_bytes(Path('/usr/bin/true').read_bytes() + (b'QT_QPA_PLATFORM' if entry_sets else b''))
            (src / 'usr/bin/app').chmod(0o755)
            for pl in plugins:
                (src / 'usr/plugins/platforms' / pl).write_bytes(b'')
            (src / 'app.desktop').write_text(f'[Desktop Entry]\nName=Q\nExec=app {exec_args}\nX-AppImage-Version=1.0\n')
            squash(src, tmp / f'qt-{name}.squashfs')
            out = tmp / f'qt-{name}.panpak'
            run([BIN / 'panpak', 'convert', tmp / f'qt-{name}.squashfs', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
            return manifest_of(out, tmp, env)
        both = ['libqxcb.so', 'libqwayland-generic.so']
        m = qt_manifest('sets', both, True, '--fixed')
        assert 'x11 = true' in m and 'QT_QPA_PLATFORM = "wayland;xcb"' in m and 'entry = "bin/.panpak-exec"' in m, m
        m = qt_manifest('respects', both, False)
        assert 'x11' not in m and 'QT_QPA_PLATFORM = "wayland;xcb"' in m, m
        m = qt_manifest('xcbonly', ['libqxcb.so'], False)
        assert 'x11 = true' in m and 'QT_QPA_PLATFORM' not in m, m
        print('  Qt: Wayland first with both plugins; x11 when only xcb, or when the program that Exec names sets the variable (also behind the wrapper of its arguments)')
        v, said = converted_version('X-AppImage-Version=1.0\n' + '#' * (1 << 20) + '\n')
        assert v is None and 'app.desktop: the desktop file is larger than 1 MiB' in said, (v, said[-300:])
        print('  a desktop file larger than 1 MiB: refused, with its name')
        print('  the version: X-AppImage-Version= cut after the numbers (26.8.3.1.basic gives 26.8.3.1, v0.12.6 gives 0.12.6), never Version=')
        print('convert links PASS')
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)


if __name__ == '__main__':
    main()
