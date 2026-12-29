#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Full access to the computer (PANPAK-FORMAT.md 3.1.14): an app that asks for it opens protected until the person gives it with `panpak allow`, and then starts
outside the view as a program of the system.

Usage: python3 tests/full_access.py [work-directory]
Build first: `cargo build --release --target x86_64-unknown-linux-musl`. Needs gcc. Everything runs in an isolated HOME inside the work directory (tests/isolation.py), through
the real launcher, stub and view.

  1. before the answer the app is in the view, and `install` says "Protection: On" and how to give it; the consent for a system without the protection is no answer;
  2. after `allow`: no filter, no `no_new_privs`, the files of the person, the real folders in the launch values, no variable of Panpak; `inspect` and `doctor` say it;
     its status is the status of the app, and a request to end goes to the app;
  3. what the person left in the background goes on when the app ends, does not keep it open, and its files are not collected while it runs, nor taken by a removal;
  4. another file installed over the app ends the yes; the same file does not; an update from the source keeps it; a no stays; a version that
     does not ask ends it;
  5. in protected mode it opens in the view;
  6. a package that cannot have it is refused by `allow`, and a yes that is there all the same does nothing: a notification says it, once;
  7. in doubt no full access: without the isolated view, with a change of the key stopped half way, with a key record that cannot be read;
  8. the roads of a protected app to an app with full access: no file or address opens it, no service of the bus starts it, its launcher, `panpak` and the answer are not in the
     view, and a record started by its own path is protected.
"""
import json
import os
from pathlib import Path
import shlex
import signal
import socket
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
REL = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402

# The notifications of the desktop on a bus of the test: one line for each, title and text.
NOTICES = r'''
import sys
from gi.repository import Gio, GLib
XML = """<node><interface name="org.freedesktop.Notifications"><method name="Notify"><arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
<arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/><arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/>
</method></interface></node>"""
def on_call(conn, sender, path, iface, method, params, inv):
    print('|'.join(params.unpack()[3:5]), flush=True)
    inv.return_value(GLib.Variant('(u)', (1,)))
def acquired(conn, name):
    conn.register_object('/org/freedesktop/Notifications', Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], on_call, None, None)
Gio.bus_own_name(Gio.BusType.SESSION, 'org.freedesktop.Notifications', Gio.BusNameOwnerFlags.NONE, acquired, lambda *_: print('ready', flush=True), None)
GLib.MainLoop().run()
'''

ID = 'org.example.full'
OTHER = 'org.example.guest'
MARKER = 'org.example.marker'
APP = r'''#!/usr/bin/python3 -I
import json, os, subprocess, sys, time
args = sys.argv[1:]
# Never a copy started by a copy: nothing below starts this app, and one that finds the mark of another ends at once.
if os.environ.get('FULL_ACCESS_TEST_COPY'):
    sys.exit('a copy of the test app was started by a copy: refused')
os.environ['FULL_ACCESS_TEST_COPY'] = '1'
status = dict(l.split(':\t', 1) for l in open('/proc/self/status').read().splitlines() if ':\t' in l)
def can(f):
    try:
        f(); return True
    except OSError:
        return False
home = os.environ['HOME']
store = home + '/.local/share/panpak'
out = {'nnp': status['NoNewPrivs'].strip(), 'seccomp': status['Seccomp'].strip(), 'args': args, 'home': home,
       'secret': can(lambda: open(home + '/secret.txt').read()),
       'env': sorted(k for k in os.environ if k.startswith(('PANPAK', 'LD_', 'APPDIR'))),
       'xdg': sorted(k for k in os.environ if k.startswith('XDG_') and k.endswith('_HOME')),
       'answer': can(lambda: open(store + '/apps/org.example.full/full-access', 'a')),
       # Only looked at, never run: outside the view it would be this app again.
       'launcher': os.access(home + '/.local/bin/org.example.full', os.X_OK),
       # The launcher of another app, whose program writes a file and ends: a launcher works from here.
       'marker': can(lambda: subprocess.run([home + '/.local/bin/org.example.marker'], check=True, timeout=30)),
       'panpak': can(lambda: subprocess.run([store + '/bin/panpak', '--version'], check=True))}
where = home + '/report.json' if out['secret'] else os.environ.get('XDG_DATA_HOME', home) + '/report.json'
open(where + '.tmp', 'w').write(json.dumps(out)); os.rename(where + '.tmp', where)
if 'leave' in args:
    # As `tmux` or `nohup` from a shell of a terminal: its own session, a program of the tree, the standard error of the app.
    here = os.path.dirname(os.path.abspath(__file__))
    kept = [subprocess.Popen(c, start_new_session=True, cwd='/', stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL).pid for c in ([here + '/keeper'], [here + '/keeper.sh'])]
    open(home + '/keepers', 'w').write(' '.join(map(str, kept)))
if 'wait' in args:
    time.sleep(60)
if 'fail' in args:
    sys.exit(7)
'''


def need(cond, msg):
    if not cond:
        print('FAIL:', msg)
        sys.exit(1)


class Lab:
    def __init__(self, work, runtime):
        # The home is reached through a link, as where /home is one: a command line has the path as it was written.
        self.work, self.home = work, work / 'home'
        (work / 'disk').mkdir(parents=True)
        isolation.require_isolated_home(self.home, work)
        (work / 'disk/home').mkdir()
        self.home.symlink_to('disk/home')
        (self.home / 'secret.txt').write_text('of the person\n')
        self.env = {'PATH': os.environ['PATH'], 'HOME': str(self.home), 'XDG_RUNTIME_DIR': str(runtime), 'LC_ALL': 'C', 'PANPAK_NO_BACKGROUND': '1'}
        self.key = work / 'secret.key'
        out = self.cli('keygen', '-o', self.key)
        self.pub = next(l.split()[-1] for l in out.splitlines() if l.startswith('key:'))
        self.store = self.home / '.local/share/panpak'
        self.appdir = self.store / 'apps' / ID
        self.n = 0
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            self.port = s.getsockname()[1]
        # The program that stays in the background is ours: a copy of a command of the system may not run under another name (one binary for all of coreutils).
        source, self.keeper = work / 'keeper.c', work / 'keeper'
        source.write_text('#include <unistd.h>\nint main(void) { sleep(120); return 0; }\n')
        subprocess.run(['gcc', '-o', self.keeper, source], check=True)

    def cli(self, *args, ok=True):
        p = subprocess.run([str(REL / 'panpak'), *map(str, args)], env=self.env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        need(ok is None or (p.returncode == 0) == ok, f'{args}: {p.returncode} {p.stdout}{p.stderr}')
        return p.stdout + p.stderr

    def pack(self, revision, id=ID, release='', permissions='host = "always"\n', more='', app=APP, name='Full'):
        self.n += 1
        tree = self.work / f'tree{self.n}'
        (tree / 'bin').mkdir(parents=True)
        (tree / 'bin/app').write_text(app)
        (tree / 'number.txt').write_text(f'{self.n}\n')  # no two versions have the same files
        (tree / 'bin/keeper').write_bytes(self.keeper.read_bytes())
        # Ends by itself, as the other one; what runs is the shell of the system, so only its command line names the tree.
        (tree / 'bin/keeper.sh').write_text('#!/bin/sh\nn=0; while [ $n -lt 120 ]; do sleep 1; n=$((n+1)); done\n')
        for f in ('app', 'keeper', 'keeper.sh'):
            (tree / 'bin' / f).chmod(0o755)
        (tree / 'panpak.toml').write_text(
            f'[app]\nid = "{id}"\nname = "{name}"\nversion = "{revision}.0"\nentry = "bin/app"\n[release]\nrevision = {revision}\n{release}'
            f'[launch]\nargs = ["${{XDG_CONFIG_HOME}}/x"]\n{more}[permissions]\n{permissions}[update]\nkey = "{self.pub}"\nurl = "http://127.0.0.1:{self.port}/full.panpak"\n')
        pkg = self.work / f'p{self.n}.panpak'
        args = ('pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', self.key, '-o', pkg)
        # A tree with a program needs the links of its library path; `pack` names them.
        for line in self.cli(*args, ok=None).splitlines():
            if line.startswith('  ln -s '):
                _, _, target, name = line.split()
                (tree / name).symlink_to(target)
        self.cli(*args)
        return pkg

    def install(self, pkg, ok=True):
        return self.cli('install', '--yes', '--trust-first-key', pkg, ok=ok)

    def update(self, pkg, id=ID):
        """An update from the address that the packages name."""
        serve = self.work / 'serve'
        serve.mkdir(exist_ok=True)
        (serve / 'full.panpak').write_bytes(pkg.read_bytes())
        server = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(self.port), 'normal'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                with socket.socket() as s:
                    if s.connect_ex(('127.0.0.1', self.port)) == 0:
                        break
                time.sleep(0.05)
            return self.cli('update', '--yes', '--accept-new-permissions', '--allow-insecure-http', id)
        finally:
            server.kill()
            server.wait()

    def reports(self):
        return [self.home / 'report.json', *self.store.glob('userdata/*/.local/share/report.json')]

    def start(self, *args, cmd=None, id=ID, wait=True):
        """Start the app by its launcher (or `cmd`) and read its report."""
        for r in self.reports():
            r.unlink(missing_ok=True)
        p = subprocess.Popen([*(cmd or [str(self.home / '.local/bin' / id)]), *args], env=self.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=open(self.work / 'stderr.txt', 'w'), cwd=self.home)
        if wait:
            p.wait(60)
        for _ in range(300):
            there = [r for r in self.reports() if r.exists()]
            if there or (wait and p.returncode is not None):
                break
            time.sleep(0.1)
        said = (self.work / 'stderr.txt').read_text()
        need(there, f'no report ({p.returncode}): {said}')
        rep = json.loads(there[0].read_text())
        rep.update(status=p.returncode, said=said, p=p, outside=rep['seccomp'] == '0' and rep['secret'])
        need(rep['outside'] or (rep['seccomp'] == '2' and rep['nnp'] == '1' and not rep['secret']), f'neither outside nor protected: {rep}')
        return rep

    def refused(self, cmd, code):
        """Nothing of the app runs, and the start says why."""
        for r in self.reports():
            r.unlink(missing_ok=True)
        p = subprocess.run(cmd, env=self.env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60, cwd=self.home)
        need(p.returncode and code in p.stderr and not any(r.exists() for r in self.reports()), f'{code}: {p.returncode} {p.stderr}')

    def protection(self):
        return json.loads(self.cli('inspect', '--json', ID))['data']['permissions']['protection']


def the_answer(lab, one):
    said = lab.install(one)
    need('Protection: On' in said and 'Panpak will ask you at the first start.' in said and 'What it cannot do' not in said, said)
    need(not lab.start()['outside'], 'before the answer')
    (lab.appdir / 'outside').write_text('1766000000\n')
    need(not lab.start()['outside'], 'the consent for a system without the protection')
    need(lab.protection()['key'] == 'on', lab.protection())

    said = lab.cli('allow', ID)
    need(f'Full has full access to the computer. To take it back: panpak deny {ID}' in said and 'next start' not in said, said)
    r = lab.start('one', 'two words')
    need(r['outside'] and r['nnp'] == '0' and r['env'] == ['PANPAK_NO_BACKGROUND'] and r['xdg'] == [], r)
    need(r['args'] == [f'{lab.home}/.config/x', 'one', 'two words'] and r['home'] == str(lab.home) and r['status'] == 0, r)
    p = lab.protection()
    need(p['key'] == 'off' and p['text'] == 'Off, by your choice' and p['note'].startswith('Since '), p)
    need('has full access to the computer' in lab.cli('doctor', ok=None), 'doctor says it')
    need('To give it' not in lab.cli('inspect', ID), 'inspect says how to give what it has')
    need(lab.start('fail')['status'] == 7, 'the status of the app')
    print('ok: protected before the answer, a program of the system after it')

    r = lab.start('wait', wait=False)
    said = lab.cli('deny', ID)
    need(f'Full opens protected. To change it: panpak allow {ID}' in said and 'It takes effect at the next start.' in said, said)
    r['p'].send_signal(signal.SIGTERM)
    need(r['p'].wait(10) == 128 + signal.SIGTERM, 'the request to end goes to the app')
    need(not (lab.appdir / 'outside').exists() and not lab.start()['outside'], 'after the no')
    print('ok: deny with the app open, and the end')


def leave(lab):
    """Start the app, which leaves a program and a script in the background; their numbers and the tree they run from."""
    need(lab.start('leave')['outside'], 'allowed')
    pids = [int(p) for p in (lab.home / 'keepers').read_text().split()]
    need(all(Path(f'/proc/{p}').exists() for p in pids), 'what is left in the background ended with the app')
    return pids, Path(os.readlink(f'/proc/{pids[0]}/exe')).parents[1]


def end(pids):
    for p in pids:
        try:
            os.kill(p, signal.SIGKILL)
        except ProcessLookupError:
            pass
    for _ in range(50):
        if not any(Path(f'/proc/{p}').exists() for p in pids):
            return
        time.sleep(0.1)


def the_background(lab, two, three):
    """`one` is installed."""
    lab.cli('allow', ID)
    pids, tree = leave(lab)
    try:
        need('next start' not in lab.cli('allow', ID), 'the program left in the background keeps the app open')
        # Two versions later nothing of the store names the version that the programs run from.
        for pkg in (two, three):
            said = lab.install(pkg)
            need('staged' not in said, said)
        lab.cli('gc')
        need((tree / 'bin/keeper').exists(), 'files in use were collected')
        end(pids[:1])
        lab.cli('gc')
        need((tree / 'bin/keeper.sh').exists(), 'a script in use was collected')
    finally:
        end(pids)
    lab.cli('gc')
    need(not tree.exists(), 'the files are collected when nothing uses them')
    print('ok: the background goes on, does not hold the updates, and keeps its files')


def the_removal(lab):
    """The last part: the app is removed while something that it left still runs."""
    lab.install(lab.pack(21))
    lab.cli('allow', ID)
    pids, tree = leave(lab)
    try:
        said = lab.cli('remove', '--yes', ID)
        need((tree / 'bin/keeper').exists() and not lab.appdir.exists() and 'a program still runs from it' in said, said)
    finally:
        end(pids)
    lab.cli('gc')
    need(not tree.exists(), 'the files of a removed app are collected when nothing uses them')
    print('ok: a removal leaves the files in use to the collection')


def a_version_that_does_not_ask(lab):
    """The yes is not kept in a drawer for a later version that asks again."""
    asks_not = 'notifications = true\n'
    lab.install(lab.pack(7))
    lab.cli('allow', ID)
    lab.update(lab.pack(8, permissions=asks_not))
    need(not (lab.appdir / 'full-access').exists() and not lab.start()['outside'], 'a version that does not ask ends the yes')
    lab.update(lab.pack(9))
    need(not lab.start()['outside'], 'a later version that asks is a new request')
    lab.cli('allow', ID)
    lab.cli('rollback', ID)
    need(not (lab.appdir / 'full-access').exists() and not lab.start()['outside'], 'going back to a version that does not ask ends the yes')
    # `deny` ends a yes whatever the installed version asks.
    (lab.appdir / 'full-access').write_text(f'yes 1766000000 {lab.pub}\n')
    lab.cli('deny', ID)
    need(not (lab.appdir / 'full-access').exists(), 'deny')
    lab.update(lab.pack(10))
    print('ok: a version that does not ask ends the yes, and so does going back to it')


def another_file(lab, three, four):
    """`three` is installed over a version that had the yes."""
    need(not lab.start()['outside'], 'the yes ends with another file')
    lab.cli('allow', ID)
    lab.install(three)
    need(lab.start()['outside'], 'the same file takes nothing away')
    said = lab.install(four)
    need(f'Full opens protected. To change it: panpak allow {ID}' in said and not lab.start()['outside'], said)
    lab.cli('deny', ID)
    five = lab.pack(5)
    need('opens protected' not in lab.install(five) and (lab.appdir / 'full-access').read_text() == 'no\n', 'a no stays')
    # An update from the source of the app is not another file that the person chose.
    lab.cli('allow', ID)
    said = lab.update(lab.pack(6))
    need('6.0' in lab.cli('list') and lab.start()['outside'], f'an update keeps the yes: {said}')
    print('ok: another file ends the yes, an update keeps it, a no stays')


def protected_mode(lab):
    """A package of another channel is refused, and the warning of its author is seen."""
    lab.cli('allow', ID)
    need(lab.start()['outside'], 'before the warning')
    lab.install(lab.pack(20, release='floor = 20\nchannel = "beta"\n'), ok=False)
    r = lab.start()
    need(not r['outside'], r)
    need(lab.protection()['key'] == 'on', lab.protection())
    need('is in protected mode' in lab.cli('allow', ID) and not lab.start()['outside'], 'allow in protected mode')
    print('ok: protected mode wins')


def in_doubt(lab):
    """The app has a yes. Without the view, with a change of key stopped half way, with a key record that cannot be read: never full access."""
    lab.cli('allow', ID)
    need(lab.start()['outside'], 'before')
    launcher = str(lab.home / '.local/bin' / ID)
    # The same computer where bubblewrap cannot be used, as in tests/protected_mode.py: a package that is not converted does not start, whatever the person said.
    masked = ['/usr/bin/bwrap', '--unshare-user', '--bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc', '--ro-bind', '/dev/null', '/usr/bin/bwrap', '--']
    lab.refused([*masked, launcher], 'PANPAK-E2009')
    said = subprocess.run([*masked, str(REL / 'panpak'), 'allow', ID], env=lab.env, capture_output=True, text=True, timeout=60)
    need(said.returncode and "it starts only with Panpak's protection" in said.stderr, said.stdout + said.stderr)
    need(lab.start()['outside'], 'with the view again')

    trust = lab.appdir / 'trust'
    whole = trust.read_text()
    root = next(l for l in whole.splitlines(keepends=True) if l.startswith('root='))
    second = lab.cli('keygen', '-o', lab.work / 'second.key')
    other = 'root=' + next(l.split()[-1] for l in second.splitlines() if l.startswith('key:')) + '\n'
    for two in (root + other, other + root):
        trust.write_text(whole.replace(root, two))
        need(lab.protection()['key'] == 'on', f'half a change of key: {lab.protection()}')
        need(not lab.start()['outside'], f'half a change of key: {two}')
        # `allow` finishes the change before it writes the yes; a change that leads nowhere stays, and it says so.
        said = lab.cli('allow', ID, ok=two.startswith(root))
        if two.startswith(root):
            need(trust.read_text().count('root=') == 1 and lab.start()['outside'], 'allow finishes the change')
        else:
            need('is not finished' in said and not lab.start()['outside'], said)
    trust.write_text(whole)
    need(lab.start()['outside'], 'settled again')

    # `deny` takes the consents away before it reads anything: with half a change of the key, with an installed version that cannot be read, with both. A no stays.
    record, full, without = (lab.appdir / 'current').resolve(), lab.appdir / 'full-access', lab.appdir / 'outside'
    yes = full.read_text()
    for key, readable in [(other + root, True), (root, False), (other + root, False), (root + other, False), (other + root, 'damaged'), (root + other, 'damaged')]:
        for before in (yes, 'no\n'):
            trust.write_text(whole.replace(root, key))
            full.write_text(before)
            without.write_text('1766000000\n')
            mode = record.stat().st_mode
            bytes_of_it = record.read_bytes()
            record.chmod(mode if readable else 0)
            if readable == 'damaged':
                record.chmod(0o644)
                record.write_bytes(b'x' * 100)
            said = lab.cli('deny', ID, ok=None)
            if readable == 'damaged':
                record.write_bytes(bytes_of_it)
            record.chmod(mode)
            left = full.read_text() if full.exists() else None
            settles = readable is True and 'is not finished' not in said and 'stopped half way' not in said
            need(left == ('no\n' if before == 'no\n' or settles else None) and not without.exists(), f'deny, {key!r}, {readable}, {before!r}: {left!r}, {said}')
            need(settles or f'the consent that {ID} had was taken away' in said and 'nothing was changed' not in said, said)
            trust.write_text(whole)
            need(not lab.start()['outside'], 'after deny')
    # One of the two cannot be taken away: the no is written all the same, and the command says that it failed.
    full.write_text(yes)
    without.mkdir()
    said = lab.cli('deny', ID, ok=False)
    without.rmdir()
    need(full.read_text() == 'no\n' and 'outside' in said, said)
    lab.cli('allow', ID)
    need(lab.start()['outside'], 'allowed again')

    for what, broken in [('empty', ''), ('cut', whole[:len(whole) // 2]), ('no root', whole.replace(root, '')), ('of a newer Panpak', whole.replace('format=1', 'format=99'))]:
        trust.write_text(broken)
        lab.refused([launcher], 'PANPAK-E')
        need('Off, by your choice' not in lab.cli('inspect', ID, ok=None), what)
    trust.write_text(whole)
    trust.chmod(0)
    lab.refused([launcher], 'PANPAK-E')
    trust.chmod(0o644)
    need(lab.start()['outside'], 'whole again')
    print('ok: in doubt no full access')


def told_once(lab, id):
    """An app that has a yes and stays protected: who opens it from the menu does not see the line in the terminal, so a notification says it, at the first start that can show it, and only there."""
    address, log = f'unix:path={lab.work}/notices.bus', lab.work / 'notices.txt'
    bus = subprocess.Popen(['dbus-daemon', f'--config-file={ROOT}/tests/bus-no-activation.conf', '--nofork', f'--address={address}'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    desktop = None
    try:
        for _ in range(100):
            if Path(f'{lab.work}/notices.bus').exists():
                break
            time.sleep(0.1)
        lab.env['DBUS_SESSION_BUS_ADDRESS'] = address
        # No desktop shows it yet: that start does not count.
        need(not lab.start(id=id)['outside'] and not (lab.home / '.local/share/panpak/apps' / id / 'full-access-told').exists(), 'a notice that nobody could see')
        desktop = subprocess.Popen([sys.executable, '-c', NOTICES], env=dict(lab.env, DBUS_SESSION_BUS_ADDRESS=address), stdout=open(log, 'w'), stderr=subprocess.DEVNULL)
        for _ in range(100):
            if log.read_text():
                break
            time.sleep(0.1)
        need(log.read_text() == 'ready\n', f'the notifications of the test: {log.read_text()}')
        for _ in range(2):
            r = lab.start(id=id)
            need(not r['outside'] and 'Full <i>& co</i> stays protected' in r['said'], r)
        need(log.read_text() == 'ready\nFull <i>& co</i>|Full &lt;i&gt;&amp; co&lt;/i&gt; stays protected: the way it is made, it cannot run with full access.\n', log.read_text())
    finally:
        lab.env.pop('DBUS_SESSION_BUS_ADDRESS', None)
        for p in (desktop, bus):
            if p:
                p.terminate()
                p.wait(5)


def not_for_these(lab):
    for name, permissions, more in [
        ('web pages', 'host = "always"\ninner_sandbox = "chromium"\n', ''),
        ('files', 'host = "always"\n', '[desktop]\nmime_types = ["text/plain"]\n'),
        ('addresses', 'host = "always"\n', '[desktop]\nschemes = ["x-full"]\n'),
        ('variables of [launch]', 'host = "always"\n', '[launch.env]\nX = "1"\n'),
        ('variables', 'host = "always"\n', '[env]\nGSETTINGS_SCHEMA_DIR = "${PANPAK_ROOT}/bin"\n'),
    ]:
        id = f'org.example.n{lab.n}'
        title = 'Full <i>& co</i>' if name == 'files' else 'Full'  # a notification may read markup
        said = lab.install(lab.pack(1, id=id, permissions=permissions, more=more, name=title))
        need('panpak allow' not in said and 'will ask you' not in said, said)
        said = lab.cli('allow', id, ok=False)
        need(f'{title} stays protected: the way it is made, it cannot run with full access.' in said, said)
        # A yes that is there all the same (an earlier version could have it).
        (lab.store / 'apps' / id / 'full-access').write_text(f'yes 1766000000 {lab.pub}\n')
        if name == 'files':
            told_once(lab, id)
    said = lab.cli('allow', 'org.example.missing', ok=False)
    need('is not installed' in said, said)
    print('ok: refused for the packages that cannot have it')


def an_editor(lab):
    """`on-request`: nobody is asked, a yes takes its types of file out of the menu entry, and a file that the desktop adds all the same does not reach it."""
    id = 'org.example.editor'
    more = '[desktop]\nmime_types = ["text/plain"]\nschemes = ["x-full"]\n'
    said = lab.install(lab.pack(1, id=id, permissions='host = "on-request"\n', more=more))
    need('Can have full access to the computer, only if you give it.' in said and f'For full access: panpak allow {id}' in said, said)
    need('will ask you' not in said and 'What it cannot do' in said, said)
    entry = lab.home / f'.local/share/applications/panpak.{id}.desktop'
    line = lambda key: next((l.split('=', 1)[1] for l in entry.read_text().splitlines() if l.startswith(key + '=')), None)
    usual, exec_line = entry.read_text(), line('Exec')
    need(line('MimeType') == 'x-scheme-handler/x-full;text/plain;' and line('Exec').endswith(' %U'), usual)
    r = lab.start(id=id)
    need(not r['outside'] and 'stays protected' not in r['said'], r)
    need('With full access, Full no longer opens files with a double click: open them from inside the app.' in lab.cli('allow', id), 'allow says it')
    need(line('MimeType') is None and line('Exec') == exec_line, entry.read_text())
    secret = str(lab.home / 'secret.txt')
    command = shlex.split(exec_line.removesuffix(' %U'))
    for added in ([], [secret], [secret, 'x-full:do']):
        r = lab.start(cmd=command + added)
        need(r['outside'] and r['args'] == [f'{lab.home}/.config/x'], r)
        need(('no longer opens files with a double click' in r['said']) == bool(added) and 'PANPAK_FROM_DESKTOP' not in r['env'], r)
    # A file with the name of the mark, in the folder where the desktop starts the app.
    (lab.home / '--panpak-from-desktop').write_text('x')
    r = lab.start(cmd=command)
    need(r['outside'] and r['args'] == [f'{lab.home}/.config/x'] and 'double click' not in r['said'], r)
    # From a terminal the person names the file.
    r = lab.start(secret, id=id)
    need(r['outside'] and r['args'][-1] == secret, r)
    seen = json.loads(lab.cli('inspect', '--json', id))['data']['permissions']
    need(seen['cannot'] == [] and seen['protection']['key'] == 'off', seen)
    lab.cli('hide', id)
    need('NoDisplay=true' in entry.read_text() and line('MimeType') is None, entry.read_text())
    lab.cli('hide', '--undo', id, ok=None)
    lab.cli('deny', id)
    need(line('MimeType') and line('Exec').endswith(' %U'), entry.read_text())
    need(not lab.start(id=id)['outside'], 'after a no')
    # A next version that asks (`always`) and has no types keeps the yes; the person may still have chosen it for a type of file (mimeapps.list).
    # The entry and the launcher of an older Panpak are both brought up by the yes.
    launcher = lab.home / f'.local/bin/{id}'
    new = launcher.read_text(), entry.read_text().replace('MimeType=x-scheme-handler/x-full;text/plain;\n', '')
    entry.write_text(entry.read_text().replace('--panpak-from-desktop ', '').replace('Desktop-Version=3', 'Desktop-Version=2'))
    launcher.write_text(launcher.read_text().replace('--panpak-from-desktop', '--none').replace('Desktop-Version: 3', 'Desktop-Version: 2'))
    lab.cli('allow', id)
    need((launcher.read_text(), entry.read_text()) == new, entry.read_text())
    lab.update(lab.pack(2, id=id), id)
    need(line('Exec') == exec_line and line('MimeType') is None, entry.read_text())
    r = lab.start(cmd=command + [secret])
    need(r['outside'] and secret not in r['args'], r)
    lab.cli('deny', id)
    need(lab.start(cmd=command + [secret])['args'][-1].endswith('secret.txt'), 'a protected app gets the file')
    # An entry that is not of Panpak: no yes for an editor, and no file from the desktop either way.
    entry.write_text('[Desktop Entry]\nName=Of the person\n')
    lab.cli('allow', id, ok=None)
    r = lab.start(cmd=command + [secret])
    need(not r['outside'] or secret not in r['args'], r)
    print('ok: an editor is not asked about, and with a yes the desktop hands it no files')


def the_roads(lab):
    """The app with full access is installed and allowed; another app, protected, tries."""
    entry = (lab.home / f'.local/share/applications/panpak.{ID}.desktop').read_text()
    need('MimeType' not in entry and 'DBusActivatable' not in entry, entry)
    services = [str(p) for p in lab.home.rglob('*.service') if ID in p.name]
    need(not services, services)
    lab.install(lab.pack(1, id=MARKER, permissions='notifications = true\n', app='#!/bin/sh\necho started > "$XDG_DATA_HOME/marker.txt"\n'))
    marks = lambda: list(lab.store.glob('userdata/*/.local/share/marker.txt'))
    lab.install(lab.pack(1, id=OTHER, permissions='notifications = true\n'))
    r = lab.start(id=OTHER)
    need(not r['outside'] and not r['answer'] and not r['launcher'] and not r['marker'] and not r['panpak'] and not marks(), r)
    # The same looks from the app with full access, a program of the person like any other: all of them work.
    r = lab.start()
    need(r['outside'] and r['answer'] and r['launcher'] and r['marker'] and r['panpak'] and marks(), r)
    need((lab.appdir / 'full-access').read_text().startswith('yes '), 'the answer was changed from the view')
    # The yes is for the version that the store names: not for its record, or a package, started by a path.
    stub = next(iter(sorted(lab.store.glob('runtimes/*/panpak-stub'))))
    record = os.path.realpath(lab.appdir / 'current')
    need(not lab.start(cmd=[str(stub), 'run', record])['outside'], 'a record by its own path')
    # `panpak open` is the person: the file is an argument.
    r = lab.start(cmd=[str(REL / 'panpak'), 'open', ID, str(lab.home / 'secret.txt')])
    need(r['outside'] and r['args'][-1] == os.path.realpath(lab.home / 'secret.txt') and not any(a.startswith('--panpak') for a in r['args']), r)
    print('ok: no road from a protected app')


def main():
    for b in (REL / 'panpak', REL / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/full-access-test'
    isolation.safe_rmtree(work, work.parent)
    runtime = isolation.short_runtime_dir('f')
    try:
        lab = Lab(work, runtime)
        one, two, three, four = (lab.pack(n) for n in (1, 2, 3, 4))
        the_answer(lab, one)
        the_background(lab, two, three)
        another_file(lab, three, four)
        a_version_that_does_not_ask(lab)
        lab.cli('allow', ID)
        the_roads(lab)
        in_doubt(lab)
        not_for_these(lab)
        an_editor(lab)
        protected_mode(lab)
        the_removal(lab)
    finally:
        isolation.remove_owned(runtime, Path(runtime).parent)
    print('full access: all checks passed')


if __name__ == '__main__':
    main()
