#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The starts of a converted package that need a hand (PANPAK-FORMAT.md section 7.9), through the real launcher and the isolated view:

1. a command that leaves its app in the background and ends with success: the view stays with what it left; a command that ends with an error ends the view
   at once, whatever it left; a stop of the launcher ends all; the process above the app has the filter of the app;
1b. what such a command left keeps the view only when it has a library of the display loaded: a process with one keeps it to its own end; a service, and a process that
   cannot be read, for 10 seconds at most;
2. a program that writes a line and ends with an error leaves one line, from its first start on, with and without a terminal, also when the start script is recorded;
3. the check for user namespaces of the Anylinux start scripts is off at the first start of all, where the script runs in the probe that records its environment, and
   after the cache was emptied.

  tests/converted_start.py [work folder]
"""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import app_dirs
import appimage_head
import fake_programs
import isolation
import view

HOOK = 'echo ran >> "$HOME/hook-ran.txt"\n[ -f "$XDG_CACHE_HOME/.disable-namespaces-check" ] && [ -f "$HOME/.cache/.disable-namespaces-check" ] || echo missing >> "$HOME/hook.txt"\n'
APPRUN = '#!/bin/sh\n. "$APPDIR/bin/05-fix-namespaces.hook"\nexec "$APPDIR/bin/app" "$@"\n'
# A program that the runtime can record: a copy of the host's `env`, which prints its environment.
APPRUN_ENV = APPRUN.replace('/bin/app"', '/bin/env"')
# The same with a copy of the host's `sh`, which writes a line and ends with the status with which LibreOffice asks for a restart.
APPRUN_SH = APPRUN.replace('/bin/app" "$@"', '/bin/sh" -c \'cd; echo run >> runs.txt; exit 81\'')
APP = r'''#!/bin/sh
cd "$HOME"
echo run >> runs.txt
case "$1" in
background) grep -E '^(Seccomp|Seccomp_filters):' /proc/2/status > above.txt; cat /proc/2/environ > environ.txt 2>/dev/null; (sleep 3; echo late > late.txt) & exit 0 ;;
error) (sleep 60) & exit 3 ;;
long) sleep 60 ;;
fails) exit 81 ;;
left) shift; for w in "$@"; do setsid python3 "$APPDIR/bin/left.py" $w < /dev/null > /dev/null 2>&1 & done; exit 0 ;;
esac
exit 0
'''
# What a command leaves behind: `window` has a library of the display loaded (a file of that name is mapped: /proc says no more of a real one), `hidden` too, but nobody can read it.
LEFT = r'''import ctypes, mmap, os, sys, time
what, secs = sys.argv[1].split(':')
os.chdir(os.environ['HOME'])
if what == 'hidden':   # before the library is there: a look in between would find it
    ctypes.CDLL(None).prctl(4, 0, 0, 0, 0)
if what != 'service':
    open('libX11.so.6', 'w').write('x')
    held = [mmap.mmap(os.open(f, os.O_RDONLY), 1, prot=mmap.PROT_READ) for f in ('libX11.so.6',)]
    open(b'caf\xe9', 'w').write('x')   # a name that is not UTF-8, as a document may have
    held.append(mmap.mmap(os.open(b'caf\xe9', os.O_RDONLY), 1, prot=mmap.PROT_READ))
time.sleep(float(secs))
open(what + '.txt', 'w').write('ended by itself')
'''


def package(lab, apprun=APPRUN, past_script=False, entry=()):
    lab.n += 1
    src = lab.work / f'appdir{lab.n}'
    (src / 'bin').mkdir(parents=True)
    for name, text in (('AppRun', apprun), ('bin/app', APP), ('bin/left.py', LEFT), ('bin/05-fix-namespaces.hook', HOOK)):
        (src / name).write_text(text)
        (src / name).chmod(0o755)
    for text, name in ((APPRUN_ENV, 'env'), (APPRUN_SH, 'sh')):
        if apprun == text:
            shutil.copy2(os.path.realpath(f'/usr/bin/{name}'), src / 'bin' / name)
    if past_script:
        shutil.copy2(os.path.realpath('/usr/bin/false'), src / 'bin/app.bin')
        (src / 'usr/bin').mkdir(parents=True)
        (src / 'usr/bin/dirs').symlink_to('../../bin/app.bin')
    (src / 'dirs.desktop').write_text(f'[Desktop Entry]\nType=Application\nName=Dirs\nExec={"dirs" if past_script else "app"}\nIcon=dirs\n')
    image = lab.work / f'appdir{lab.n}.squashfs'
    subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], check=True, capture_output=True)
    appimage_head.wrap(image)
    perms = lab.work / 'perms.toml'
    perms.write_text('[permissions]\n')
    pkg = lab.work / f'c{lab.n}.panpak'
    lab.cli('convert', image, '--version', '1', '--id', app_dirs.ID, '--name', 'Dirs', '--stub', lab.stub, '--secret-file', lab.key,
            '--permissions', perms, *entry, '-o', pkg)
    return pkg


def main():
    base = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(tempfile.gettempdir())
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix='cs-', dir=base))
    app_dirs.BIN = fake_programs.require(fake_programs.RELEASE)
    lab = app_dirs.Lab(work, runtime_beside=True)
    launcher = [str(lab.home / '.local/bin' / app_dirs.ID)]
    data = lab.home / f'.local/share/panpak/userdata/{app_dirs.ID}'

    def start(*args):
        t = time.monotonic()
        p = subprocess.run(launcher + list(args), env=lab.env, capture_output=True, text=True, timeout=90, stdin=subprocess.DEVNULL)
        return p, time.monotonic() - t

    def start_on_terminal(*args):
        main_end, end = os.openpty()
        p = subprocess.Popen(launcher + list(args), env=lab.env, stdin=end, stdout=end, stderr=end, start_new_session=True)
        os.close(end)
        said = b''
        while True:
            try:
                got = os.read(main_end, 65536)
            except OSError:  # EIO: nobody holds the other end
                break
            if not got:
                break
            said += got
        os.close(main_end)
        return p.wait(90), said.decode(errors='replace')

    def runs():
        return (data / 'runs.txt').read_text().count('run')

    def fresh(pkg):
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        lab.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub, pkg)

    try:
        pkg = package(lab)
        lab.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub, pkg)

        p, took = start('background')
        assert p.returncode == 0 and took >= 3 and (data / 'late.txt').exists(), (p.returncode, took, p.stderr)
        above = dict(line.split(':') for line in (data / 'above.txt').read_text().splitlines())
        assert above['Seccomp'].strip() == '2' and int(above['Seccomp_filters']) >= 1, above
        # It has the environment of the session, with what Panpak takes away from the app.
        assert (data / 'environ.txt').read_bytes() == b'', 'the app read the environment of the process above it'
        p, took = start('error')
        assert p.returncode == 3 and took < 30, (p.returncode, took, p.stderr)
        app = subprocess.Popen(launcher + ['long'], env=lab.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        n = runs()
        deadline = time.monotonic() + 30
        while runs() == n and time.monotonic() < deadline:
            time.sleep(0.05)
        assert runs() == n + 1, 'the app that stays open did not start'
        app.send_signal(signal.SIGTERM)
        app.wait(20)
        print('1. an app left in the background keeps the view, an error and a stop end it, the process above has the filter: ok')

        # What is left keeps the view only when it can talk to a display (PANPAK-FORMAT.md section 7.9), and the app can be removed as soon as the view is gone.
        for what, least, most, ended, closed in ((['window:13'], 13, 22, ['window'], []), (['service:60'], 10, 30, [], ['python3']), (['hidden:60'], 10, 30, [], ['python3']),
                                                 (['window:3', 'service:60'], 13, 40, ['window'], ['python3'])):
            for f in ('window.txt', 'service.txt', 'hidden.txt'):
                (data / f).unlink(missing_ok=True)
            p, took = start('left', *what)
            assert p.returncode == 0 and least <= took < most, (what, p.returncode, took, p.stderr)
            assert [w for w in ('window', 'service', 'hidden') if (data / f'{w}.txt').exists()] == ended, what
            said = [l for l in p.stderr.splitlines() if 'its start command ended and left only' in l and 'found no display library in them' in l]
            assert len(said) == len(closed) and all(c in said[0] for c in closed), (what, p.stderr)
        lab.cli('remove', '--yes', app_dirs.ID)
        lab.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub, pkg)
        print('1b. a process with a library of the display keeps the view to its own end, a service and a process that cannot be read do not: ok')

        # LibreOffice ends with 81 to be started again: that is for its own start program, never for Panpak (PANPAK-FORMAT.md section 7.9).
        for what, args in ((pkg, ['fails']), (package(lab, APPRUN_SH), [])):
            for terminal in (False, True):
                fresh(what)
                for n in (1, 2):
                    status, said = start_on_terminal(*args) if terminal else (lambda r: (r[0].returncode, r[0].stderr))(start(*args))
                    assert status == 81 and runs() == n, (terminal, n, status, runs(), said)
                    assert args or ('was not recorded' not in said and 'probe of the start script failed' not in said), said
        print('2. a program that ends with an error ran once at each start, with and without a terminal: ok')

        # The command is a link to `app.bin`, past the script `app` beside it: the conversion makes it lead to the script.
        pkg = package(lab, APPRUN.replace('bin/app"', 'usr/bin/dirs"'), past_script=True)
        fresh(pkg)
        tree = next((lab.home / '.local/share/panpak/trees').glob('*/usr/bin/dirs'))
        assert os.readlink(tree) == '../../bin/app', os.readlink(tree)
        p, _ = start('error')
        # `app` is a script, so the probe of the first start ran it too (PANPAK-FORMAT.md section 7.5, limits): the count says nothing here.
        assert p.returncode == 3 and runs() >= 1, (p.returncode, p.stderr)
        # The way out that `convert` names, for a script that does not work through the link: the same start, and the link as it was.
        fresh(package(lab, APPRUN.replace('bin/app"', 'usr/bin/dirs"'), past_script=True, entry=('--entry', 'AppRun')))
        tree = next((lab.home / '.local/share/panpak/trees').glob('*/usr/bin/dirs'))
        assert os.readlink(tree) == '../../bin/app.bin', os.readlink(tree)
        p, _ = start()
        assert p.returncode == 1, (p.returncode, p.stderr)   # app.bin is `false`
        print('2b. a command that goes past the start script of the app leads to the script, unless --entry AppRun was given: ok')

        # The first start of all: the script runs once, in the probe, and the program starts with what was recorded.
        fresh(package(lab, APPRUN_ENV))
        hook = data / 'hook-ran.txt'
        p, _ = start()
        assert p.returncode == 0 and hook.read_text() == 'ran\n', (p.returncode, hook.read_text(), p.stderr)
        assert not (data / 'hook.txt').exists(), f'the start script saw the check on in the probe: {p.stderr}'
        assert 'panpak-moved' not in p.stderr and (data / '.cache').is_symlink(), p.stderr
        p, _ = start()
        assert p.returncode == 0 and hook.read_text() == 'ran\n', 'the script ran again: the first run was not the one of the probe'
        cache = Path(next(line for line in lab.cli('data', 'path', app_dirs.ID).stdout.splitlines() if line.startswith('cache:'))[6:].strip())
        lab.cli('cache', 'clear', app_dirs.ID, check=False)
        (cache / '.disable-namespaces-check').unlink(missing_ok=True)
        # An option: the start goes through the script again, not through its record.
        p, _ = start('--version')
        assert p.returncode == 0 and (cache / '.disable-namespaces-check').is_file(), p.stderr
        assert hook.read_text() == 'ran\n' * 2 and not (data / 'hook.txt').exists(), 'a start script saw the check on'
        print('3. the check for user namespaces of the start scripts is off in the probe of the first start, and after the cache was emptied: ok')
    finally:
        view.teardown(lab)
        subprocess.run(['chmod', '-R', 'u+w', str(work)], check=False)
        isolation.safe_rmtree(work, work.parent)
    print('converted start PASS')


if __name__ == '__main__':
    main()
