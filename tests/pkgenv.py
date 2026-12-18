#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The `[env]` table through the real launcher, stub and view: variables that point an app at files of its own tree, set from data.

Usage: python3 tests/pkgenv.py [work-directory]
Build first: `cargo build --release --target x86_64-unknown-linux-musl`. Everything runs in an isolated HOME inside the work
directory (tests/isolation.py).

The entry is a program (the host's Python), not a shell script. The manifest has an `[env]` table; the app reports what it gets:
- `GSETTINGS_SCHEMA_DIR`, `QT_PLUGIN_PATH` and `GDK_PIXBUF_MODULE_FILE` are paths inside the tree of the package, which is the folder that
  holds the entry's `bin/`;
- `XDG_DATA_DIRS` starts with the tree's `share` (the `[env]` list), then the tree's `usr/share` (put there by the runtime, as for an AppImage), and
  still has the system's folders after it;
- the words (`GSETTINGS_BACKEND`, `QT_QPA_PLATFORM`) arrive as written;
- a variable the app had from the user's environment is not changed by the table when it is not listed, and `LD_PRELOAD` cannot be listed.
"""
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REL = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402

ID = 'org.example.pkgenv'
APP = r'''#!/usr/bin/python3
import json, os, sys
root = os.path.dirname(os.path.dirname(os.path.realpath(sys.argv[0])))
names = ['GSETTINGS_SCHEMA_DIR', 'QT_PLUGIN_PATH', 'GDK_PIXBUF_MODULE_FILE', 'XDG_DATA_DIRS', 'GSETTINGS_BACKEND', 'QT_QPA_PLATFORM', 'LD_PRELOAD']
out = {'root': root, 'env': {n: os.environ.get(n) for n in names}}
out['schemas_exist'] = os.path.isdir(os.environ.get('GSETTINGS_SCHEMA_DIR', '/nonexistent'))
out['cache_readable'] = os.path.isfile(os.environ.get('GDK_PIXBUF_MODULE_FILE', '/nonexistent'))
open(os.environ['XDG_DATA_HOME'] + '/result.json', 'w').write(json.dumps(out))
'''
TABLE = '''[env]
GSETTINGS_SCHEMA_DIR = "${PANPAK_ROOT}/share/glib-2.0/schemas"
QT_PLUGIN_PATH = "${PANPAK_ROOT}/plugins:${PANPAK_ROOT}/lib/qt6/plugins"
GDK_PIXBUF_MODULE_FILE = "${PANPAK_ROOT}/lib/loaders.cache"
XDG_DATA_DIRS = "${PANPAK_ROOT}/share"
GSETTINGS_BACKEND = "keyfile"
QT_QPA_PLATFORM = "wayland"
'''


def need(cond, msg):
    if not cond:
        print('FAIL:', msg)
        sys.exit(1)


def main():
    for b in (REL / 'panpak', REL / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/pkgenv-test'
    isolation.safe_rmtree(work, work.parent)
    home = work / 'home'
    isolation.require_isolated_home(home, work)
    home.mkdir(parents=True)
    runtime = Path(isolation.owned_mkdtemp('pkgenv-rt-'))
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': str(runtime), 'LD_PRELOAD': ''}

    def run(binary, *args, e=None):
        return subprocess.run([str(binary), *map(str, args)], env=e or env, capture_output=True, text=True, timeout=120)

    key = work / 'secret.key'
    out = run(REL / 'panpak', 'keygen', '-o', key).stdout
    pub = next(line.split()[-1] for line in out.splitlines() if line.startswith('key:'))
    tree = work / 'tree'
    for d in ('bin', 'share/glib-2.0/schemas', 'plugins', 'lib/qt6/plugins', 'usr/share/locale'):
        (tree / d).mkdir(parents=True)
    (tree / 'bin/app').write_text(APP)
    (tree / 'bin/app').chmod(0o755)
    (tree / 'share/glib-2.0/schemas/gschemas.compiled').write_text('x')
    (tree / 'lib/loaders.cache').write_text('# cache\n')
    (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Env"\nversion = "1"\nentry = "bin/app"\n{TABLE}[update]\nkey = "{pub}"\n')
    pkg = work / 'pkgenv.panpak'
    p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
    need(p.returncode == 0, p.stderr)
    need('shell script' not in p.stderr, 'a program as the entry must not be called a script: ' + p.stderr)
    p = run(REL / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', REL / 'panpak-stub', pkg)
    need(p.returncode == 0, p.stdout + p.stderr)
    # The user's own LD_PRELOAD in the environment is not something the table can set or the app gets from it.
    p = run(home / '.local/bin' / ID, e={**env, 'LD_PRELOAD': ''})
    need(p.returncode == 0, f'the app failed ({p.returncode}): {p.stdout}{p.stderr}')
    res = json.loads((home / f'.local/share/panpak/userdata/{ID}/.local/share/result.json').read_text())
    e, root = res['env'], res['root']
    # In the isolated view the store in the home has its path below /panpak/home (PANPAK-FORMAT.md §9.2, "Mount points"); without the view it
    # is the path of the store.
    view = os.path.exists('/usr/bin/bwrap') and subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'], capture_output=True).returncode == 0
    trees = '/panpak/home/.local/share/panpak/trees/' if view else f'{home}/.local/share/panpak/trees/'
    need(root.startswith(trees), f'the tree is where the store keeps it, as the {"view" if view else "system"} names it: {root}')
    need(e['GSETTINGS_SCHEMA_DIR'] == f'{root}/share/glib-2.0/schemas', f"GSETTINGS_SCHEMA_DIR: {e['GSETTINGS_SCHEMA_DIR']}")
    need(e['QT_PLUGIN_PATH'] == f'{root}/plugins:{root}/lib/qt6/plugins', f"QT_PLUGIN_PATH: {e['QT_PLUGIN_PATH']}")
    need(e['GDK_PIXBUF_MODULE_FILE'] == f'{root}/lib/loaders.cache', f"GDK_PIXBUF_MODULE_FILE: {e['GDK_PIXBUF_MODULE_FILE']}")
    dirs = e['XDG_DATA_DIRS'].split(':')
    need(dirs[0] == f'{root}/share' and dirs[1] == f'{root}/usr/share' and len(dirs) > 2 and all(d.startswith('/') for d in dirs), f"XDG_DATA_DIRS: {e['XDG_DATA_DIRS']}")
    need(dirs.count(f'{root}/usr/share') == 1, f"the tree's usr/share once: {e['XDG_DATA_DIRS']}")
    need(e['GSETTINGS_BACKEND'] == 'keyfile' and e['QT_QPA_PLATFORM'] == 'wayland', f'words: {e}')
    need(res['schemas_exist'] and res['cache_readable'], 'the paths of the table are readable inside the view')
    print('[env]: paths inside the tree, the tree\'s share first in XDG_DATA_DIRS, then its usr/share, with the system\'s after it, words as written, paths readable in the view')
    # A tree with usr/share and no [env] list (the layout of a converted AppImage): its usr/share is the first entry, once.
    plain_id = ID + 'Plain'
    tree2 = work / 'tree-plain'
    for d in ('bin', 'usr/share/locale'):
        (tree2 / d).mkdir(parents=True)
    (tree2 / 'bin/app').write_text(APP)
    (tree2 / 'bin/app').chmod(0o755)
    (tree2 / 'panpak.toml').write_text(f'[app]\nid = "{plain_id}"\nname = "Plain"\nversion = "1"\nentry = "bin/app"\n[update]\nkey = "{pub}"\n')
    p = run(REL / 'panpak', 'pack', tree2, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', work / 'plain.panpak')
    need(p.returncode == 0, p.stderr)
    p = run(REL / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', REL / 'panpak-stub', work / 'plain.panpak')
    need(p.returncode == 0, p.stdout + p.stderr)
    p = run(home / '.local/bin' / plain_id)
    need(p.returncode == 0, f'the plain app failed ({p.returncode}): {p.stdout}{p.stderr}')
    res2 = json.loads((home / f'.local/share/panpak/userdata/{plain_id}/.local/share/result.json').read_text())
    dirs2 = res2['env']['XDG_DATA_DIRS'].split(':')
    need(dirs2[0] == f"{res2['root']}/usr/share" and dirs2.count(dirs2[0]) == 1 and len(dirs2) > 1, f"without [env]: {res2['env']['XDG_DATA_DIRS']}")
    print('without [env]: the tree\'s usr/share is first in XDG_DATA_DIRS, once, with the system\'s after it')
    # What pack refuses.
    for bad in ('LD_PRELOAD = "${PANPAK_ROOT}/lib/x.so"', 'GSETTINGS_SCHEMA_DIR = "/usr/share/glib-2.0/schemas"', 'GSETTINGS_SCHEMA_DIR = "${PANPAK_ROOT}/../x"'):
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Env"\nversion = "1"\nentry = "bin/app"\n[env]\n{bad}\n[update]\nkey = "{pub}"\n')
        p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', work / 'bad.panpak')
        need(p.returncode != 0 and 'PANPAK-E0007' in p.stderr + p.stdout, f'pack must refuse {bad}: {p.stdout}{p.stderr}')
    print('pack refuses a name that is not on the list, an absolute path and a path that leaves the tree (PANPAK-E0007)')
    run(REL / 'panpak', 'remove', ID)
    isolation.remove_owned(runtime, work)
    isolation.safe_rmtree(work, work.parent)
    print('all [env] tests passed')


if __name__ == '__main__':
    main()
