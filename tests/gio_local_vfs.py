#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`GIO_USE_VFS=local` in the isolated view for an app that cannot reach GVfs (PANPAK-FORMAT.md §3.1.5), through the real launcher, stub and view.

Usage: python3 tests/gio_local_vfs.py [work-directory]
Build first: `cargo build --release --target x86_64-unknown-linux-musl`. Everything runs in an isolated HOME inside the work directory (tests/isolation.py).
Needs the isolated view (bubblewrap) and python3-gi with the Gio typelib on the host (the view has the host's /usr); prints SKIP and exits 0 without them.

The entry is the host's Python; the app reports what it gets and what GIO does with it:
- an app without the permission `gvfs` gets `GIO_USE_VFS=local`, and GIO's default VFS is the local one (`GLocalVfs`);
- an app with `gvfs = true` does not get the variable;
- an app whose `[launch.env]` sets the name keeps its own value;
- with the variable, local files still work through GIO (write, read, list) and `g_file_trash` puts a file in the trash of the private data folder
  (`files/` and the `.trashinfo` in `info/`); the app with the permission is checked the same way (without a bus here GIO falls back to the local file
  system for it too, so this shows that the trash works with the variable, not a comparison with GVfs).
The answers of the file chooser of the portal with the variable are checked by tests/gtk_filechooser.py (a GTK program outside Panpak, against the answers
that the router gives; it needs Sway and a bus).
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

APP = r'''#!/usr/bin/python3
import json, os
out = {'GIO_USE_VFS': os.environ.get('GIO_USE_VFS')}
data = os.environ['XDG_DATA_HOME']
try:
    import gi
    gi.require_version('Gio', '2.0')
    from gi.repository import Gio, GLib
    out['vfs'] = type(Gio.Vfs.get_default()).__name__
    f = Gio.File.new_for_path(os.path.join(data, 'note.txt'))
    f.replace_contents(b'written through GIO', None, False, Gio.FileCreateFlags.NONE, None)
    out['read'] = f.load_contents(None)[1].decode()
    out['listed'] = sorted(i.get_name() for i in Gio.File.new_for_path(data).enumerate_children('standard::name', Gio.FileQueryInfoFlags.NONE, None))
    t = Gio.File.new_for_path(os.path.join(data, 'to-trash.txt'))
    t.replace_contents(b'old', None, False, Gio.FileCreateFlags.NONE, None)
    try:
        out['trashed'] = t.trash(None)
    except GLib.Error as e:
        out['trashed'] = 'error: ' + e.message
    out['gone'] = not t.query_exists(None)
    trash = os.path.join(data, 'Trash')
    out['in_trash'] = sorted(os.listdir(os.path.join(trash, 'files'))) if os.path.isdir(os.path.join(trash, 'files')) else None
    out['trash_info'] = sorted(os.listdir(os.path.join(trash, 'info'))) if os.path.isdir(os.path.join(trash, 'info')) else None
except (ImportError, ValueError) as e:
    out['no_gio'] = str(e)
open(os.path.join(data, 'result.json'), 'w').write(json.dumps(out))
'''


def need(cond, msg):
    if not cond:
        print('FAIL:', msg)
        sys.exit(1)


def main():
    for b in (REL / 'panpak', REL / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    try:
        import gi
        gi.require_version('Gio', '2.0')
        from gi.repository import Gio  # noqa: F401
    except (ImportError, ValueError) as e:
        isolation.skip(f'python3-gi with Gio is not here ({e})')
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/gio-local-vfs-test'
    isolation.safe_rmtree(work, work.parent)
    home = work / 'home'
    isolation.require_isolated_home(home, work)
    home.mkdir(parents=True)
    runtime = Path(isolation.owned_mkdtemp('giovfs-rt-'))
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': str(runtime), 'PANPAK_NO_BACKGROUND': '1'}

    def run(binary, *args):
        return subprocess.run([str(binary), *map(str, args)], env=env, capture_output=True, text=True, timeout=120)

    p = run(REL / 'panpak', 'doctor')
    if 'isolated view: bubblewrap' not in p.stdout or 'works' not in next((l for l in p.stdout.splitlines() if 'isolated view' in l), ''):
        isolation.skip('the isolated view is not usable here')
    key = work / 'secret.key'
    out = run(REL / 'panpak', 'keygen', '-o', key).stdout
    pub = next(line.split()[-1] for line in out.splitlines() if line.startswith('key:'))
    apps = {
        'plain': '',
        'gvfs': '[permissions]\ngvfs = true\n',
        'own': '[launch.env]\nGIO_USE_VFS = "own-value"\n',
    }
    results = {}
    for name, extra in apps.items():
        app_id = f'org.example.giovfs{name}'
        tree = work / f'tree-{name}'
        (tree / 'bin').mkdir(parents=True)
        (tree / 'bin/app').write_text(APP)
        (tree / 'bin/app').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{app_id}"\nname = "GioVfs {name}"\nversion = "1"\nentry = "bin/app"\n{extra}[update]\nkey = "{pub}"\n')
        pkg = work / f'{name}.panpak'
        p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
        need(p.returncode == 0, p.stderr)
        p = run(REL / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', REL / 'panpak-stub', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        p = run(home / '.local/bin' / app_id)
        need(p.returncode == 0, f'{name}: the app failed ({p.returncode}): {p.stdout}{p.stderr}')
        results[name] = json.loads((home / f'.local/share/panpak/userdata/{app_id}/.local/share/result.json').read_text())
        need('no_gio' not in results[name], f'{name}: Gio is not usable in the view: {results[name]}')
    plain, gvfs, own = results['plain'], results['gvfs'], results['own']
    need(plain['GIO_USE_VFS'] == 'local' and plain['vfs'] == 'GLocalVfs', f'without the permission: {plain}')
    need(gvfs['GIO_USE_VFS'] is None, f'with the permission gvfs the variable is not set: {gvfs}')
    need(own['GIO_USE_VFS'] == 'own-value', f'the value of [launch.env] is kept: {own}')
    print('GIO_USE_VFS: local without the permission (GLocalVfs), absent with gvfs = true, the value of [launch.env] kept')
    for name in ('plain', 'gvfs'):
        r = results[name]
        need(r['read'] == 'written through GIO' and 'note.txt' in r['listed'], f'{name}: local files through GIO: {r}')
        need(r['trashed'] is True and r['gone'] and r['in_trash'] == ['to-trash.txt'] and r['trash_info'] == ['to-trash.txt.trashinfo'], f'{name}: g_file_trash: {r}')
    print('with the variable: local files written, read and listed through GIO, and g_file_trash puts the file in the trash of the private data folder')
    for name in apps:
        run(REL / 'panpak', 'remove', f'org.example.giovfs{name}')
    isolation.remove_owned(runtime, work)
    isolation.safe_rmtree(work, work.parent)
    print('all GIO_USE_VFS tests passed')


if __name__ == '__main__':
    main()
