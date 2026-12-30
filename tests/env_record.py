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
- the two refused apps start the normal way, and doctor says it in a plain line and the reason with --details;
- an app whose script sets LD_LIBRARY_PATH to a folder with its own copy of a library (the farm links the other copy, so that copy is found only through the
  script's path): the record is refused before it is used, the app starts through its script and gets the script's copy, doctor --details names the
  library;
- faults of the machine (here the time limit of the probe, made short for the test) are not kept as a refusal: the next start probes again, after 3 in a
  row no probe is made and doctor says it, and doctor --fix forgets the faults and a refusal;
- `x11 = "fallback"` in a session of Wayland that has a DISPLAY too: the script does not see it, in the probe either; a session without Wayland has a record of its own;
- inspect says it in the language of the person (the Italian catalog).
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

import isolation
import appimage_head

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
# what the hook of linuxdeploy-plugin-qt does in the AppRun of a Qt AppImage, and a value of its own for GIO: both are names the runtime sets
export QT_QPA_PLATFORMTHEME=gtk2
export GIO_USE_VFS=gvfs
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
NEEDS = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
echo run >> "$XDG_DATA_HOME/apprun-ran"
export LD_LIBRARY_PATH="$HERE/usr/lib/real"
exec "$HERE/usr/bin/needer" "$@"
'''
SLOW = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
if [ -n "$PANPAK_ENV_RECORD_FD" ]; then sleep 30; fi
exec "$HERE/usr/bin/env" "$@"
'''
DISPLAYS = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
echo run >> "$XDG_DATA_HOME/apprun-ran"
if [ -n "$DISPLAY" ]; then export CHOSEN=x11; else export CHOSEN=wayland; fi
exec "$HERE/usr/bin/env" "$@"
'''
NEED_C = 'int need(void) { return %d; }\n'
NEEDER_C = '#include <stdio.h>\nint need(void);\nint main(void) { printf("need=%d\\n", need()); return 0; }\n'
OUTSIDE = r'''#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
export GIO_MODULE_DIR=/usr/lib/gio/modules
exec "$HERE/usr/bin/env" "$@"
'''


def disk_dir():
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def po_text(msgid):
    """The translation of `msgid` in po/it.po (one-line entries)."""
    lines = (ROOT / 'po' / 'it.po').read_text().splitlines()
    i = lines.index('msgid ' + json.dumps(msgid, ensure_ascii=False))
    return json.loads(lines[i + 1].removeprefix('msgstr '))


def run(args, env, ok=True, **kw):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL, **kw)
    if ok:
        assert p.returncode == 0, f'{args}:\n{p.stdout}{p.stderr}'
    return p


def envmap(text):
    return dict(l.split('=', 1) for l in text.splitlines() if '=' in l)


def add_needer(src, tmp):
    """`usr/bin/needer` prints what `need()` of libneed.so.1 returns. Two copies of the library: `usr/lib/libneed.so.1` (1), which the farm links (a file of a
    folder comes before the files of its subfolders), and `usr/lib/real/libneed.so.1` (42), which only the LD_LIBRARY_PATH of the script gives."""
    for rel, value in (('usr/lib', 1), ('usr/lib/real', 42)):
        (src / rel).mkdir(parents=True, exist_ok=True)
        c = tmp / f'need{value}.c'
        c.write_text(NEED_C % value)
        run(['gcc', '-shared', '-fPIC', '-Wl,-soname,libneed.so.1', '-o', src / rel / 'libneed.so.1', c], os.environ)
    c = tmp / 'needer.c'
    c.write_text(NEEDER_C)
    run(['gcc', '-o', src / 'usr/bin/needer', c, '-L', src / 'usr/lib', '-l:libneed.so.1'], os.environ)


def make_app(tmp, env, key, name, apprun, extra=None, options=()):
    src = tmp / f'src-{name}'
    (src / 'usr/bin').mkdir(parents=True)
    if extra:
        extra(src, tmp)
    for prog in ('env', 'printenv'):
        shutil.copyfile(Path(shutil.which(prog)).resolve(), src / 'usr/bin' / prog)
        (src / 'usr/bin' / prog).chmod(0o755)
    (src / 'usr/lib/gio/modules').mkdir(parents=True)
    (src / 'AppRun').write_text(apprun)
    (src / 'AppRun').chmod(0o755)
    (src / f'{name}.desktop').write_text(f'[Desktop Entry]\nType=Application\nName={name}\nExec=AppRun\nIcon={name}\n')
    image = tmp / f'{name}.squashfs'
    run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], os.environ)
    appimage_head.wrap(image)
    pkg = tmp / f'{name}.panpak'
    app_id = f'org.example.envrec{name}'
    run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', app_id, '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry', 'AppRun', *options, '-o', pkg], env)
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
    real_tree = next(t for t in (store / 'trees').iterdir() if t.is_dir())
    # The store is in the home: the view shows the tree below `/panpak/home` (PANPAK-FORMAT.md §9.2), and the script and the record name it so.
    tree = Path('/panpak/home') / real_tree.resolve().relative_to(home.resolve())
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
    # The names the runtime sets are never taken from the script: not the theme of the Qt hook, not GIO's VFS (the view gives this app `local`, it has no gvfs).
    text = records[0].read_text()
    assert 'QT_QPA_PLATFORMTHEME' not in text and 'GIO_USE_VFS' not in text, text
    assert seen.get('QT_QPA_PLATFORMTHEME') != 'gtk2' and seen.get('GIO_USE_VFS') == 'local', (seen.get('QT_QPA_PLATFORMTHEME'), seen.get('GIO_USE_VFS'))
    print('  first start: the script ran once (the probe); the program got its environment without LD_*, OWD; APPDIR is the tree; the names the runtime sets kept its values')

    # Second start: the script does not run, the environment is the same.
    p = run([launcher], env)
    assert ran.read_text().count('run') == 1, 'the script ran again at the second start'
    second = envmap(p.stdout)
    for k in ('MYAPP_WORD', 'GIO_MODULE_DIR', 'PATH', 'APPDIR', 'LD_LIBRARY_PATH'):
        assert second.get(k) == seen.get(k), (k, second.get(k), seen.get(k))
    print('  second start: no run of the script; the same environment')

    # A start with an option goes through the script, which chooses its other program.
    p = run([launcher, '--other'], env)
    assert ran.read_text().count('run') == 2 and envmap(p.stdout).get('VIA') == 'other', p.stdout
    print('  a start with an option: the script ran and chose its other program')
    out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
    assert 'Fast start is not available' not in out, 'doctor says no fast start for an app that has one'

    # A script that sets one value with a path outside the tree: only that variable is left out, the rest of the record is taken, and every start
    # says what was left out (PANPAK-FORMAT.md §7.5).
    app2 = make_app(tmp, env, key, 'outside', OUTSIDE)
    for n in (1, 2):
        p = run([home / '.local/bin' / app2], env)
        assert 'was not recorded' not in p.stderr, p.stderr
        assert 'the start script set GIO_MODULE_DIR with a path outside the tree (/usr/lib/gio/modules); not taken' in p.stderr, (n, p.stderr)
        assert envmap(p.stdout).get('GIO_MODULE_DIR') != '/usr/lib/gio/modules', p.stdout
    out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
    assert not any('outside' in l and 'Fast start' in l for l in out.splitlines()), out
    print('  outside: the variable with a path outside the tree is left out, the rest is recorded, each start says it')
    # An app whose script cannot be recorded: it starts the normal way, and doctor says so.
    for name, script, reason in (('twice', TWICE, '2 programs'),):
        app2 = make_app(tmp, env, key, name, script)
        p = run([home / '.local/bin' / app2], env)
        assert 'MYAPP_WORD' not in p.stdout and 'PATH=' in p.stdout, p.stdout
        assert 'was not recorded' in p.stderr and reason in p.stderr, p.stderr
        p = run([home / '.local/bin' / app2], env)
        assert 'was not recorded' not in p.stderr, 'the probe ran again: a refusal is kept for the version'
        out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
        line = next((l for l in out.splitlines() if name in l and 'Fast start' in l), '')
        assert 'Fast start is not available for this app: it starts the normal way.' in out, out
        details = run([BIN / 'panpak', 'doctor', '--details'], env, ok=False).stdout
        assert reason in details, details
        print(f'  {name}: not recorded ({reason}), starts the normal way, the probe is not repeated, doctor says it {line!r}')
    # A script that sets LD_LIBRARY_PATH to its own copy of a library: the record would give the program the farm's copy, so it is refused before it is used.
    needs = make_app(tmp, env, key, 'needs', NEEDS, add_needer)
    needs_ran = store / 'userdata' / needs / '.local/share/apprun-ran'
    p = run([home / '.local/bin' / needs], env)
    assert 'need=42' in p.stdout, f'the first start did not get the copy of the script:\n{p.stdout}{p.stderr}'
    assert 'was not recorded' in p.stderr and 'libneed.so.1' in p.stderr and 'LD_LIBRARY_PATH' in p.stderr, p.stderr
    why = next(l for l in p.stderr.splitlines() if 'was not recorded' in l)
    p = run([home / '.local/bin' / needs], env)
    assert 'need=42' in p.stdout and 'was not recorded' not in p.stderr, p.stdout + p.stderr
    assert needs_ran.read_text().count('run') == 3, f'the script ran {needs_ran.read_text().count("run")} times (the probe and two starts through it)'
    details = run([BIN / 'panpak', 'doctor', '--details'], env, ok=False).stdout
    assert 'libneed.so.1' in details and 'LD_LIBRARY_PATH = ' in details and '/usr/lib/real' in details, details
    print(f'  needs: a copy of a library that only the LD_LIBRARY_PATH of the script gives refuses the record; the app starts through its script with that copy ({why})')

    # Faults of the machine: the probe runs out of time (made short here). Not kept as a refusal: the next start probes again, up to 3 in a row.
    slow = make_app(tmp, env, key, 'slow', SLOW)
    fast_env = dict(env, PANPAK_TEST_PROBE_TIMEOUT_MS='800')
    for n in (1, 2, 3):
        p = run([home / '.local/bin' / slow], fast_env)
        assert f'failed ({n} of 3 in a row)' in p.stderr and 'did not reach its program' in p.stderr, p.stderr
        assert 'PATH=' in p.stdout, 'the app did not start the normal way after a fault'
    out = run([BIN / 'panpak', 'doctor'], env, ok=False).stdout
    assert any('slow' in l and 'Fast start is not available' in l for l in out.splitlines()), out
    p = run([home / '.local/bin' / slow], fast_env)
    assert 'probe of the start script failed' not in p.stderr and 'PATH=' in p.stdout, 'a fourth probe was made: ' + p.stderr
    details = run([BIN / 'panpak', 'doctor', '--details'], env, ok=False).stdout
    assert 'failed 3 times in a row' in details, details
    # inspect, in the language of the person.
    it = run([BIN / 'panpak', 'inspect', slow], dict(env, LC_ALL='it_IT.UTF-8', LANGUAGE='it')).stdout
    want = po_text('start: {why}').replace('{why}', po_text('Fast start is not available for this app: it starts the normal way.'))
    assert want in it and 'start:' not in it, (want, it)
    # doctor --fix forgets the faults and the refusals: the next starts probe again.
    # First with the folder of the records read-only: the file cannot be removed, doctor says it (in Italian) and keeps it.
    it_env = dict(env, LC_ALL='it_IT.UTF-8', LANGUAGE='it')
    captured = store / 'captured'
    mode = captured.stat().st_mode & 0o7777
    captured.chmod(0o500)
    try:
        kept = run([BIN / 'panpak', 'doctor', '--fix'], it_env, ok=False).stdout
    finally:
        captured.chmod(mode)
    head = po_text('{name}: the record of the start script ({path}) could not be removed: {why}').split('{path}')[0].replace('{name}', 'slow')
    assert head in kept and 'could not be removed' not in kept, (head, kept)
    fixed = run([BIN / 'panpak', 'doctor', '--fix'], it_env, ok=False).stdout
    want = po_text('{name}: the record of the start script is forgotten; the next start tries again').replace('{name}', 'slow')
    assert want in fixed and 'forgotten' not in fixed, (want, fixed)
    p = run([home / '.local/bin' / slow], fast_env)
    assert 'failed (1 of 3 in a row)' in p.stderr, p.stderr
    p = run([home / '.local/bin' / needs], env)
    assert 'was not recorded' in p.stderr, 'the refusal was not forgotten by doctor --fix: ' + p.stderr
    print('  slow: faults of the machine are counted, not kept as a refusal; 3 in a row stop the probes; doctor says it (inspect in Italian); --fix forgets, and says it in Italian, also when it cannot')

    permissions = tmp / 'fallback.toml'
    permissions.write_text('[permissions]\nx11 = "fallback"\n')
    app4 = make_app(tmp, env, key, 'displays', DISPLAYS, options=('--permissions', permissions))
    ran4 = store / 'userdata' / app4 / '.local/share/apprun-ran'
    with socket.socket(socket.AF_UNIX) as wayland:
        wayland.bind(str(Path(runtime) / 'wayland-7'))
        wayland.listen()
        for name, chosen, runs in (('wayland-7', 'wayland', 1), ('wayland-7', 'wayland', 1), ('wayland-gone', 'x11', 2), ('wayland-gone', 'x11', 2), ('wayland-7', 'wayland', 3)):
            p = run([home / '.local/bin' / app4], dict(env, DISPLAY=':97', WAYLAND_DISPLAY=name))
            seen = envmap(p.stdout)
            assert seen.get('CHOSEN') == chosen and ('DISPLAY' in seen) == (chosen == 'x11'), (name, seen, p.stderr)
            assert ran4.read_text().count('run') <= runs, (name, ran4.read_text(), p.stderr)
    print('  displays: with x11 = "fallback" the script and the app see the same display, recorded or not')

    # The record goes with its version: after the app is removed, gc takes it out of the store.
    record = records[0]
    run([BIN / 'panpak', 'remove', '--purge-data', '--yes', app], env)
    run([BIN / 'panpak', 'gc'], env)
    assert not record.exists(), f'gc left {record}'
    print('  gc: the record of a removed version is gone')
    print('env record PASS')


if __name__ == '__main__':
    main()
