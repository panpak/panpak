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
import appimage_head

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

def disk_dir():
    """A folder on disk for the work of the test: `convert` refuses a cache folder that is in memory, and /tmp is in memory on many machines."""
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


ID = 'org.example.leak'

APPRUN = '#!/bin/sh\nexec "$APPDIR/usr/bin/app" "$@"\n'


def apprun(src):
    """The AppRun at the root, as every AppImage has: `convert` starts the app through it (PANPAK-FORMAT.md §7.9)."""
    (src / 'AppRun').write_text(APPRUN)
    (src / 'AppRun').chmod(0o755)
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
    appimage_head.wrap(out)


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
        apprun(fine)
        squash(fine, tmp / 'fine.squashfs')
        out2 = tmp / 'fine.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'fine.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out2], env)
        manifest = manifest_of(out2, tmp, env)
        assert 'Honest Name' in manifest, f'a chain of links inside the tree is no longer read:\n{p.stdout}{p.stderr}\n{manifest}'
        print('  a chain of links that stays inside the tree: read as before')

        # The start is the AppRun (PANPAK-FORMAT.md §7.9), so a link that Exec names (LibreOffice: usr/bin/libreoffice26.8 ->
        # ../../opt/libreoffice26.8/program/soffice.bin) is no longer followed to find the entry; --entry names a file, and a link given to it is refused.
        lnk = tmp / 'link-src'
        (lnk / 'usr/bin').mkdir(parents=True)
        (lnk / 'opt/tool/program').mkdir(parents=True)
        real = lnk / 'opt/tool/program/tool.bin'
        real.write_bytes(Path('/usr/bin/true').read_bytes())
        real.chmod(0o755)
        os.symlink('../../opt/tool/program/tool.bin', lnk / 'usr/bin/tool')
        (lnk / 'tool.desktop').write_text('[Desktop Entry]\nName=Tool\nExec=tool %U\nVersion=1.0\n')
        apprun(lnk)
        squash(lnk, tmp / 'link.squashfs')
        out3 = tmp / 'link.panpak'
        common = ['--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key']
        p = run([BIN / 'panpak', 'convert', tmp / 'link.squashfs', *common, '--entry', 'opt/tool/program/tool.bin', '-o', out3], env)
        manifest = manifest_of(out3, tmp, env)
        assert 'entry = "opt/tool/program/tool.bin"' in manifest, f'--entry does not choose the file:\n{p.stdout}{p.stderr}\n{manifest}'
        assert 'convert: entry opt/tool/program/tool.bin, set with --entry' in p.stdout, p.stdout
        p = run([BIN / 'panpak', 'convert', tmp / 'link.squashfs', *common, '--entry', 'usr/bin/tool', '-o', tmp / 'link-entry.panpak'], env, ok=False)
        assert p.returncode != 0 and 'app.entry not found as a file in tree: usr/bin/tool' in p.stderr, p.stdout + p.stderr
        out4 = tmp / 'link-apprun.panpak'
        p = run([BIN / 'panpak', 'convert', tmp / 'link.squashfs', '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key',
                 '-o', out4], env)
        assert 'convert: entry=bin/.panpak-run ' in p.stdout and 'set with --entry' not in p.stdout, f'without --entry the start is not the AppRun:\n{p.stdout}{p.stderr}'
        print('  the start is the AppRun; --entry chooses a file, and a link given to it is refused')

        # The version (PANPAK-FORMAT.md §7.9): the first with a dot of X-AppImage-Version= (cut after the numbers), the name of the file and the
        # AppStream file of the app, in this order, never Version= (the version of the Desktop Entry specification); none: made from the date of the
        # conversion.
        cases = iter(range(100))

        def converted_version(desktop, *extra, metainfo=None, name=None):
            n = next(cases)
            src = tmp / f'ver-src-{n}'
            (src / 'usr/bin').mkdir(parents=True)
            if metainfo is not None:
                (src / 'usr/share/metainfo').mkdir(parents=True)
                (src / 'usr/share/metainfo/app.metainfo.xml').write_text(metainfo)
            (src / 'usr/bin/app').write_bytes(Path('/usr/bin/true').read_bytes())
            (src / 'usr/bin/app').chmod(0o755)
            (src / 'app.desktop').write_text('[Desktop Entry]\nName=Ver\nExec=app\n' + desktop)
            apprun(src)
            image = tmp / (name or f'ver-{n}.squashfs')
            squash(src, image)
            out = tmp / f'ver-{n}.panpak'
            p = run([BIN / 'panpak', 'convert', image, '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', *extra,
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
            assert 'no version found in X-AppImage-Version, the file name or AppStream' in said and 'version=unknown' in said, said
            assert v.split('"')[1] not in said, f'the number that nobody wrote is shown: {said}'
        print('  no version said: one made from the date of the conversion for the manifest, and "Unknown version" for the person')
        meta = '<component><id>app</id><releases><release version="{}"/></releases></component>'
        v, said = converted_version('X-AppImage-Version=1.5\n', metainfo=meta.format('2.0.1'))
        assert v == 'version = "1.5"' and 'convert: version 1.5 (from X-AppImage-Version in the desktop file)' in said, (v, said)
        v, said = converted_version('X-AppImage-Version=6.0.5\n', metainfo=meta.format('5.3.5'))
        assert v == 'version = "6.0.5"', (v, said)
        v, said = converted_version('', metainfo=meta.format('3.1'))
        assert v == 'version = "3.1"' and 'from the AppStream file' in said, (v, said)
        # bauh 0.10.7: the build tool wrote X-AppImage-Version=089; a version without a dot never counts, so the name of the file is next.
        v, said = converted_version('X-AppImage-Version=089\n', name='bauh-0.10.7-x86_64.AppImage')
        assert v == 'version = "0.10.7"' and 'from the file name' in said, (v, said)
        print('  the first of X-AppImage-Version=, the file name and AppStream, and convert names the source')
        # X11 and Wayland (PANPAK-FORMAT.md §7.9): every converted app gets x11 and the same preference for Wayland, whatever its plugins or its
        # program say; the toolkit chooses as it does outside Panpak.
        def qt_manifest(name, plugins, entry_sets, exec_args=''):
            src = tmp / f'qt-src-{name}'
            (src / 'usr/bin').mkdir(parents=True)
            (src / 'usr/plugins/platforms').mkdir(parents=True)
            (src / 'usr/bin/app').write_bytes(Path('/usr/bin/true').read_bytes() + (b'QT_QPA_PLATFORM' if entry_sets else b''))
            (src / 'usr/bin/app').chmod(0o755)
            for pl in plugins:
                (src / 'usr/plugins/platforms' / pl).write_bytes(b'')
            (src / 'app.desktop').write_text(f'[Desktop Entry]\nName=Q\nExec=AppRun {exec_args}\nX-AppImage-Version=1.0\n')
            apprun(src)
            squash(src, tmp / f'qt-{name}.squashfs')
            out = tmp / f'qt-{name}.panpak'
            run([BIN / 'panpak', 'convert', tmp / f'qt-{name}.squashfs', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '-o', out], env)
            return manifest_of(out, tmp, env)
        for name, plugins, sets, args in (('sets', ['libqxcb.so', 'libqwayland-generic.so'], True, '--fixed'),
                                          ('respects', ['libqxcb.so', 'libqwayland-generic.so'], False, ''),
                                          ('xcbonly', ['libqxcb.so'], False, '')):
            m = qt_manifest(name, plugins, sets, args)
            assert 'x11 = true' in m and 'QT_QPA_PLATFORM = "wayland;xcb"' in m and 'SDL_VIDEODRIVER = "wayland,x11"' in m, (name, m)
            if args:
                assert 'entry = "bin/.panpak-exec"' in m, (name, m)
        print('  X11 and Wayland: x11 and the same preference for Wayland for every converted app; Exec=AppRun with arguments goes through its wrapper')
        v, said = converted_version('X-AppImage-Version=1.0\n' + '#' * (1 << 20) + '\n')
        assert v is None and 'app.desktop: the desktop file is larger than 1 MiB' in said, (v, said[-300:])
        print('  a desktop file larger than 1 MiB: refused, with its name')
        print('  the version: X-AppImage-Version= cut after the numbers (26.8.3.1.basic gives 26.8.3.1, v0.12.6 gives 0.12.6), never Version=')
        print('convert links PASS')
        subprocess.run(['chmod', '-R', 'u+w', str(tmp)], check=False)


if __name__ == '__main__':
    main()
