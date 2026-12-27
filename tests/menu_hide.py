#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak hide` and `panpak show`, and the menu entry that the portals need (docs/DESKTOP-INTEGRATION.md, section 3).

Usage: python3 tests/menu_hide.py        (build the release binaries and the debug `panpak` for musl first)
Everything happens in a scratch HOME.

  1. a new install has an entry that the portals accept and a launcher; `doctor` has nothing to say about them;
  2. `hide` takes the app out of the menu in the state of Panpak (the file `menu-hidden`) and in the entry (`NoDisplay=true`, never `Hidden=true`); `list`,
     `list --json` and `inspect` say so; an update (a newer version installed over it) keeps the choice; `show` puts it back;
  3. an entry that a menu editor deleted, or hid with `Hidden=true`, and a missing launcher: `doctor` says so with the two ways and fails; `doctor --fix` puts
     them back; `hide` is the other way and keeps `NoDisplay=true`;
  4. an entry that Panpak did not write is not replaced by `doctor --fix`;
  5. the start tells the person once: the mark `identity-told` is made at the first start that finds the problem, stays while it lasts, and goes when the entry
     is right again;
  6. the question (a fake `zenity`, which the debug build with the feature test-fake-programs runs, with three extra buttons and no OK; "Not now" is the first and writes nothing): "Yes" hides the app from the menu, the second puts the
     entry back; a closed window, a tool that fails, no display and a display whose socket is gone write nothing; `inspect` and `doctor` still say what is wrong; nothing
     is asked when the entry is right, when there is no graphical session and no session bus, or when only the launcher is missing.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/x86_64-unknown-linux-musl/release'
DEBUG = ROOT / 'target/x86_64-unknown-linux-musl/debug'
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
fake_programs.require(DEBUG)
import isolation  # noqa: E402

ID = 'org.example.menuhide'

FAKE_ZENITY = r'''#!/bin/sh
printf "%s\n" "$*" >> "$PANPAK_FAKE_LOG"
leave=""; first=""; second=""; n=0
while [ $# -gt 0 ]; do
  case "$1" in --extra-button=*) n=$((n+1)); if [ $n = 1 ]; then leave="${1#--extra-button=}"; elif [ $n = 2 ]; then first="${1#--extra-button=}"; else second="${1#--extra-button=}"; fi;; esac
  shift
done
case "$PANPAK_FAKE_PRESS" in
  leave) printf "%s\n" "$leave"; exit 1;;
  first) printf "%s\n" "$first"; exit 1;;
  second) printf "%s\n" "$second"; exit 1;;
  fail) exit 255;;
  *) exit 1;;
esac
'''


def need(cond, msg):
    if not cond:
        sys.exit('FAIL: ' + msg)


def main():
    need((BIN / 'panpak').exists() and (DEBUG / 'panpak').exists(), 'build the release binaries and the debug `panpak` first (see the top of this file)')
    with tempfile.TemporaryDirectory(prefix='panpak-menu-hide-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('menuhide-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'), XDG_RUNTIME_DIR=str(runtime), LC_ALL='C')
        for k in ('WAYLAND_DISPLAY', 'DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'XDG_CURRENT_DESKTOP'):
            env.pop(k, None)

        def run(*args, ok=True, binary=BIN, extra=None):
            p = subprocess.run([str(binary / 'panpak'), *map(str, args)], env=dict(env, **(extra or {})), capture_output=True, text=True, timeout=120)
            need((p.returncode == 0) == ok, f'{args} returned {p.returncode}: {p.stdout}{p.stderr}')
            return p

        key = tmp / 'secret.key'
        pub = next(l.split()[-1] for l in run('keygen', '-o', key).stdout.splitlines() if l.startswith('key:'))

        def pack(version):
            tree = tmp / f'tree-{version}'
            (tree / 'bin').mkdir(parents=True)
            (tree / 'bin/app').write_text('#!/bin/sh\necho "version ' + version + '"\n')
            (tree / 'bin/app').chmod(0o755)
            (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Menu Hide"\nversion = "{version}"\nentry = "bin/app"\n[release]\nrevision = {version}\n[update]\nkey = "{pub}"\n')
            out = tmp / f'{version}.panpak'
            run('pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', out)
            return out

        v1, v2 = pack('1'), pack('2')
        entry = tmp / f'data/applications/panpak.{ID}.desktop'
        launcher = tmp / '.local/bin' / ID
        appdir = tmp / 'data/panpak/apps' / ID
        told = appdir / 'identity-told'
        hidden_state = appdir / 'menu-hidden'

        def entry_text():
            return entry.read_text()

        def need_doctor(ok):
            p = subprocess.run([str(BIN / 'panpak'), 'doctor'], env=env, capture_output=True, text=True, timeout=120)
            mine = [l for l in p.stdout.splitlines() if 'Menu Hide' in l and l.startswith('KO')]
            need(bool(mine) == (not ok), f'doctor: expected {"no KO line" if ok else "a KO line"} for the app: {p.stdout}')
            return mine

        # 1. a new install
        run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', v1)
        need(entry.is_file() and 'NoDisplay' not in entry_text() and 'Hidden' not in entry_text(), f'a new entry is plain: {entry_text()}')
        need(launcher.is_file() and os.access(launcher, os.X_OK), 'the launcher is there')
        need_doctor(True)
        need(not told.exists(), 'no mark for an app that has its entry')

        # 2. hide and show
        run('hide', ID)
        text = entry_text()
        need('\nNoDisplay=true\n' in text and 'Hidden' not in text, f'hide writes NoDisplay=true: {text}')
        need(hidden_state.is_file(), 'the choice is in the state of Panpak')
        need('hidden from the menu' in run('list').stdout, f'list says it: {run("list").stdout}')
        need(json.loads(run('list', '--json').stdout)['data']['apps'][0]['menu_hidden'] is True, 'list --json says it')
        need('hidden from the menu' in run('inspect', ID).stdout and json.loads(run('inspect', '--json', ID).stdout)['data']['menu_hidden'] is True, 'inspect says it')
        need('out of the menu by your choice' in run('doctor').stdout, 'doctor notes the choice')
        run('hide', ID)       # again: nothing changes
        need(entry_text() == text, 'hide twice is the same')
        run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', v2)
        need('\nNoDisplay=true\n' in entry_text(), f'an update keeps the choice: {entry_text()}')
        run('show', ID)
        need('NoDisplay' not in entry_text() and not hidden_state.exists(), f'show puts it back: {entry_text()}')
        need(json.loads(run('list', '--json').stdout)['data']['apps'][0]['menu_hidden'] is False, 'list --json says it is shown')
        run('show', ID)       # again: nothing changes
        run('hide', 'org.example.nothere', ok=False)
        run('show', ID, 'extra', ok=False)

        # 3. a menu editor deletes the entry; the launcher goes
        entry.unlink()
        mine = need_doctor(False)
        need('is no longer in the menu' in mine[0] and 'panpak doctor --fix' in mine[0] and f'panpak hide {ID}' in mine[0], f'doctor says what and the two ways: {mine}')
        run('doctor', '--fix')
        need(entry.is_file() and 'NoDisplay' not in entry_text(), 'doctor --fix writes the entry again')
        need_doctor(True)
        entry.write_text(entry_text().replace('Terminal=false\n', 'Terminal=false\nHidden=true\n'))
        mine = need_doctor(False)
        need('was hidden by a menu editor' in mine[0], f'doctor knows Hidden=true: {mine}')
        run('hide', ID)       # the other way: out of the menu, identity kept
        need('NoDisplay=true' in entry_text() and 'Hidden' not in entry_text(), f'hide takes Hidden=true away and keeps the app out of the menu: {entry_text()}')
        need_doctor(True)
        run('show', ID)
        launcher.unlink()
        mine = need_doctor(False)
        need('The launcher of Menu Hide is missing' in mine[0], f'doctor knows the missing launcher: {mine}')
        run('doctor', '--fix')
        need(launcher.is_file() and os.access(launcher, os.X_OK), 'doctor --fix writes the launcher again')
        need_doctor(True)

        # 4. an entry that Panpak did not write is left alone
        entry.write_text('[Desktop Entry]\nType=Application\nName=Mine\nExec=/bin/true\nHidden=true\n')
        mine_text = entry_text()
        p = run('doctor', '--fix', ok=False)
        need(entry_text() == mine_text, 'an entry that Panpak did not write is not replaced')
        need('KO' in p.stdout and 'could not be written again' in p.stdout, f'doctor says it could not: {p.stdout}')
        entry.unlink()
        run('doctor', '--fix')
        need_doctor(True)

        # 5. the mark of the start (the stub runs the installed app; with no display and no session bus in the environment nothing is asked and nothing is written)
        def start():
            p = subprocess.run([str(BIN / 'panpak-stub'), 'run', str(appdir / 'current')], env=env, capture_output=True, text=True, timeout=120)
            need('version 2' in p.stdout, f'the app started: {p.stdout}{p.stderr}')
        start()
        need(not told.exists(), 'a start with the entry right makes no mark')
        plain_entry = entry_text()
        entry.unlink()
        start()
        need(told.is_file(), 'the first start without the entry makes the mark (and asks once)')
        before = told.stat().st_mtime_ns
        start()
        need(told.stat().st_mtime_ns == before, 'the second start does not ask again')
        run('doctor', '--fix')
        need(not told.exists(), 'doctor --fix clears the mark')
        entry.unlink()
        start()
        need(told.is_file(), 'a new break makes the mark again')
        entry.write_text(plain_entry)      # put right by hand (not by Panpak): the stub takes the mark away at the next start
        start()
        need(not told.exists(), 'the mark goes when the entry is right again')

        # a launcher that is not Panpak's stays as it is; an entry under the old name is replaced
        mine = launcher.read_text()
        launcher.write_text('#!/bin/sh\n# my own wrapper\nexec true\n')
        entry.unlink()
        legacy = tmp / f'data/applications/{ID}.desktop'
        legacy.write_text(f'[Desktop Entry]\nType=Application\nExec={launcher} %U\n')
        run('doctor', '--fix')
        need('my own wrapper' in launcher.read_text() and entry.is_file(), 'a launcher that Panpak did not write is left as it is and the entry is written')
        need(not legacy.exists(), 'the entry under the old name is replaced')
        launcher.write_text(mine)

        # 6. the question, with a fake window tool (a build for the tests looks for the tools in PANPAK_TEST_TOOLS_DIR). The fake zenity is called as the real one is: three
        # `--extra-button` labels, "Not now" first (Enter presses it), and no OK; it prints the label of the button that PANPAK_FAKE_PRESS names ("first", "second") and nothing for a closed window.
        tools = tmp / 'tools'
        fake_programs.folder(tools)
        zen = tools / 'zenity'
        zen.write_text(FAKE_ZENITY)
        zen.chmod(0o755)
        log = tmp / 'zenity.log'
        # A Wayland socket that is really there (a window tool is used only with a display that can be reached).
        import socket
        wsock = socket.socket(socket.AF_UNIX)
        wsock.bind(str(runtime / 'wayland-fake'))
        asked = lambda press, **more: run('identity-lost', ID, binary=DEBUG, extra=dict({'WAYLAND_DISPLAY': 'wayland-fake', 'PANPAK_TEST_TOOLS_DIR': str(tools), 'PANPAK_FAKE_LOG': str(log), 'PANPAK_FAKE_PRESS': press}, **more))
        asked('first')
        need(not log.exists(), 'nothing is asked while the entry is right')
        entry.unlink()
        asked('first')       # "Yes, keep it hidden"
        text = log.read_text()
        need('Menu Hide' in text and text.count('--extra-button') == 3 and text.index('--extra-button=Not now') < text.index('--extra-button=Yes, keep it hidden') and 'Yes, keep it hidden' in text and 'No, put it back in the menu' in text and '--switch' in text, f'the question has the name and the two buttons and no OK and Cancel: {text}')
        need('NoDisplay=true' in entry_text() and hidden_state.is_file(), 'the first button writes the entry out of the menu')
        run('show', ID)
        entry.unlink()
        asked('second')       # "No, put it back in the menu"
        need(entry.is_file() and 'NoDisplay' not in entry_text() and not hidden_state.exists(), 'the second button writes the plain entry')
        # Nothing is written without a pressed button: a closed window, a tool that fails, no display and no bus, a display whose socket is gone.
        entry.unlink()
        for how, press in [('closed window', 'none'), ('"Not now"', 'leave'), ('tool that fails', 'fail')]:
            asked(press)
            need(not entry.exists() and not hidden_state.exists(), f'{how}: nothing is written')
        log.unlink()
        asked('second', WAYLAND_DISPLAY='', DBUS_SESSION_BUS_ADDRESS='unix:path=' + str(tmp / 'no-bus'))
        need(not entry.exists() and not log.exists(), 'without a display the window tool is not called and nothing is written')
        asked('second', WAYLAND_DISPLAY='wayland-gone', DBUS_SESSION_BUS_ADDRESS='unix:path=' + str(tmp / 'no-bus'))
        need(not entry.exists() and not log.exists(), 'a display whose socket is not there: the window tool is not called, nothing is written')
        # inspect and doctor still say it, with the two ways
        p = run('inspect', ID)
        need('is no longer in the menu' in p.stdout and 'panpak doctor --fix' in p.stdout and f'panpak hide {ID}' in p.stdout, f'inspect says what is wrong and the two ways: {p.stdout}')
        need(json.loads(run('inspect', '--json', ID).stdout)['data']['identity_problem'] == 'entry_missing', 'inspect --json names the problem')
        need_doctor(False)
        # Only the launcher is missing: no question (doctor says it, --fix writes it)
        run('doctor', '--fix')
        launcher.unlink()
        told.unlink(missing_ok=True)
        start()
        need(not told.exists(), 'a missing launcher alone makes no mark and asks nothing')
        log.unlink(missing_ok=True)
        asked('first')
        need(not log.exists(), 'the question is not asked for a missing launcher alone')
        mine = need_doctor(False)
        need('The launcher of Menu Hide is missing' in mine[0], f'doctor says it: {mine}')
        run('doctor', '--fix')
        print('all menu hide tests passed')


if __name__ == '__main__':
    main()
