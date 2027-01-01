#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`GTK_THEME` on a desktop that is dark already (PANPAK-FORMAT.md §9.1, "Dark theme"): every app gets it but one that carries libadwaita, by the SONAMEs of the signed index. With a fake
`gsettings`, which the debug build with the feature test-fake-programs runs. The libraries are empty ones with the names of the real ones.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DEBUG = ROOT / 'target/x86_64-unknown-linux-musl/debug'
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
fake_programs.require(DEBUG)
import isolation  # noqa: E402

GTK3, GTK4, ADW = 'libgtk-3.so.0', 'libgtk-4.so.1', 'libadwaita-1.so.0'


def main():
    if not shutil.which('gcc'):
        sys.exit('FAIL: gcc is missing: it makes the empty libraries of this test')
    with tempfile.TemporaryDirectory(prefix='panpak-dark-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        tools = fake_programs.folder(tmp / 'tools')
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'), XDG_RUNTIME_DIR=str(isolation.runtime_dir('dark-rt-')),
                   PANPAK_TEST_TOOLS_DIR=str(tools), PANPAK_NO_BACKGROUND='1', LC_ALL='C')
        for k in ('WAYLAND_DISPLAY', 'DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'XDG_CURRENT_DESKTOP', 'GTK_THEME'):
            env.pop(k, None)

        def run(*args, **more):
            p = subprocess.run([str(a) for a in args], env=dict(env, **more), capture_output=True, text=True, timeout=120)
            assert p.returncode == 0, f'{args}: {p.stdout}{p.stderr}'
            return p.stdout

        def desktop(scheme):
            fake_programs.program(tools / 'gsettings', f'#!/bin/sh\ncase "$3" in color-scheme) echo "\'{scheme}\'";; gtk-theme) echo "\'Yaru\'";; esac\n')

        run(DEBUG / 'panpak', 'keygen', '-o', tmp / 'key')
        cases = {'plain': (), 'three': (GTK3,), 'four': (GTK4,), 'adw': (GTK4, ADW), 'both': (GTK3, GTK4, ADW)}
        for name, libs in cases.items():
            tree = tmp / name
            (tree / 'lib').mkdir(parents=True)
            (tree / 'run').write_text('#!/bin/sh\necho "theme=${GTK_THEME-none}"\n')
            (tree / 'run').chmod(0o755)
            for lib in libs:
                subprocess.run(['gcc', '-shared', '-nostdlib', '-x', 'c', '/dev/null', f'-Wl,-soname,{lib}', '-o', tree / 'lib' / lib], check=True)
            (tree / 'panpak.toml').write_text(f'[app]\nid = "org.example.{name}"\nname = "{name}"\nversion = "1"\nentry = "run"\n')
            run(DEBUG / 'panpak', 'pack', tree, '--stub', DEBUG / 'panpak-stub', '--secret-file', tmp / 'key', '-o', tmp / f'{name}.panpak')
            run(DEBUG / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', DEBUG / 'panpak-stub', tmp / f'{name}.panpak')

        def themes(**more):
            out = {n: next(l for l in run(tmp / '.local/bin' / f'org.example.{n}', **more).splitlines() if l.startswith('theme=')) for n in cases}
            return {n: t[6:] for n, t in out.items()}

        desktop('prefer-dark')
        got = themes()
        assert got == {'plain': 'Yaru:dark', 'three': 'Yaru:dark', 'four': 'Yaru:dark', 'adw': 'none', 'both': 'none'}, got
        print('dark: every app gets the theme but the ones that carry libadwaita PASS')
        desktop('default')
        assert set(themes().values()) == {'none'}
        print('light: no app gets one PASS')
        assert set(themes(GTK_THEME='Mine').values()) == {'Mine'}
        print('the one of the person stays, for every app PASS')


if __name__ == '__main__':
    main()
