#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak floor-check` on small trees (decision 0011, D3): a package and the copies of three made-up floor systems.

The libraries of the test are built with gcc and version scripts. At build time the package links against copies that have everything; the floor
systems have older copies:
- `floor-old`: `libfloorv.so.1` without the version `FLOORV_2.0`, `libfloors.so.1` without the symbol `floor_s_new` (its version is there),
  `libflooru.so.1` (no versions) without `floor_u_new`, no `libgone.so.1`; `libEGL.so.1` without `libGLdispatch.so.0`;
- `floor-new`: every library, and the whole libglvnd family;
- `floor-gconv`: as `floor-new`, with a gconv module that asks of `libc.so.6` a `GLIBC_PRIVATE` symbol that no glibc defines.

Checked:
- every problem is one line of the approved form, with "Asked by:" and the files that ask; the summary of each floor system and the last line;
- the exit code: 1 when a floor system does not pass, 0 when all pass, 2 for a wrong use;
- libglvnd: from the system where it is whole, from the package where it is not;
- gconv: the private symbol that the family's `libc.so.6` (given with `--family-libc`) does not define, and only that one;
- the glibc read from the copy of a system is the one of the system it was copied from (`--system-glibc`);
- nothing of the package runs: a package whose entry and whose script would leave a mark, checked with `readelf`, `ldd`, `objdump`, `file` and
  `ldconfig` replaced by programs that leave a mark: no mark is left.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

LIBS_NEW = {
    'libfloorv.so.1': ('int floor_a(void) { return 1; }\nint floor_b(void) { return 2; }\n',
                       'FLOORV_1.0 { global: floor_a; local: *; };\nFLOORV_2.0 { global: floor_b; } FLOORV_1.0;\n'),
    'libfloors.so.1': ('int floor_s_old(void) { return 1; }\nint floor_s_new(void) { return 2; }\n',
                       'FLOORS_1.0 { global: floor_s_old; floor_s_new; local: *; };\n'),
    'libflooru.so.1': ('int floor_u_old(void) { return 1; }\nint floor_u_new(void) { return 2; }\n', None),
    'libgone.so.1': ('int gone(void) { return 1; }\n', None),
}
LIBS_OLD = {
    'libfloorv.so.1': ('int floor_a(void) { return 1; }\n', 'FLOORV_1.0 { global: floor_a; local: *; };\n'),
    'libfloors.so.1': ('int floor_s_old(void) { return 1; }\n', 'FLOORS_1.0 { global: floor_s_old; local: *; };\n'),
    'libflooru.so.1': ('int floor_u_old(void) { return 1; }\n', None),
}
APP_C = '''int floor_a(void); int floor_b(void); int floor_s_new(void); int floor_u_new(void); int gone(void); int egl_get(void);
int main(void) { return floor_a() + floor_b() + floor_s_new() + floor_u_new() + gone() + egl_get(); }
'''
MARK_C = '#include <stdio.h>\nint main(void) { FILE *f = fopen("%s", "w"); if (f) fclose(f); return 0; }\n'
TOOLS = ('readelf', 'ldd', 'objdump', 'file', 'ldconfig', 'nm', 'strings')


def disk_dir():
    """A folder on disk: the command refuses to unpack a package in a folder that is in memory, and /tmp is in memory on many machines."""
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def run(args, env, code=0):
    p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=120)
    assert p.returncode == code, f'{args}: exit {p.returncode}, wanted {code}\n{p.stdout}\n{p.stderr}'
    return p


def lib(env, out, name, source, script, tmp, link=(), real=None):
    """A shared library `name` in `out`; with `real`, the file is `real` and `name` is a link to it, as on a system."""
    c = tmp / 'src' / (name + '.c')
    c.parent.mkdir(exist_ok=True)
    c.write_text(source)
    args = ['gcc', '-shared', '-fPIC', f'-Wl,-soname,{name}', '-o', out / (real or name), c, *link]
    if script:
        v = c.with_suffix('.map')
        v.write_text(script)
        args.insert(3, f'-Wl,--version-script={v}')
    run(args, env)
    if real:
        (out / name).symlink_to(real)


def pack(tree, out, key, env):
    """`panpak pack`, after the links that pack asks for in the folders with programs (it names them when they are missing)."""
    args = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', out]
    p = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=120)
    if p.returncode != 0:
        for line in p.stderr.splitlines():
            parts = line.split()
            if parts[:2] == ['ln', '-s'] and len(parts) == 4:
                os.symlink(parts[2], tree / parts[3])
        run(args, env)


def system(root, real_libc, real_loader):
    """A floor system: its library folder with the glibc of this machine, and `/lib` as a link, as on a merged-/usr system."""
    d = root / 'usr/lib/x86_64-linux-gnu'
    d.mkdir(parents=True)
    shutil.copy(real_libc, d / 'libc.so.6')
    shutil.copy(real_loader, d / 'ld-linux-x86-64.so.2')
    (root / 'lib').symlink_to('usr/lib')
    return d


def main():
    if not shutil.which('gcc'):
        print('floor_check: SKIP, no gcc')
        return
    real_libc = Path(run(['gcc', '-print-file-name=libc.so.6'], os.environ).stdout.strip()).resolve()
    real_loader = Path('/lib64/ld-linux-x86-64.so.2').resolve()
    assert real_libc.is_file() and real_loader.is_file(), (real_libc, real_loader)
    with tempfile.TemporaryDirectory(prefix='panpak-floor-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = tmp / 'run'
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'),
                   XDG_CONFIG_HOME=str(tmp / 'config'), XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        env.pop('WAYLAND_DISPLAY', None)
        key = tmp / 'author.key'
        run([BIN / 'panpak', 'keygen', '-o', key], env)

        # The libraries at build time, and the package: its program links all of them; it carries libEGL and libGLdispatch.
        build = tmp / 'build'
        build.mkdir()
        for name, (src, script) in LIBS_NEW.items():
            lib(env, build, name, src, script, tmp)
        tree = tmp / 'tree'
        (tree / 'bin').mkdir(parents=True)
        (tree / 'lib').mkdir()
        lib(env, tree / 'lib', 'libGLdispatch.so.0', 'int glvnd_dispatch(void) { return 1; }\n', None, tmp)
        lib(env, tree / 'lib', 'libEGL.so.1', 'int glvnd_dispatch(void);\nint egl_get(void) { return glvnd_dispatch(); }\n', None, tmp,
            link=[f'-L{tree / "lib"}', '-l:libGLdispatch.so.0'])
        (tmp / 'src/app.c').write_text(APP_C)
        run(['gcc', '-o', tree / 'bin/app', tmp / 'src/app.c', f'-L{build}', f'-L{tree / "lib"}', '-l:libfloorv.so.1', '-l:libfloors.so.1',
             '-l:libflooru.so.1', '-l:libgone.so.1', '-l:libEGL.so.1', f'-Wl,-rpath-link,{tree / "lib"}'], env)
        (tree / 'panpak.toml').write_text('[app]\nid="org.example.floor"\nname="Floor"\nversion="1"\nentry="bin/app"\n')
        pkg = tmp / 'floor.panpak'
        pack(tree, pkg, key, env)

        # The three floor systems.
        old, new, gconv = tmp / 'floor-old', tmp / 'floor-new', tmp / 'floor-gconv'
        for r in (old, new, gconv):
            d = system(r, real_libc, real_loader)
            for name, (src, script) in (LIBS_OLD if r == old else LIBS_NEW).items():
                lib(env, d, name, src, script, tmp, real=name + ('.0.9' if r == old else '.2.0'))
            if r == old:
                (d / 'libgone.so.1').unlink(missing_ok=True)
                lib(env, d, 'libEGL.so.1', 'int egl_get(void) { return 1; }\n', None, tmp)
            else:
                lib(env, d, 'libGLdispatch.so.0', 'int glvnd_dispatch(void) { return 1; }\n', None, tmp)
                lib(env, d, 'libEGL.so.1', 'int glvnd_dispatch(void);\nint egl_get(void) { return glvnd_dispatch(); }\n', None, tmp,
                    link=[f'-L{d}', '-l:libGLdispatch.so.0'])
        # A gconv module built against a made-up libc.so.6 that has two private symbols: one that every glibc has, one that none has.
        fake = tmp / 'fakelibc'
        fake.mkdir()
        lib(env, fake, 'libc.so.6', 'int __gconv_transliterate(void) { return 0; }\nint __gconv_made_up(void) { return 0; }\n',
            'GLIBC_PRIVATE { global: __gconv_transliterate; __gconv_made_up; local: *; };\n', tmp)
        mods = gconv / 'usr/lib/x86_64-linux-gnu/gconv'
        mods.mkdir()
        lib(env, mods, 'MADEUP.so', 'int __gconv_transliterate(void); int __gconv_made_up(void);\n'
            'int gconv(void) { return __gconv_transliterate() + __gconv_made_up(); }\n', None, tmp,
            link=['-nostdlib', f'-L{fake}', '-l:libc.so.6'])

        fc = [BIN / 'panpak', 'floor-check']

        # 1. The old floor system: one line per problem, then the summary.
        p = run([*fc, pkg, '--root', old], env, code=1)
        lines = p.stdout.splitlines()
        assert ('the package needs libgone.so.1, and the floor system (floor-old) does not have it: it will not start there. '
                'Asked by: bin/app') in lines, p.stdout
        assert ('the package needs the version FLOORV_2.0 of libfloorv.so.1, and the floor system (floor-old) has libfloorv.so.1 1.0.9: it will not '
                'start there. Asked by: bin/app') in lines, p.stdout
        assert ('the package needs the symbol floor_s_new@FLOORS_1.0 of libfloors.so.1, and the floor system (floor-old) has libfloors.so.1 1.0.9 '
                'without it: it will not start there. Asked by: bin/app') in lines, p.stdout
        assert ('the package needs the symbol floor_u_new, and no library that the floor system (floor-old) gives it defines it: it will not '
                'start there. Asked by: bin/app') in lines, p.stdout
        assert 'libglvnd: the package\'s' in lines, p.stdout
        assert any(x.startswith('glibc: the system\'s (') and '; the package asks ' in x for x in lines), p.stdout
        # The symbols of the missing library are missing too: `gone` has no version, so it is a line of its own.
        assert ('the package needs the symbol gone, and no library that the floor system (floor-old) gives it defines it: it will not '
                'start there. Asked by: bin/app') in lines, p.stdout
        assert any(x.startswith('floor-old: 5 problems in 4 libraries (') and x.endswith(' of the system): the package will not start there')
                   for x in lines), p.stdout
        assert lines[-1] == 'floor check: 0 of 1 floor systems pass', p.stdout

        # 2. The new floor system passes; libglvnd is the system's.
        p = run([*fc, pkg, '--root', new], env)
        lines = p.stdout.splitlines()
        assert 'libglvnd: the system\'s' in lines, p.stdout
        assert any(x.startswith('floor-new: nothing missing (') for x in lines), p.stdout
        assert lines[-1] == 'floor check: 1 of 1 floor systems pass', p.stdout

        # 3. gconv: only the symbol that the family's libc does not define, with the module that asks for it.
        p = run([*fc, pkg, '--root', new, '--root', gconv, '--family-libc', real_libc], env, code=1)
        lines = p.stdout.splitlines()
        gl = [x for x in lines if x.startswith('the gconv modules')]
        assert len(gl) == 1, p.stdout
        assert gl[0].startswith('the gconv modules of the floor system (floor-gconv) need __gconv_made_up@GLIBC_PRIVATE, and the family\'s '
                                'libc.so.6 (') and gl[0].endswith(') does not define it: those conversions will fail there. Asked by: '
                                                                  '/usr/lib/x86_64-linux-gnu/gconv/MADEUP.so'), gl
        assert lines[-1] == 'floor check: 1 of 2 floor systems pass', p.stdout

        # 4. The glibc of the copy is the one of this machine.
        here = run([*fc, '--system-glibc'], env).stdout.strip()
        assert here != 'none' and run([*fc, '--system-glibc', '--root', new], env).stdout.strip() == here, here

        # 5. Wrong uses.
        run([*fc, pkg], env, code=2)
        run([*fc, pkg, '--root', tmp / 'nothing'], env, code=2)
        run([*fc, '--bogus'], env, code=2)

        # 6. Nothing of the package runs, and no tool is run on its files.
        marks = tmp / 'marks'
        marks.mkdir()
        probe = tmp / 'probe'
        (probe / 'bin').mkdir(parents=True)
        (tmp / 'src/mark.c').write_text(MARK_C % (marks / 'entry-ran'))
        run(['gcc', '-o', probe / 'bin/mark', tmp / 'src/mark.c'], env)
        (probe / 'bin/mark.sh').write_text(f'#!/bin/sh\ntouch {marks / "script-ran"}\n')
        (probe / 'bin/mark.sh').chmod(0o755)
        (probe / 'panpak.toml').write_text('[app]\nid="org.example.mark"\nname="Mark"\nversion="1"\nentry="bin/mark"\n')
        probe_pkg = tmp / 'mark.panpak'
        pack(probe, probe_pkg, key, env)
        fakebin = tmp / 'fakebin'
        fakebin.mkdir()
        for t in TOOLS:
            (fakebin / t).write_text(f'#!/bin/sh\necho "$0 $*" >> {marks / "tool-ran"}\nexit 1\n')
            (fakebin / t).chmod(0o755)
        traps = dict(env, PATH=f'{fakebin}:{env.get("PATH", "/usr/bin:/bin")}')
        p = run([*fc, probe_pkg, '--root', new], traps)
        assert p.stdout.splitlines()[-1] == 'floor check: 1 of 1 floor systems pass', p.stdout
        assert list(marks.iterdir()) == [], [x.read_text() if x.is_file() else x for x in marks.iterdir()]
        # The folder where the package was written is gone.
        left = list((tmp / 'cache/panpak/convert').glob('floor-check-*'))
        assert left == [], left
    print('floor_check: OK')


if __name__ == '__main__':
    main()
