#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A copy of Panpak without its `panpak-sandbox-helper` (PANPAK-FORMAT.md section 9.10).

Usage: python3 tests/whole_copy.py        (build the debug programs with the feature test-fake-programs first, tests/fake_programs.py)
Everything happens in a scratch HOME, with a fake `zenity`.

  1. the question before the start of an app with its own sandbox: from a copy that is not whole it says that the installation of Panpak is incomplete, with "Cancel" and "Start
     without protection", never "Allow"; only the second button starts the app (status 3), a closed window and no window do not (4); from a whole copy "Allow" is there;
  2. the same Panpak installed again puts the missing program back, with the command of `build.sh` and with `install-runtime`, and does not write the rest again; a Panpak that does not have
     the program either changes nothing;
  3. `doctor` says it too, with the name of the missing file, where the system restricts user namespaces, and nothing of the kind once it is whole.
"""
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import fake_programs  # noqa: E402
BIN = fake_programs.require(fake_programs.DEBUG)
import isolation  # noqa: E402

ID = 'org.example.wholecopy'
FILE = 'panpak-sandbox-helper'
# It writes its arguments, one on each line, and prints the label of the extra button number PANPAK_FAKE_PRESS (nothing for a closed window).
ZENITY = r'''#!/bin/sh
printf "%s\n" "$@" > "$PANPAK_FAKE_LOG"
n=0
for a in "$@"; do
  case "$a" in --extra-button=*) n=$((n+1)); [ "$n" = "$PANPAK_FAKE_PRESS" ] && printf "%s\n" "${a#--extra-button=}";; esac
done
exit 1
'''


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-whole-copy-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('wholecopy-rt-')
        tools = fake_programs.folder(tmp / 'tools')
        fake_programs.program(tools / 'zenity', ZENITY)
        log = tmp / 'zenity.log'
        display = socket.socket(socket.AF_UNIX)
        display.bind(str(runtime / 'wayland-fake'))
        env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_DATA_HOME=str(tmp / 'data'), XDG_RUNTIME_DIR=str(runtime),
                   LC_ALL='C', PANPAK_NO_BACKGROUND='1', PANPAK_TEST_TOOLS_DIR=str(tools), PANPAK_FAKE_LOG=str(log))
        for k in ('WAYLAND_DISPLAY', 'DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'XDG_CURRENT_DESKTOP', 'PANPAK_REFRESH_STORE', 'LANGUAGE'):
            env.pop(k, None)

        def run(program, *args, want=0, **more):
            p = subprocess.run([str(program), *map(str, args)], env=dict(env, **more), capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
            assert want is None or p.returncode == want, f'{args}: exit {p.returncode}\n{p.stdout}{p.stderr}'
            return p

        # Two folders of the same build: one is whole, the other lost a file. What is in the file does not matter here: nothing runs it.
        whole, lost = tmp / 'whole', tmp / 'lost'
        for d in (whole, lost):
            d.mkdir()
            for name in ('panpak', 'panpak-stub'):
                shutil.copy2(BIN / name, d / name)
        fake_programs.program(whole / FILE, '#!/bin/sh\nexit 1\n')

        run(lost / 'panpak', 'keygen', '-o', tmp / 'a.key')
        tree = tmp / 'tree'
        tree.mkdir()
        (tree / 'app').write_text('#!/bin/sh\necho started\n')
        (tree / 'app').chmod(0o755)
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Whole Copy"\nversion = "1"\nentry = "app"\n[release]\nrevision = 1\n')
        run(lost / 'panpak', 'pack', tree, '--stub', lost / 'panpak-stub', '--secret-file', tmp / 'a.key', '-o', tmp / 'a.panpak')
        run(lost / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', lost / 'panpak-stub', tmp / 'a.panpak')
        copy = tmp / 'data/panpak/bin'
        assert (copy / 'panpak').is_file() and not (copy / FILE).exists()

        # 1. The question. Statuses for the stub: 3 starts the app without the protection of its web pages, 4 does not start it.
        shown = dict(WAYLAND_DISPLAY='wayland-fake')
        said = 'the installation of Panpak is incomplete. Install Panpak again, then open Whole Copy.'
        for press, want in (('2', 3), ('1', 4), ('', 4)):
            log.unlink(missing_ok=True)
            p = run(copy / 'panpak', 'own-sandbox-allow', ID, want=want, PANPAK_FAKE_PRESS=press, **shown)
            text = log.read_text()
            assert said in p.stderr and said in text, p.stderr + text
            assert '--extra-button=Cancel' in text and '--extra-button=Start without protection' in text and '--extra-button=Allow' not in text and 'for this start only' in text, text
        log.unlink()
        p = run(copy / 'panpak', 'own-sandbox-allow', ID, want=4)
        assert said in p.stderr and not log.exists(), 'with no window the terminal says it and the app does not start'
        it = run(copy / 'panpak', 'own-sandbox-allow', ID, want=4, PANPAK_FAKE_PRESS='', LC_ALL='it_IT.UTF-8', **shown).stderr
        assert "l'installazione di Panpak è incompleta" in it and 'poi riapri Whole Copy' in it, it
        # The first button, which Enter presses, is "Cancel" here too; the third is "Start without protection".
        for press, want in (('', 4), ('1', 4), ('3', 3)):
            run(whole / 'panpak', 'own-sandbox-allow', ID, want=want, PANPAK_FAKE_PRESS=press, **shown)
            text = log.read_text()
            buttons = [a.split('=', 1)[1] for a in text.splitlines() if a.startswith('--extra-button=')]
            assert buttons == ['Cancel', 'Allow', 'Start without protection'] and 'incomplete' not in text, text
        print('a copy without its sandbox helper says so, does not offer "Allow", and can start the app once without protection PASS')

        # 2. The same Panpak again.
        line = 'The installation of Panpak is incomplete. Install Panpak again.'
        before = run(copy / 'panpak', 'doctor', want=None).stdout
        inode = (copy / 'panpak').stat().st_ino
        for what, args, more in (('the command of build.sh', ['config'], dict(PANPAK_REFRESH_STORE='1')), ('install-runtime', ['install-runtime', BIN / 'panpak-stub', '--allow-unsigned'], {})):
            run(lost / 'panpak', *args, **more)
            assert not (copy / FILE).exists(), what
            run(whole / 'panpak', *args, **more)
            assert (copy / FILE).read_bytes() == (whole / FILE).read_bytes() and os.access(copy / FILE, os.X_OK), f'{what}: the missing program did not come back'
            assert (copy / 'panpak').stat().st_ino == inode, f'{what}: the panpak of the store was written again'
            after = run(copy / 'panpak', 'doctor', want=None).stdout
            assert line not in after, after
            (copy / FILE).unlink()
        print('the same Panpak installed again puts the missing program back PASS')

        # Never one of another build, and never a file that is not plainly the one that came with it.
        def put_back(source, **more):
            run(source / 'panpak', 'config', want=None, PANPAK_REFRESH_STORE='1', **more)
            there = (copy / FILE).exists()
            if there:
                (copy / FILE).unlink()
            return there
        assert put_back(whole)
        kept = (copy / 'panpak').read_bytes()
        said = (copy / 'panpak.version').read_text()
        for what, version, body in (('a newer copy', '99.0.0', None), ('a copy that does not say its version', None, '#!/bin/sh\nexit 1\n')):
            fake_programs.program(copy / 'panpak', body or f'#!/bin/sh\n[ "$1" = --version ] && echo panpak {version}\n[ "$1" = --build-epoch ] && echo 9999999999\nexit 0\n')
            (copy / 'panpak.version').unlink(missing_ok=True)
            assert not put_back(whole), f'{what} got the file of another build'
            run(whole / 'panpak', 'install', '--yes', '--runtime', BIN / 'panpak-stub', tmp / 'a.panpak')
            assert not (copy / FILE).exists(), f'{what} got the file of another build from an install'
        (copy / 'panpak').write_bytes(kept)
        (copy / 'panpak.version').write_text(said)
        helper = whole / FILE
        text = helper.read_text()
        helper.unlink()
        for what, make in (('a link', lambda: helper.symlink_to('/bin/true')), ('an empty file', lambda: helper.write_text('')), ('a file that every account may change', lambda: (helper.write_text(text), helper.chmod(0o777)))):
            make()
            assert not put_back(whole), f'{what} was taken'
            helper.unlink()
        # A panpak that takes the place of the copy without the file does not leave the one of the panpak before.
        fake_programs.program(copy / 'panpak', '#!/bin/sh\n[ "$1" = --version ] && echo panpak 0.0.1\nexit 0\n')
        (copy / 'panpak.version').unlink()
        fake_programs.program(copy / FILE, text)
        run(lost / 'panpak', 'config', PANPAK_REFRESH_STORE='1')
        assert (copy / 'panpak').read_bytes() == (lost / 'panpak').read_bytes() and not (copy / FILE).exists(), 'the file of an older panpak stayed beside a newer one'
        fake_programs.program(helper, text)
        assert put_back(whole)
        # The person's own link to a whole build is whole.
        (copy / 'panpak').unlink()
        (copy / 'panpak').symlink_to(whole / 'panpak')
        assert line not in run(copy / 'panpak', 'doctor', want=None).stdout
        print('only the file of the same build is put back, and an old one does not stay PASS')

        # 3. `doctor`, only where that program is needed and where the isolated view works.
        restricted = Path('/proc/sys/kernel/apparmor_restrict_unprivileged_userns')
        if restricted.exists() and restricted.read_text().strip() == '1' and 'NOTE isolated view: not available' not in before:
            assert f'{line} ({FILE})' in before, before  # `doctor` names the file
            print('doctor says that the copy is incomplete PASS')
        else:
            assert line not in before, before
            isolation.skip_part('whole_copy: doctor names an incomplete copy', 'this system does not restrict user namespaces, so nobody needs the sandbox helper')
    print('whole copy PASS')


if __name__ == '__main__':
    main()
