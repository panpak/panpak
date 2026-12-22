#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A program of the app that the entry does not run (a secondary program, PANPAK-FORMAT.md §7.2) and that needs a library of the system that is missing.

The AppImage of the test has an `AppRun` that runs `usr/bin/app` (a copy of the host's `true`), and `usr/bin/helper`, built here against
`libpanpak-absent.so.1`, which is neither in the AppImage nor on the system: as with the AppImage, the app works and the helper does not.

Checked, with the real `panpak` and `panpak-stub`:
- the converted app installs, and install names the program that will not work and the library it lacks;
- doctor and inspect (text and JSON) say the same, and doctor does not call the library one that only modules ask for;
- when the library arrives on the system (a fake `ldconfig` of the test lists it, tests/fake_programs.py), doctor and inspect no longer name the
  program: nothing is installed again;
- an `AppRun` that runs the helper makes it a main program: install fails and names the library, as before;
- with the program as the entry, the files next to it that need the missing library (the helper and a plug-in) cannot load, so they are left out of the
  symbol check (PANPAK-FORMAT.md §7, rule 4): install does not say the app may stop, doctor says every symbol is defined and, with `--details`, names
  them; when the library arrives, they are checked again and the plug-in's own missing symbol counts.
The farm link that the runtime makes for the library once `/etc/ld.so.cache` changes is checked by a unit test of the stub (the test cannot change that file).
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import isolation
import appimage_head

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
# The release build that reads a folder of fake programs: the inventory of the libraries comes from a fake ldconfig.
BIN = fake_programs.require(fake_programs.RELEASE)

LIB = 'libpanpak-absent.so.1'
APPRUN = '''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/app" "$@"
'''
APPRUN_HELPER = '''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/helper" "$@"
'''


def run(args, env, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
    if ok:
        assert p.returncode == 0, f'{args}:\n{p.stdout}{p.stderr}'
    return p


def make_appimage(tmp, name, apprun, build, extra=()):
    src = tmp / f'src-{name}'
    (src / 'usr/bin').mkdir(parents=True)
    for f in extra:
        shutil.copyfile(build / f, src / 'usr/bin' / f)
    shutil.copyfile(Path(shutil.which('true')).resolve(), src / 'usr/bin/app')
    shutil.copyfile(build / 'helper', src / 'usr/bin/helper')
    for p in ('app', 'helper'):
        (src / 'usr/bin' / p).chmod(0o755)
    (src / 'AppRun').write_text(apprun)
    (src / 'AppRun').chmod(0o755)
    (src / f'{name}.desktop').write_text(f'[Desktop Entry]\nType=Application\nName={name}\nExec=AppRun\nIcon={name}\n')
    image = tmp / f'{name}.squashfs'
    run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], os.environ)
    appimage_head.wrap(image)
    return image


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-secondary-', dir=ROOT / 'target') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'))
        key = tmp / 'secret.key'
        key.write_text((bytes([41]) * 32).hex() + '\n')
        key.chmod(0o600)
        # The library and the helper are built outside the AppImage; only the helper goes in it.
        build = tmp / 'build'
        build.mkdir()
        (build / 'absent.c').write_text('int absent(void) { return 1; }\n')
        (build / 'helper.c').write_text('int absent(void);\nint main(void) { return absent() == 0; }\n')
        run(['gcc', '-shared', '-fPIC', f'-Wl,-soname,{LIB}', '-o', build / LIB, build / 'absent.c'], os.environ)
        run(['gcc', '-o', build / 'helper', build / 'helper.c', '-L', build, f'-l:{LIB}'], os.environ)
        # A plug-in that needs the library (kept even though no symbol of it is used) and calls a function that nothing defines.
        (build / 'plug.c').write_text('int absent(void);\nint nowhere_fn(void);\nint plug(void) { return absent() + nowhere_fn(); }\n')
        run(['gcc', '-shared', '-fPIC', '-o', build / 'libplug.so', build / 'plug.c', '-L', build, '-Wl,--no-as-needed', f'-l:{LIB}'], os.environ)
        # An `ldconfig` of the test: the system's inventory, and later the library too.
        inventory = subprocess.run(['ldconfig', '-p'], capture_output=True, check=True).stdout
        (tmp / 'inventory').write_bytes(inventory)
        tools = fake_programs.folder(tmp / 'tools')
        fake_programs.program(tools / 'ldconfig', f'#!/bin/sh\nexec /bin/cat "{tmp}/inventory"\n')
        env['PANPAK_TEST_TOOLS_DIR'] = str(tools)

        image = make_appimage(tmp, 'secprog', APPRUN, build)
        pkg = tmp / 'secprog.panpak'
        app_id = 'org.example.secprog'
        run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', app_id, '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry', 'AppRun', '-o', pkg], env)
        i = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
        said = ('panpak install: 1 program(s) of secprog will not work on this computer: libraries of the system that they need are missing, as with the '
                'original AppImage. secprog itself starts normally. If the libraries are installed later, these programs work too, without installing '
                f'secprog again.\n  usr/bin/helper: missing {LIB}\n')
        assert said in i.stderr, i.stdout + i.stderr
        record = tmp / 'data/panpak/apps' / app_id / 'current'
        note = (f'NOTE program usr/bin/helper: will not work here; missing libraries: {LIB} (installing them is enough: the app need not be installed '
                'again)')
        d = run([BIN / 'panpak', 'doctor', record], env, ok=False).stdout
        assert note in d, d
        assert f'lib {LIB}: not available here' not in d and 'unresolved libraries' not in d, d
        t = run([BIN / 'panpak', 'inspect', app_id], env).stdout
        assert ('programs that will not work on this system (libraries of the system that they need are missing; the app starts, and these programs '
                f'do not):\n  usr/bin/helper: missing {LIB}\n') in t, t
        j = json.loads(run([BIN / 'panpak', 'inspect', '--json', app_id], env).stdout)['data']
        assert j['programs_not_working'] == [{'program': 'usr/bin/helper', 'missing': [LIB]}], j

        # The library arrives on the system: the program is no longer named, and the app is not installed again.
        with (tmp / 'inventory').open('ab') as f:
            f.write(f'\t{LIB} (libc6,x86-64) => {build / LIB}\n'.encode())
        d = run([BIN / 'panpak', 'doctor', record], env, ok=False).stdout
        assert 'NOTE program usr/bin/helper' not in d, d
        assert 'programs that will not work' not in run([BIN / 'panpak', 'inspect', app_id], env).stdout
        assert json.loads(run([BIN / 'panpak', 'inspect', '--json', app_id], env).stdout)['data']['programs_not_working'] == []
        (tmp / 'inventory').write_bytes(inventory)

        # The script runs the helper: it is a main program, and install fails with the library named.
        image = make_appimage(tmp, 'mainprog', APPRUN_HELPER, build)
        pkg = tmp / 'mainprog.panpak'
        run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', 'org.example.mainprog', '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry', 'AppRun',
             '-o', pkg], env)
        i = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env, ok=False)
        assert i.returncode != 0, i.stdout + i.stderr
        assert f'{LIB} missing on the host and not included in the tree: the app cannot start here' in i.stderr, i.stdout + i.stderr
        assert not (tmp / 'data/panpak/apps/org.example.mainprog/current').exists()

        # The program as the entry, with the helper and a plug-in next to it that cannot load: left out of the symbol check.
        image = make_appimage(tmp, 'plugprog', APPRUN, build, extra=('libplug.so',))
        pkg = tmp / 'plugprog.panpak'
        run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', 'org.example.plugprog', '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry',
             'usr/bin/app', '-o', pkg], env)
        i = run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
        assert 'may stop on this system' not in i.stderr, i.stdout + i.stderr
        record = tmp / 'data/panpak/apps/org.example.plugprog/current'
        every = 'symbols: every symbol that the app and the chosen libraries need is defined'
        left_out = ('NOTE symbols: 2 files cannot load on this system and were left out of the check (a library they need is not found or cannot load):\n'
                    f'       usr/bin/helper: {LIB} is not found\n       usr/bin/libplug.so: {LIB} is not found\n')
        d = run([BIN / 'panpak', 'doctor', record], env, ok=False).stdout
        assert every in d and 'NOTE symbols: 2 files' not in d, d
        d = run([BIN / 'panpak', 'doctor', '--details', record], env, ok=False).stdout
        assert every in d and left_out in d, d
        # The library arrives: the plug-in loads, so it is checked, and the function that nothing defines counts.
        with (tmp / 'inventory').open('ab') as f:
            f.write(f'\t{LIB} (libc6,x86-64) => {build / LIB}\n'.encode())
        d = run([BIN / 'panpak', 'doctor', '--details', record], env, ok=False).stdout
        assert 'symbols: 1 needed by the app or the chosen libraries are defined by none of them' in d, d
        assert 'usr/bin/libplug.so: 1 symbols, for example nowhere_fn' in d and 'NOTE symbols:' not in d, d
        (tmp / 'inventory').write_bytes(inventory)
        print('secondary programs: install, doctor, inspect, a library that arrives later, a main program, a plug-in that cannot load PASS')


if __name__ == '__main__':
    main()
