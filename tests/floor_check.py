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
- the Wayland family of `.panpak/wayland/` (PANPAK-FORMAT.md §7.7): the package's copy with more symbols, the system's with all of them, two copies
  that do not contain each other (with the symbols the files ask defined by one side, and by both), `prefer_host`, a system without
  `libwayland-client.so.0`; and `pack` refuses anything but the members in that folder (`PANPAK-E0013`);
- the GLib family (PANPAK-FORMAT.md §7.7), carried among the libraries of the tree: the package's copies with more symbols, the system's with
  all of them, a system without one of the members that the package carries, a system without GLib, two copies that do not contain each other;
- the glibc family of `.panpak/glibc/` (PANPAK-FORMAT.md §7.7): it wins only where the system's glibc is lower than `[host].glibc`, the floor of
  the runtime below which it is not used, and what `pack` writes (`[host].glibc_carried`, `min_runtime = 2`) and refuses (`PANPAK-E0013`, a
  `prefer_host` that names a member, `glibc_carried` given by the author, a `[host].glibc` above the family);
- nothing of the package runs: a package whose entry and whose script would leave a mark, checked with `readelf`, `ldd`, `objdump`, `file` and
  `ldconfig` replaced by programs that leave a mark: no mark is left.
"""
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import json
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
WL_SMALL = 'int wl_a(void) { return 1; }\nint wl_b(void) { return 2; }\n'
WL_BIG = WL_SMALL + 'int wl_c(void) { return 3; }\n'
WL_X = WL_SMALL + 'int wl_x(void) { return 4; }\n'
WL_Y = WL_SMALL + 'int wl_y(void) { return 5; }\n'
# A made-up glibc: the family of a package (2.99) and an old system (2.36), with one symbol per version.
GL_SRC = 'int gl_base(void) { return 1; }\nint gl_36(void) { return 2; }\nint gl_new(void) { return 3; }\n'
GL_FAMILY = ('GLIBC_2.2.5 { global: gl_base; local: *; };\nGLIBC_2.36 { global: gl_36; } GLIBC_2.2.5;\n'
             'GLIBC_2.99 { global: gl_new; } GLIBC_2.36;\n')
GL_OLD_SRC = 'int gl_base(void) { return 1; }\nint gl_36(void) { return 2; }\n'
GL_OLD = 'GLIBC_2.2.5 { global: gl_base; local: *; };\nGLIBC_2.36 { global: gl_36; } GLIBC_2.2.5;\n'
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


def wl_package(env, tmp, key, name, carried, calls, prefer=False):
    """A package whose program calls `calls` of `libwayland-client.so.0`, which it carries (made from `carried`) in `.panpak/wayland/`, with
    `libwayland-egl.so.1`."""
    tree = tmp / name
    wl = tree / '.panpak/wayland'
    wl.mkdir(parents=True)
    (tree / 'bin').mkdir()
    lib(env, wl, 'libwayland-client.so.0', carried, None, tmp)
    lib(env, wl, 'libwayland-egl.so.1', 'int wl_egl(void) { return 1; }\n', None, tmp)
    src = tmp / 'src' / f'{name}.c'
    src.write_text(''.join(f'int {c}(void);\n' for c in calls) + 'int main(void) { return ' + ' + '.join(f'{c}()' for c in calls) + '; }\n')
    run(['gcc', '-o', tree / 'bin/app', src, f'-L{wl}', '-l:libwayland-client.so.0'], env)
    toml = f'[app]\nid="org.example.{name.replace("-", "")}"\nname="W"\nversion="1"\nentry="bin/app"\n'
    if prefer:
        toml += '[abi]\nprefer_host = ["libwayland-client.so.0"]\n'
    (tree / 'panpak.toml').write_text(toml)
    out = tmp / f'{name}.panpak'
    pack(tree, out, key, env)
    return out, tree


def wayland(env, tmp, key, real_libc, real_loader, fc):
    """The rules of the Wayland family, through floor-check, and the folder that `pack` accepts."""
    systems = {}
    for name, source, version in (('wl-small', WL_SMALL, '0.21.0'), ('wl-big', WL_BIG, '0.23.0'), ('wl-y', WL_Y, '0.22.0'), ('wl-none', None, '')):
        d = system(tmp / name, real_libc, real_loader)
        if source:
            lib(env, d, 'libwayland-client.so.0', source, None, tmp, real=f'libwayland-client.so.{version}')
            lib(env, d, 'libwayland-egl.so.1', 'int wl_egl(void) { return 1; }\n', None, tmp)
        systems[name] = tmp / name
    more, _ = wl_package(env, tmp, key, 'wl-more', WL_BIG, ['wl_a', 'wl_c'])
    only_pkg, _ = wl_package(env, tmp, key, 'wl-x', WL_X, ['wl_x'])
    both, _ = wl_package(env, tmp, key, 'wl-xa', WL_X, ['wl_a'])
    prefer, _ = wl_package(env, tmp, key, 'wl-prefer', WL_BIG, ['wl_a'], prefer=True)
    carried = "Wayland: the package's copy; "
    cases = [
        (more, 'wl-small', carried + "the package's copy exports every symbol of the system's and more"),
        (more, 'wl-big', "Wayland: the system's (0.23.0); the system's copy exports every symbol of the package's"),
        (more, 'wl-none', carried + 'the system has no libwayland-client.so.0'),
        (only_pkg, 'wl-y', carried + "neither contains the other; only the package's defines what the files ask"),
        (both, 'wl-y', "Wayland: the system's (0.22.0); neither contains the other; both or neither define what the files ask"),
        (prefer, 'wl-small', "Wayland: the system's (0.21.0); prefer_host names a member"),
    ]
    for pkg, floor, want in cases:
        p = run([*fc, pkg, '--root', systems[floor]], env)
        lines = p.stdout.splitlines()
        assert want in lines, (pkg.name, floor, p.stdout)
        assert any(x.startswith(f'{floor}: nothing missing (') for x in lines), (pkg.name, floor, p.stdout)
    # The side that loses is not used: the package's copy has wl_x, the system's does not, and with prefer_host the system's is taken.
    x_prefer, _ = wl_package(env, tmp, key, 'wl-xprefer', WL_X, ['wl_x'], prefer=True)
    p = run([*fc, x_prefer, '--root', systems['wl-y']], env, code=1)
    assert ('the package needs the symbol wl_x, and no library of the floor system (wl-y) defines it: it will not start there. '
            'Asked by: bin/app') in p.stdout.splitlines(), p.stdout
    # prefer_host with a system that lacks the family stops the resolution.
    run([*fc, prefer, '--root', systems['wl-none']], env, code=2)

    # pack: only the members, as files, and libwayland-client.so.0 among them.
    for name, bad in (('extra', lambda wl: (wl / 'libextra.so.1').write_text('x')),
                      ('link', lambda wl: (wl / 'libwayland-cursor.so.0').symlink_to('libwayland-egl.so.1')),
                      ('folder', lambda wl: (wl / 'sub').mkdir()),
                      ('noclient', lambda wl: (wl / 'libwayland-client.so.0').unlink())):
        _, tree = wl_package(env, tmp, key, f'wl-bad-{name}', WL_SMALL, ['wl_a'])
        bad(tree / '.panpak/wayland')
        args = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', tmp / f'bad-{name}.panpak']
        p = run(args, env, code=1)
        assert 'PANPAK-E0013' in p.stderr, (name, p.stderr)
    # The reserved top itself must be a folder: a file or a link there is refused, as before the Wayland folder.
    for name in ('file', 'link'):
        tree = tmp / f'top-{name}'
        (tree / 'bin').mkdir(parents=True)
        (tree / 'bin/app').write_text('#!/bin/sh\n')
        (tree / 'bin/app').chmod(0o755)
        (tree / 'panpak.toml').write_text('[app]\nid="org.example.top"\nname="T"\nversion="1"\nentry="bin/app"\n')
        (tree / 'other').mkdir()
        if name == 'file':
            (tree / '.panpak').write_text('x')
        else:
            (tree / '.panpak').symlink_to('other')
        args = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', tmp / f'top-{name}.panpak']
        p = run(args, env, code=1)
        assert 'is reserved for embedded licenses' in p.stderr, (name, p.stderr)


GL_SMALL = {'libglib-2.0.so.0': 'int g_a(void) { return 1; }\n', 'libgio-2.0.so.0': 'int gio_a(void) { return 1; }\n'}
GL_BIG = {'libglib-2.0.so.0': GL_SMALL['libglib-2.0.so.0'] + 'int g_new(void) { return 2; }\n',
          'libgio-2.0.so.0': GL_SMALL['libgio-2.0.so.0'] + 'int gio_new(void) { return 2; }\n'}
GL_Y = {'libglib-2.0.so.0': GL_SMALL['libglib-2.0.so.0'] + 'int g_y(void) { return 3; }\n', 'libgio-2.0.so.0': GL_SMALL['libgio-2.0.so.0']}
GL_X = {'libglib-2.0.so.0': GL_SMALL['libglib-2.0.so.0'] + 'int g_x(void) { return 4; }\n', 'libgio-2.0.so.0': GL_SMALL['libgio-2.0.so.0']}


def glib_package(env, tmp, key, name, carried, calls):
    """A package whose program calls `calls` of the GLib members `libglib-2.0.so.0` and `libgio-2.0.so.0`; it carries in `lib/` those of
    `carried`, and is linked against the small copy of the others."""
    tree = tmp / name
    (tree / 'bin').mkdir(parents=True)
    (tree / 'lib').mkdir()
    link = tmp / 'src' / f'{name}-link'
    link.mkdir(parents=True)
    for n, src in carried.items():
        lib(env, tree / 'lib', n, src, None, tmp)
    for n in GL_SMALL.keys() - carried.keys():
        lib(env, link, n, GL_SMALL[n], None, tmp)
    src = tmp / 'src' / f'{name}.c'
    src.write_text(''.join(f'int {c}(void);\n' for c in calls) + 'int main(void) { return ' + ' + '.join(f'{c}()' for c in calls) + '; }\n')
    run(['gcc', '-o', tree / 'bin/app', src, f'-L{tree / "lib"}', f'-L{link}', '-l:libglib-2.0.so.0', '-l:libgio-2.0.so.0'], env)
    (tree / 'panpak.toml').write_text(f'[app]\nid="org.example.{name.replace("-", "")}"\nname="G"\nversion="1"\nentry="bin/app"\n')
    out = tmp / f'{name}.panpak'
    pack(tree, out, key, env)
    return out


def glib_family(env, tmp, key, real_libc, real_loader, fc):
    """The rules of the GLib family, through floor-check: the same as Wayland's, on all the members together, and the system wins only with
    every member that the package carries."""
    systems = {}
    for name, libs in (('gl-small', GL_SMALL), ('gl-big', GL_BIG), ('gl-y', GL_Y), ('gl-noglib', {}),
                       ('gl-nogio', {'libglib-2.0.so.0': GL_BIG['libglib-2.0.so.0']})):
        d = system(tmp / name, real_libc, real_loader)
        for n, src in libs.items():
            lib(env, d, n, src, None, tmp)
        systems[name] = tmp / name
    more = glib_package(env, tmp, key, 'gl-more', GL_BIG, ['g_a', 'gio_new'])
    small = glib_package(env, tmp, key, 'gl-less', GL_SMALL, ['g_a', 'gio_a'])
    only_pkg = glib_package(env, tmp, key, 'gl-x', GL_X, ['g_x', 'gio_a'])
    carried = "GLib: the package's copy; "
    cases = [
        (more, 'gl-small', carried + "the package's copy exports every symbol of the system's and more"),
        (small, 'gl-big', "GLib: the system's (libglib-2.0.so.0); the system's copy exports every symbol of the package's"),
        (more, 'gl-big', "GLib: the system's (libglib-2.0.so.0); the system's copy exports every symbol of the package's"),
        (small, 'gl-nogio', carried + 'the system lacks a member that the package carries'),
        (more, 'gl-noglib', carried + 'the system has no member'),
        (only_pkg, 'gl-y', carried + "neither contains the other; only the package's defines what the files ask"),
    ]
    for pkg, floor, want in cases:
        p = run([*fc, pkg, '--root', systems[floor]], env)
        lines = p.stdout.splitlines()
        assert want in lines, (pkg.name, floor, p.stdout)
        assert any(x.startswith(f'{floor}: nothing missing (') for x in lines), (pkg.name, floor, p.stdout)

    # A package that carries only some members that the files need: its copies would win (rule 1), but a member it lacks would come from the
    # system, next to them. The family does not apply, and the atomic rule decides as before it: no GLib line.
    part = glib_package(env, tmp, key, 'gl-part', {'libglib-2.0.so.0': GL_BIG['libglib-2.0.so.0']}, ['g_a', 'gio_a'])
    p = run([*fc, part, '--root', systems['gl-small']], env)
    assert not any(x.startswith('GLib:') for x in p.stdout.splitlines()), p.stdout
    assert 'gl-small: nothing missing (' in p.stdout, p.stdout


EN_SMALL = 'int enchant_a(void) { return 1; }\n'
EN_BIG = EN_SMALL + 'int enchant_new(void) { return 2; }\n'
EN_OLD = EN_SMALL + 'int enchant_relocate(void) { return 3; }\n'


def enchant_family(env, tmp, key, real_libc, real_loader, fc):
    """The rule of the Enchant family, through floor-check: the system's copy wins whenever it defines what the files ask, even when the package's
    exports more (where the GLib and Wayland families would take the package's); the package's wins only when the system's lacks it."""
    systems = {}
    for name, src in (('en-small', EN_SMALL), ('en-old', EN_OLD), ('en-none', None)):
        d = system(tmp / name, real_libc, real_loader)
        if src:
            lib(env, d, 'libenchant-2.so.2', src, None, tmp)
        systems[name] = tmp / name

    def package(name, calls):
        tree = tmp / name
        (tree / 'bin').mkdir(parents=True)
        (tree / 'lib').mkdir()
        lib(env, tree / 'lib', 'libenchant-2.so.2', EN_BIG, None, tmp)
        src = tmp / 'src' / f'{name}.c'
        src.write_text(''.join(f'int {c}(void);\n' for c in calls) + 'int main(void) { return ' + ' + '.join(f'{c}()' for c in calls) + '; }\n')
        run(['gcc', '-o', tree / 'bin/app', src, f'-L{tree / "lib"}', '-l:libenchant-2.so.2'], env)
        (tree / 'panpak.toml').write_text(f'[app]\nid="org.example.{name.replace("-", "")}"\nname="E"\nversion="1"\nentry="bin/app"\n')
        out = tmp / f'{name}.panpak'
        pack(tree, out, key, env)
        return out

    old_api = package('en-a', ['enchant_a'])
    new_api = package('en-new', ['enchant_a', 'enchant_new'])
    system_side = "Enchant: the system's (libenchant-2.so.2); the system's copy defines what the files ask"
    cases = [
        (old_api, 'en-small', system_side),
        (old_api, 'en-old', system_side),
        (new_api, 'en-small', "Enchant: the package's copy; the system's copy lacks what the files ask; its providers are hidden in the isolated view"),
        (old_api, 'en-none', "Enchant: the package's copy; the system has no libenchant-2.so.2"),
    ]
    for pkg, floor, want in cases:
        p = run([*fc, pkg, '--root', systems[floor]], env)
        lines = p.stdout.splitlines()
        assert want in lines, (pkg.name, floor, p.stdout)
        assert any(x.startswith(f'{floor}: nothing missing (') for x in lines), (pkg.name, floor, p.stdout)


def manifest(pkg):
    """The signed manifest of a package, as text (its place is in the footer, the last 80 bytes)."""
    b = Path(pkg).read_bytes()
    _, _, _, _, _, off, length, _ = struct.unpack('<8sIIQQQQ32s', b[-80:])
    return b[off:off + length].decode()


def gl_package(env, tmp, key, name, call, real_loader, toml_extra='', interp=None):
    """A package with a library that calls `call` of `libc.so.6`, built against the made-up family that it carries in `.panpak/glibc/` with the
    loader; with `interp`, also a program whose interpreter is that path."""
    tree = tmp / name
    gl = tree / '.panpak/glibc'
    gl.mkdir(parents=True)
    (tree / 'bin').mkdir()
    (tree / 'lib').mkdir()
    lib(env, gl, 'libc.so.6', GL_SRC, GL_FAMILY, tmp, link=['-nostdlib'])
    shutil.copy(real_loader, gl / 'ld-linux-x86-64.so.2')
    lib(env, tree / 'lib', 'libglapp.so.1', f'int {call}(void);\nint glapp(void) {{ return {call}(); }}\n', None, tmp,
        link=['-nostdlib', f'-L{gl}', '-l:libc.so.6'])
    if interp:
        src = tmp / 'src' / f'{name}-main.c'
        src.write_text('int main(void) { return 0; }\n')
        run(['gcc', '-o', tree / 'bin/app', src, f'-Wl,--dynamic-linker={interp}'], env)
    else:
        (tree / 'bin/app').write_text('#!/bin/sh\n')
        (tree / 'bin/app').chmod(0o755)
    (tree / 'panpak.toml').write_text(f'[app]\nid="org.example.{name.replace("-", "")}"\nname="G"\nversion="1"\nentry="bin/app"\n' + toml_extra)
    out = tmp / f'{name}.panpak'
    pack(tree, out, key, env)
    return out, tree


def glibc(env, tmp, key, real_libc, real_loader, fc):
    """The glibc family through floor-check, and what `pack` writes and refuses for it."""
    host = system(tmp / 'gl-host', real_libc, real_loader)
    have = run([*fc, '--system-glibc', '--root', tmp / 'gl-host'], env).stdout.strip().split()[-1]
    old = tmp / 'gl-old'
    d = old / 'usr/lib/x86_64-linux-gnu'
    d.mkdir(parents=True)
    lib(env, d, 'libc.so.6', GL_OLD_SRC, GL_OLD, tmp, link=['-nostdlib'])
    shutil.copy(real_loader, d / 'ld-linux-x86-64.so.2')
    (old / 'lib').symlink_to('usr/lib')
    assert host.is_dir()
    new, _ = gl_package(env, tmp, key, 'gl-new', 'gl_new', real_loader)
    base, _ = gl_package(env, tmp, key, 'gl-base', 'gl_base', real_loader)
    m = manifest(new)
    assert 'glibc = "2.99"' in m and 'glibc_carried = "2.99"' in m and 'min_runtime' not in m, m
    assert 'glibc = "2.2.5"' in manifest(base), manifest(base)
    cases = [
        # The system cannot run the files: the family.
        (new, 'gl-host', 0, f"glibc: the package's family (2.99); the system's ({have}) is lower than the package asks (2.99)"),
        # The system is enough: its glibc, also below the floor of the runtime (never worse than without the family).
        (base, 'gl-host', 0, f"glibc: the system's ({have}); the package asks 2.2.5"),
        (base, 'gl-old', 0, "glibc: the system's (2.36); the package asks 2.2.5"),
        # Below the floor the family is not used: the line of the refusal of install.
        (new, 'gl-old', 1, 'G cannot be installed on this system: the system is too old for it. Panpak supports it on Ubuntu 24.04, Linux Mint 22, '
                           'Debian 13 and equivalent systems, or newer. Asked by: lib/libglapp.so.1'),
    ]
    for pkg, floor, code, want in cases:
        p = run([*fc, pkg, '--root', tmp / floor], env, code=code)
        assert want in p.stdout.splitlines(), (pkg.name, floor, p.stdout)
        if code == 0:
            assert any(x.startswith(f'{floor}: nothing missing (') for x in p.stdout.splitlines()), (pkg.name, floor, p.stdout)
    # A program whose interpreter is the entry `loader` of the farm: runtime level 2.
    lvl2, tree = gl_package(env, tmp, key, 'gl-interp', 'gl_base', real_loader, interp='/t/.farm/loader')
    assert 'min_runtime = 2' in manifest(lvl2), manifest(lvl2)

    # Without the isolated view, `install` of that package succeeds and then warns (PANPAK-FORMAT.md §7.4); an install that fails does not warn,
    # and with the view there is no warning.
    warning = 'G is installed, but it cannot start on this computer yet: it needs a permission from the system.'
    def install(home, pkg, mask, code):
        e = dict(env, HOME=str(home), XDG_DATA_HOME=str(home / 'data'), XDG_CACHE_HOME=str(home / 'cache'), XDG_CONFIG_HOME=str(home / 'config'))
        cmd = [BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg]
        if mask:
            # A copy of the machine where /usr/bin/bwrap cannot be used (as tests/view.py does).
            cmd = ['/usr/bin/bwrap', '--unshare-user', '--bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc',
                   '--ro-bind', '/dev/null', '/usr/bin/bwrap', '--', *cmd]
        return run(cmd, e, code=code)
    p = install(tmp / 'home-noview', lvl2, True, 0)
    assert warning in p.stderr and 'installed: org.example.glinterp' in p.stdout, p.stdout + p.stderr
    assert p.stderr.rstrip().splitlines()[-1].startswith('panpak: WARNING: ' + warning), p.stderr
    key2 = tmp / 'other.key'
    run([BIN / 'panpak', 'keygen', '-o', key2], env)
    other = tmp / 'gl-interp-other.panpak'
    pack(tree, other, key2, env)
    p = install(tmp / 'home-noview', other, True, 1)
    assert 'PANPAK-E1004' in p.stderr and warning not in p.stderr, p.stderr
    p = install(tmp / 'home-view', lvl2, False, 0)
    assert warning not in p.stderr, p.stderr

    # pack refuses: a file that is not a member, a family without its loader, prefer_host on a member, glibc_carried given by the author,
    # and a [host].glibc above the family.
    def again(tree, out):
        args = [BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', tmp / out]
        return run(args, env, code=1).stderr
    for name, bad in (('extra', lambda gl: (gl / 'libextra.so.1').write_text('x')),
                      ('nss', lambda gl: (gl / 'libnss_madeup.so.2').write_text('x')),
                      ('noloader', lambda gl: (gl / 'ld-linux-x86-64.so.2').unlink())):
        _, tree = gl_package(env, tmp, key, f'gl-bad-{name}', 'gl_base', real_loader)
        bad(tree / '.panpak/glibc')
        err = again(tree, f'gl-bad-{name}-2.panpak')
        assert 'PANPAK-E0013' in err, (name, err)
    for name, extra, want in (('prefer', '[abi]\nprefer_host = ["libm.so.6"]\n', 'prefer_host names libm.so.6, which is part of the glibc family that the package carries: the family is used whole, from the package or from the system. Remove libm.so.6 from prefer_host.'),
                              ('carried', '[host]\nglibc_carried = "2.99"\n', 'glibc_carried is written by panpak pack from .panpak/glibc/: remove it from panpak.toml.'),
                              ('above', '[host]\nglibc = "3.0"\n', 'the files of the package ask glibc 3.0, more than the family it carries (2.99): build it again on its image, or lower the value given in panpak.toml.')):
        _, tree = gl_package(env, tmp, key, 'gl-ok-' + name, 'gl_base', real_loader)
        toml = tree / 'panpak.toml'
        toml.write_text(toml.read_text() + extra)
        err = again(tree, f'gl-{name}.panpak')
        assert want in err, (name, err)


def inspect_and_doctor(env, tmp, key, real_loader):
    """`inspect` and `doctor` on installed apps (PANPAK-FORMAT.md §7.7): the made-up glibc family (2.99) wins on this machine, whose glibc is
    lower; the made-up Wayland copy has only what its program asks, so it wins by rule 3 (by rule 5 on a system without Wayland)."""
    gl, _ = gl_package(env, tmp, key, 'id-gl', 'gl_new', real_loader)
    wl, _ = wl_package(env, tmp, key, 'id-wl', WL_X, ['wl_a', 'wl_x'])
    cli = [BIN / 'panpak']
    # A package file: only what its manifest says.
    p = run([*cli, 'inspect', '--json', '--', gl], env)
    j = json.loads(p.stdout)['data']['families']
    assert j['glibc']['side'] is None and j['glibc']['asks'] == '2.99' and j['glibc']['carried'] == '2.99' and j['wayland'] is None, p.stdout
    assert 'C library: the app carries 2.99; it is used only on systems whose C library is older than 2.99' in run([*cli, 'inspect', gl], env).stdout
    for pkg in (gl, wl):
        run([*cli, 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', BIN / 'panpak-stub', pkg], env)
    have = run([*cli, 'floor-check', '--system-glibc'], env).stdout.strip()
    j = json.loads(run([*cli, 'inspect', '--json', 'org.example.idgl'], env).stdout)['data']['families']
    assert j['glibc'] == {'side': 'package', 'system': have, 'asks': '2.99', 'carried': '2.99'} and j['wayland'] is None, j
    line = f"C library: the app's (2.99), because the system's ({have}) is older than the app asks (2.99)"
    assert line in run([*cli, 'inspect', 'org.example.idgl'], env).stdout.splitlines()
    j = json.loads(run([*cli, 'inspect', '--json', 'org.example.idwl'], env).stdout)['data']['families']
    assert j['glibc']['side'] == 'system' and j['glibc']['carried'] is None, j
    w = j['wayland']
    assert set(w) == {'side', 'rule'} and w['side'] == 'package' and w['rule'] in ('only_this_side_has_asked', 'no_system_copy'), j
    note = ('NOTE G uses the C library that it carries, because this system\'s is older than it needs: the security updates of the system do not '
            'reach it until G is updated.')
    # doctor: the plain line only for the app whose family wins; Wayland and the versions only with --details.
    p = run([*cli, 'doctor'], env)
    lines = p.stdout.splitlines()
    assert note in lines and not any('C library:' in x or 'Wayland: the' in x for x in lines), p.stdout
    p = run([*cli, 'doctor', '--details'], env)
    lines = p.stdout.splitlines()
    assert lines[lines.index(note) + 1] == f'     G: {line}', p.stdout
    assert any(x.startswith("OK   W: Wayland: the app's copy: ") for x in lines), p.stdout
    # doctor <app>: the same line, once, from the resolution of its library lines.
    p = run([*cli, 'doctor', 'org.example.idgl'], env)
    assert p.stdout.splitlines().count(note) == 1, p.stdout
    # In Italian: the words come from po/it.po.
    it = dict(env, LC_ALL='it_IT.UTF-8', LANGUAGE='it')
    want = po_text("C library: the app's ({carried}), because the system's ({have}) is older than the app asks ({needs})")
    want = want.replace('{carried}', '2.99').replace('{needs}', '2.99').replace('{have}', have)
    assert want in run([*cli, 'inspect', 'org.example.idgl'], it).stdout.splitlines(), want
    want = po_text("{name} uses the C library that it carries, because this system's is older than it needs: the security updates of the "
                   "system do not reach it until {name} is updated.").replace('{name}', 'G')
    assert 'NOTE ' + want in run([*cli, 'doctor'], it).stdout.splitlines(), want


def po_text(msgid):
    """The translation of `msgid` in po/it.po (one-line entries)."""
    lines = (ROOT / 'po' / 'it.po').read_text().splitlines()
    i = lines.index('msgid ' + json.dumps(msgid, ensure_ascii=False))
    return json.loads(lines[i + 1].removeprefix('msgstr '))

def main():
    if not shutil.which('gcc'):
        isolation.skip('no gcc')
    real_libc = Path(run(['gcc', '-print-file-name=libc.so.6'], os.environ).stdout.strip()).resolve()
    real_loader = Path('/lib64/ld-linux-x86-64.so.2').resolve()
    assert real_libc.is_file() and real_loader.is_file(), (real_libc, real_loader)
    with tempfile.TemporaryDirectory(prefix='panpak-floor-', dir=disk_dir()) as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('floorcheck-rt-')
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
        assert ('the package needs the symbol floor_u_new, and no library of the floor system (floor-old) defines it: it will not '
                'start there. Asked by: bin/app') in lines, p.stdout
        assert 'libglvnd: the package\'s' in lines, p.stdout
        assert any(x.startswith('glibc: the system\'s (') and '; the package asks ' in x for x in lines), p.stdout
        # The symbols of the missing library are missing too: `gone` has no version, so it is a line of its own.
        assert ('the package needs the symbol gone, and no library of the floor system (floor-old) defines it: it will not '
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

        # 6. The Wayland family.
        wayland(env, tmp, key, real_libc, real_loader, fc)
        glib_family(env, tmp, key, real_libc, real_loader, fc)
        enchant_family(env, tmp, key, real_libc, real_loader, fc)
        glibc(env, tmp, key, real_libc, real_loader, fc)
        inspect_and_doctor(env, tmp, key, real_loader)

        # 7. Nothing of the package runs, and no tool is run on its files.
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
