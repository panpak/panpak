#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The environment of the start script of a converted app, recorded once and used at the next starts (PANPAK-FORMAT.md §7.5).

The AppImage of the test has an `AppRun` that counts its runs in a file, sets LD_PRELOAD, LD_LIBRARY_PATH, PATH, GIO_MODULE_DIR, APPDIR, OWD and one
variable of its own, and ends with `exec <tree>/usr/bin/env` (a copy of the host's `env`, which prints its environment); with `--other` it runs
`usr/bin/printenv` instead. A second app has an AppRun that runs a program of its tree twice, and a third one sets a path outside the tree.

Checked:
- the first start runs the script once, in the probe, and starts the program with the recorded environment;
- the second start does not run the script;
- the program gets the library path of the runtime (never the script's `LD_*`), `GIO_MODULE_DIR` and `PATH` from the script, `APPDIR` = the root of the
  tree, no `OWD`;
- a start with an option runs the script (and its other program);
- the two refused apps start the normal way, and doctor says it in a plain line and the reason with --details.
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

VIEW = subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'], capture_output=True).returncode == 0

APPRUN = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
echo run >> "$XDG_DATA_HOME/apprun-ran"
export LD_PRELOAD="$HERE/usr/lib/libnone.so"
export LD_LIBRARY_PATH="$HERE/wrong"
export PATH="$HERE/usr/bin:$PATH"
export GIO_MODULE_DIR="$HERE/usr/lib/gio/modules"
export MYAPP_WORD=hello
export APPDIR="$HERE"
export OWD="$PWD"
if [ "$1" = "--other" ]; then
  shift
  export VIA=other
  exec "$HERE/usr/bin/printenv"
fi
exec "$HERE/usr/bin/env" "$@"
'''
TWICE = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
"$HERE/usr/bin/env" > /dev/null
exec "$HERE/usr/bin/env" "$@"
'''
OUTSIDE = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
export GIO_MODULE_DIR=/usr/lib/gio/modules
exec "$HERE/usr/bin/env" "$@"
'''


def disk_dir():
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def run(args, env, ok=True, **kw):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL, **kw)
    if ok:
        assert p.returncode == 0, f'{args}:\n{p.stdout}{p.stderr}'
    return p


def envmap(text):
    return dict(l.split('=', 1) for l in text.splitlines() if '=' in l)


def make_app(tmp, env, key, name, apprun):
    src = tmp / f'src-{name}'
    (src / 'usr/bin').mkdir(parents=True)
    for prog in ('env', 'printenv'):
        shutil.copyfile(Path(shutil.which(prog)).resolve(), src / 'usr/bin' / prog)
        (src / 'usr/bin' / prog).chmod(0o755)
    (src / 'usr/lib/gio/modules').mkdir(parents=True)
    (src / 'AppRun').write_text(apprun)
    (src / 'AppRun').chmod(0o755)
    (src / f'{name}.desktop').write_text(f'[Desktop Entry]\nType=Application\nName={name}\nExec=AppRun\nIcon={name}\n')
    image = tmp / f'{name}.squashfs'
    run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], os.environ)
    pkg = tmp / f'{name}.panpak'
    app_id = f'org.example.envrec{name}'
    run([BIN / 'panpak', 'convert', image, '--id', app_id, '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry', 'AppRun', '-o', pkg], env)
    run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
    return app_id


def main():
    if not VIEW:
        isolation.skip('no usable bubblewrap: the probe runs only in the isolated view')
    with tempfile.TemporaryDirectory(prefix='panpak-env-record-', dir=disk_dir()) as tmp:
        runtime = isolation.owned_mkdtemp('envrec-rt-')
        try:
            check(Path(tmp), runtime)
        finally:
            subprocess.run(['chmod', '-R', 'u+w', tmp], check=False)
            isolation.remove_owned(runtime, tmp)


def check(tmp, runtime):
    home = tmp / 'home'
    home.mkdir()
    isolation.require_isolated_home(home, tmp)
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': runtime, 'PANPAK_TEST_REAL_HOME': str(home), 'LC_ALL': 'C', 'PANPAK_NO_BACKGROUND': '1'}
    key = tmp / 'secret.key'
    run([BIN / 'panpak', 'keygen', '-o', key], env)
    app = make_app(tmp, env, key, 'main', APPRUN)
    store = home / '.local/share/panpak'
    tree = next(t for t in (store / 'trees').iterdir() if t.is_dir())
    ran = store / 'userdata' / app / '.local/share/apprun-ran'
    launcher = home / '.local/bin' / app

    # First start: the probe runs the script once, then the program starts with the recorded environment.
    p = run([launcher], env)
    seen = envmap(p.stdout)
    assert ran.read_text().count('run') == 1, f'the script ran {ran.read_text().count("run")} times at the first start:\n{p.stderr}'
    records = list((store / 'captured').glob('*.toml'))
    assert len(records) == 1 and 'accepted' in records[0].read_text(), records
    assert seen.get('MYAPP_WORD') == 'hello' and seen.get('GIO_MODULE_DIR') == f'{tree}/usr/lib/gio/modules', seen
    # The opener of the view comes first (it must win over a `xdg-open` of the tree), then the entry the script put in front, then the PATH of the start.
    path = seen.get('PATH', '').split(':')
    assert path[0].endswith('/panpak/bin') and path[1] == f'{tree}/usr/bin', seen.get('PATH')
    assert seen.get('APPDIR') == str(tree), seen.get('APPDIR')
    assert 'OWD' not in seen and 'LD_PRELOAD' not in seen, seen
    assert '.panpak-lib-' in seen.get('LD_LIBRARY_PATH', '') and 'wrong' not in seen.get('LD_LIBRARY_PATH', ''), seen.get('LD_LIBRARY_PATH')
    print('  first start: the script ran once (the probe); the program got its environment without LD_*, OWD; APPDIR is the tree')

    # Second start: the script does not run, the environment is the same.
    p = run([launcher], env)
    assert ran.read_text().count('run') == 1, 'the script ran again at the second start'
    second = envmap(p.stdout)
    for k in ('MYAPP_WORD', 'GIO_MODULE_DIR', 'PATH', 'APPDIR', 'LD_LIBRARY_PATH'):
        assert second.get(k) == seen.get(k), (k, second.get(k), seen.get(k))
    print('  second start: the script did not run; the same environment')

    # A start with an option goes through the script, which chooses its other program.
    p = run([launcher, '--other'], env)
    assert ran.read_text().count('run') == 2 and envmap(p.stdout).get('VIA') == 'other', p.stdout
    print('  a start with an option: the script ran and chose its other program')
    out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
    assert 'Fast start is not available' not in out, 'doctor says no fast start for an app that has one'

    # Two apps whose script cannot be recorded: they start the normal way, and doctor says so.
    for name, script, reason in (('twice', TWICE, '2 programs'), ('outside', OUTSIDE, 'GIO_MODULE_DIR')):
        app2 = make_app(tmp, env, key, name, script)
        p = run([home / '.local/bin' / app2], env)
        assert 'MYAPP_WORD' not in p.stdout and 'PATH=' in p.stdout, p.stdout
        assert 'was not recorded' in p.stderr and reason in p.stderr, p.stderr
        p = run([home / '.local/bin' / app2], env)
        assert 'was not recorded' not in p.stderr, 'the probe ran again: a refusal is kept for the version'
        out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
        line = next((l for l in out.splitlines() if f'envrec{name}' in l or name in l and 'Fast start' in l), '')
        assert 'Fast start is not available for this app: it starts the normal way.' in out, out
        details = run([BIN / 'panpak', 'doctor', '--details'], env, ok=False).stdout
        assert reason in details, details
        print(f'  {name}: not recorded ({reason}), starts the normal way, the probe is not repeated, doctor says it {line!r}')
    # The record goes with its version: after the app is removed, gc takes it out of the store.
    record = records[0]
    run([BIN / 'panpak', 'remove', '--purge-data', '--yes', app], env)
    run([BIN / 'panpak', 'gc'], env)
    assert not record.exists(), f'gc left {record}'
    print('  gc: the record of a removed version is gone')
    print('env record PASS')


if __name__ == '__main__':
    main()
