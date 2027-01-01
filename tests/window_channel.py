#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The channel of the window of Panpak (PANPAK-FORMAT.md §9.11): a fake window, in the isolated view, asks `panpak` outside it. The build is the one of tests/panpak_app.py, with
the key of the test inside. Checked: the window in order (the documents, an app that starts, an update that was offered); a hostile one (other commands, options, paths, addresses,
long lines, many starts at once, no reading); every start that has no channel, and that says why; a child of the window; the window that goes away.
"""
import fcntl
import http.server
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time

import isolation
import operations
import panpak_app
from panpak_app import BIN, ID, Home, run

# The program of the window: it does what its argument says and writes what it saw. Only Python of the system is in the view.
WINDOW = r'''#!/usr/bin/python3
import json, os, socket, subprocess, sys, time
what = sys.argv[1] if len(sys.argv) > 1 else ''
mark = os.environ.get('PANPAK_WINDOW', '')
print('mark', mark, flush=True)
if not mark.isdigit():
    # Nothing to find: every descriptor above the first three is a file of this Python.
    held = [os.readlink(f'/proc/self/fd/{f}') for f in os.listdir('/proc/self/fd') if int(f) > 2 and os.path.exists(f'/proc/self/fd/{f}')]
    print('sockets', [h for h in held if h.startswith('socket')], flush=True)
    sys.exit()
# As gui/src/channel.rs: no child gets it.
os.set_inheritable(int(mark), False)
s = socket.socket(fileno=int(mark))
s.settimeout(40)
f = s.makefile('rb')
def ask(n, line):
    s.sendall(f'1 {n} {line}\n'.encode())
def answer(n):
    """The lines for this number, to the empty one."""
    out = []
    while True:
        l = f.readline()
        if not l:
            return out + ['EOF']
        k, rest = l.decode().rstrip('\n').split(' ', 1)
        if int(k) != n:
            others.setdefault(int(k), []).append(rest)
            continue
        if not rest:
            return out
        out.append(rest)
others = {}
if what == 'order':
    for n, line in enumerate(['version', 'list', 'inspect org.example.app', 'sizes org.example.app', 'icon org.example.app', 'protected', 'inspect org.example.none'], 1):
        ask(n, line)
        a = answer(n)
        d = json.loads(a[0])
        print('answer', line, '|', len(a), '|', sorted(d.get('data') or d['error'])[:3], flush=True)
    # Every descriptor goes to this child but the ones that are marked, so this is what the runtime gives.
    held = subprocess.run([sys.executable, '-c', 'import os; print([l for f in os.listdir("/proc/self/fd") if (l := os.readlink("/proc/self/fd/" + f) if os.path.exists("/proc/self/fd/" + f) else "").startswith("socket")])'], capture_output=True, text=True, close_fds=False)
    print('inherited', held.stdout.strip(), flush=True)
    o = subprocess.run(['xdg-open', 'https://example.org/'], capture_output=True, text=True)
    print('address', o.returncode, (o.stdout + o.stderr).strip(), flush=True)
    child = subprocess.run([sys.executable, '-c', f'import os\ntry:\n os.fstat({mark}); print("has it")\nexcept OSError: print("has it not")'], capture_output=True, text=True)
    print('child', child.stdout.strip(), flush=True)
    s.sendall(b'2 50 list\n')
    print('version two', answer(50)[0][:20], flush=True)
elif what == 'start':
    ask(1, 'start org.example.app')
    print('start', answer(1)[-1], flush=True)
elif what == 'twice':
    # The first start waits for the test; the second comes meanwhile, for this app and for another one.
    for n, app in ((1, 'org.example.app'), (2, 'org.example.app'), (3, 'org.example.two')):
        ask(n, 'start ' + app)
        print('n%d' % n, answer(n)[-1], flush=True)
        time.sleep(0.5)
    print('go', flush=True)
    sys.stdin.readline()
    time.sleep(1)
    ask(4, 'start org.example.app')
    print('n4', answer(4)[-1], flush=True)
elif what == 'again':
    for n in (1, 2):
        ask(n, 'start ' + sys.argv[2])
        print('n%d' % n, answer(n)[-1], flush=True)
        time.sleep(2)
elif what == 'long':
    for n, line in enumerate(('list', 'sizes org.example.app', 'version'), 1):
        ask(n, line)
        a = answer(n)
        print(line.split()[0], len(a), len(a[0]) if a else 0, flush=True)
elif what == 'invented':
    for n in range(1, 301):
        ask(n, f'start org.example.x{n}')
        answer(n)
    print('invented done', flush=True)
elif what == 'update':
    ask(1, 'list')
    app = next(a for a in json.loads(answer(1)[0])['data']['apps'] if a['id'] == 'org.example.app')
    ask(2, 'update org.example.app 00:11')
    print('wrong offer', answer(2)[-1], flush=True)
    ask(3, 'update org.example.app ' + app['updates']['offer'])
    print('update', answer(3)[-1], flush=True)
elif what == 'check':
    # A search that waits until it is cancelled; the same app again at once; and one that fails, which may be tried again sooner.
    ask(1, 'cancel')
    print('nothing', answer(1), flush=True)
    ask(2, 'check org.example.app')
    time.sleep(1)
    # One of another app meanwhile, which ends first: the word still reaches the one that goes on.
    ask(6, 'check org.example.two')
    answer(6)
    ask(3, 'cancel')
    answer(3)
    print('cancelled', (others.get(2) or answer(2))[-1], flush=True)
    others.pop(2, None)
    ask(4, 'check org.example.app')
    print('again', answer(4)[-1], flush=True)
    ask(5, 'check org.example.none')
    print('none', answer(5)[-1], flush=True)
elif what == 'ask':
    ask(1, sys.argv[2])
    print('said', answer(1)[-1], flush=True)
elif what == 'search':
    ask(1, 'check org.example.app')
    print('search', answer(1)[-1], flush=True)
elif what == 'force':
    # A search, and then the staged version is asked for with an offer that the list did not give: the test made it.
    ask(1, 'check org.example.app')
    print('check', answer(1)[-1], flush=True)
    print('go', flush=True)
    offer = sys.stdin.readline().strip()
    ask(2, 'list')
    app = next(a for a in json.loads(answer(2)[0])['data']['apps'] if a['id'] == 'org.example.app')
    print('offer', app['updates'].get('offer'), flush=True)
    ask(3, 'update org.example.app ' + offer)
    print('update', answer(3)[-1], flush=True)
elif what == 'hostile':
    line = sys.argv[2].encode().decode('unicode_escape').encode('latin-1')
    s.sendall(line + b'\n')
    ask(9, 'protected')
    print('first', len(answer(9)), 9 in others, sorted(others), flush=True)
    try:
        s.sendall((line + b'\n') * 2)
        ask(10, 'protected')
        print('third', answer(10)[-1], flush=True)
    except OSError as e:
        print('third EOF', flush=True)
elif what == 'many':
    for n in range(1, 31):
        ask(n, 'start org.example.app')
    ends, lines = 0, []
    while ends < 30:
        k, rest = f.readline().decode().rstrip('\n').split(' ', 1)
        ends += not rest
        lines += [rest] if rest else []
    print('many', sum('"started"' in l for l in lines), sum('"busy"' in l or '"opening"' in l for l in lines), flush=True)
elif what == 'silent':
    # It asks and never reads: what it left unread must not hold anybody up.
    try:
        for n in range(1, 4000):
            ask(n, 'list')
    except OSError:
        pass
    print('silent done', flush=True)
elif what == 'leave':
    ask(1, 'update org.example.app ' + sys.argv[2])
    f.readline()  # it began
    print('left', flush=True)
    os._exit(0)
elif what == 'wait':
    ask(1, 'version')
    answer(1)
    print('ready', flush=True)
    print('end', answer(2), flush=True)
'''
APP = '#!/bin/sh\necho started >> "$XDG_DATA_HOME/starts"\nsleep 1\n'


def window(h, *args, cmd=None, ok=True, env=None):
    p = run([cmd or h.dir / '.local/bin' / ID, *args], env or h.env, ok)
    return {l.split(' ', 1)[0]: l.split(' ', 1)[-1] for l in p.stdout.splitlines()}, p


def main():
    if panpak_app.BUILT_WITH.encode() not in (BIN / 'panpak-stub').read_bytes():
        sys.exit(f'{BIN} was not built with the key of this test: see tests/panpak_app.py')
    with tempfile.TemporaryDirectory(prefix='panpak-channel-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        keys = {}
        for name, byte in (('ours', 41), ('other', 42)):
            keys[name] = tmp / f'{name}.key'
            keys[name].write_text((bytes([byte]) * 32).hex() + '\n')
            keys[name].chmod(0o600)
        h = Home(tmp, 'home')

        def pack(key, app=ID, program=WINDOW, **kw):
            return h.pack(keys[key], app, program=program, **kw)

        first = pack('ours')
        h.install(first)
        h.install(pack('other', 'org.example.app', APP))
        starts = h.dir / 'data/panpak/userdata/org.example.app/.local/share/starts'

        out, p = window(h, 'order')
        assert out['mark'].isdigit(), p
        answers = [l.split('|') for l in p.stdout.splitlines() if l.startswith('answer')]
        assert len(answers) == 7 and all(a[1] == ' 1 ' for a in answers), p.stdout
        assert "'apps'" in answers[1][2] and "'class'" in answers[6][2], p.stdout
        # The window marks its channel to be closed in a child: any socket that a child has is one of the start that should not be there.
        assert out['child'] == 'has it not' and out['inherited'] == '[]', p.stdout
        assert out['address'][0] != '0' and 'this app cannot open addresses' in out['address'], p.stdout
        assert '"panpak_json":0' in out['version'], p.stdout
        print('the documents, each with its number; no channel for a child; another version of the contract is refused PASS')

        out, p = window(h, 'start')
        assert '"started"' in out['start'], p
        time.sleep(1.5)
        assert starts.read_text().count('started') == 1
        out, p = window(h, 'many')
        time.sleep(2)
        ran = starts.read_text().count('started')
        many = out['many'].split()
        assert int(many[0]) + int(many[1]) == 30 and ran <= 10 and ran == 1 + int(many[0]), (many, ran)
        print(f'an app is started; of thirty requests at once {many[0]} start it PASS')

        # A start that is not done yet (here it waits for the lock of the copies, as it would for a question) holds up the same app and no other.
        h.install(pack('other', 'org.example.two', APP))
        limits = Path(h.env['XDG_RUNTIME_DIR']) / 'panpak-window'
        (limits / 'starts').unlink()
        copies = isolation.app_runtime_dir(h.env['XDG_RUNTIME_DIR'], 'org.example.app')
        with open(copies / 'lock', 'a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            p = subprocess.Popen([h.dir / '.local/bin' / ID, 'twice'], env=h.env, stdout=subprocess.PIPE, stdin=subprocess.PIPE, text=True)
            said = {}
            for line in p.stdout:
                k, _, rest = line.strip().partition(' ')
                said[k] = rest
                if k == 'go':
                    # The limits are for the person: a second window finds the same app busy.
                    second, _ = window(h, 'start')
                    assert '"opening"' in second['start'], second
                    fcntl.flock(lock, fcntl.LOCK_UN)
                    p.stdin.write('go\n')
                    p.stdin.flush()
        assert p.wait(30) == 0
        assert ['"started"' in said[k] for k in ('n1', 'n2', 'n3', 'n4')] == [True, False, True, True], said
        assert '"opening"' in said['n2'], said
        time.sleep(1.5)
        print('a start that is not done holds up the same app, in a second window too, and no other PASS')

        # As soon as the first copy is in its view the app may be started again, though that copy stays open: nobody that was started with it keeps the lock. The same for an app with
        # full access, which has no view, and for a start that fails before it.
        long = '#!/bin/sh\n(env; ls -l /proc/self/fd) >> "$HOME/seen"\necho started >> "$HOME/starts"\nexec sleep 25\n'
        h.install(pack('other', 'org.example.long', long))
        h.install(pack('other', 'org.example.full', long, more='[permissions]\nhost = "always"\n'))
        run([BIN / 'panpak', 'allow', 'org.example.full'], h.env)
        h.install(pack('other', 'org.example.broken', long))
        record = os.path.realpath(h.dir / 'data/panpak/apps/org.example.broken/current')
        Path(record).rename(record + '.away')
        Path(record).write_bytes(b'not a record')
        counts = {'org.example.long': h.dir / 'data/panpak/userdata/org.example.long/starts', 'org.example.full': h.dir / 'starts', 'org.example.broken': None}
        for app_id, count in counts.items():
            (limits / 'starts').unlink(missing_ok=True)
            out, p = window(h, 'again', app_id)
            assert '"started"' in out['n1'] and '"started"' in out['n2'], (app_id, out)
            with open(limits / f'start-{app_id}') as f:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if count:
                assert count.read_text().count('started') == 2, (app_id, count)
        # Both copies of the app with full access are still open, and never saw the lock.
        seen = (h.dir / 'seen').read_text()
        assert 'PANPAK_START_LOCK' not in seen and 'panpak-window' not in seen, seen
        # Only the value 3 means that descriptor 3 is the lock: with another one it goes to nobody, and the variable is taken away.
        for value in ('7', '1', ''):
            with open(tmp / 'other-lock', 'w') as other:
                fcntl.flock(other, fcntl.LOCK_EX)
                (h.dir / 'seen').unlink()
                code = 'import os, sys; os.dup2(int(sys.argv[1]), 3); os.execv(sys.argv[2], sys.argv[2:])'
                subprocess.run([sys.executable, '-c', code, str(other.fileno()), BIN / 'panpak', 'start', '--json=1', 'org.example.full'], env={**h.env, 'PANPAK_START_LOCK': value},
                               pass_fds=(other.fileno(),), stdin=subprocess.DEVNULL, capture_output=True, timeout=30, check=True)
            time.sleep(2)
            seen = (h.dir / 'seen').read_text()
            assert 'PANPAK_START_LOCK' not in seen and 'other-lock' not in seen, (value, seen)
            with open(tmp / 'other-lock') as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
        print('an app that is open can be started again, in the view, with full access and after a start that failed; the lock reaches no app PASS')

        (limits / 'starts').write_text('')
        before = sorted(f.name for f in limits.iterdir())
        window(h, 'invented')
        assert sorted(f.name for f in limits.iterdir()) == before, 'ids that somebody made up left files'
        ran = starts.read_text().count('started')
        print('three hundred apps that are not there leave nothing PASS')

        for bad in (f'1 1 remove {ID}', '1 1 remove', '1 1 ask-remove org.example.app', '1 1 rollback org.example.app', '1 1 doctor', '1 1 cancel org.example.app', '1 1 check', '1 1 check org.example.app --yes', '1 1 list --yes', '1 1 inspect /etc/passwd', '1 1 inspect -- /etc/passwd',
                    '1 1 update org.example.app', '1 1 update org.example.app --yes', f'1 1 start {ID}', '1 1 link https://example.org/', '1 1', '\\x00\\xff', ''):
            out, p = window(h, 'hostile', bad)
            assert out['first'] == '1 False []' and out['third'] == 'EOF', (bad, p)
        out, p = window(h, 'hostile', 'x' * 5000)
        assert 'EOF' in out['third'], p
        run([BIN / 'panpak', 'inspect', '--json', 'org.example.app'], h.env)
        assert ran == starts.read_text().count('started')
        print('what is not on the list does nothing, and the third time the channel ends PASS')

        # `panpak remove` asks nobody, with `--json` neither: no line of the window reaches it. The `panpak` of the store writes down each command that it gets.
        store_panpak = h.dir / 'data/panpak/bin/panpak'
        real = store_panpak.with_name('panpak.real')
        store_panpak.rename(real)
        store_panpak.write_text(f'#!/bin/sh\nprintf "%s|" "$@" >> {h.dir}/commands\necho >> {h.dir}/commands\nexec {real} "$@"\n')
        store_panpak.chmod(0o755)
        try:
            for bad in ('1 1 remove --json org.example.app', '1 1 remove --json=1 org.example.app', '1 1 remove org.example.app --purge-data', '1 1 --json remove org.example.app', '1 1  remove org.example.app',
                        '1 1 list remove org.example.app', '1 1 list;remove org.example.app', '1 1 protected org.example.app remove', '1 1 inspect remove', '1 1 REMOVE org.example.app',
                        '1 1 list\\r1 2 remove org.example.app', f"1 1 answer {'0' * 32} remove", f"answer {'0' * 32} remove-data", '1 1 answer remove', '1 1 shown', '1 1 protected\\x00remove org.example.app', 'remove --json org.example.app'):
                out, p = window(h, 'hostile', bad)
                assert out['first'] == '1 False []' and out['third'] == 'EOF', (bad, p)
            seen = (h.dir / 'commands').read_text().splitlines()
            assert seen and set(seen) == {'protected|--json=1|'}, seen
            # The request that there is only makes `panpak` ask. (The window of this test does not answer as the one of a question: nothing appears, and nothing is removed.)
            (h.dir / 'commands').unlink()
            out, p = window(h, 'ask', 'remove org.example.app')
            assert 'The confirmation window did not open. Nothing was changed.' in out['said'], p
            seen = (h.dir / 'commands').read_text().splitlines()
            assert seen == ['ask-remove|--json=1|org.example.app|'], seen
        finally:
            store_panpak.unlink()
            real.rename(store_panpak)
        assert os.path.realpath(h.dir / 'data/panpak/apps/org.example.app/current') and (h.dir / 'data/panpak/apps/org.example.app/current').exists()
        print('no line of the window reaches `panpak remove` PASS')

        # A search by hand, with a `panpak` that waits for the word: it gets `check` and nothing else, and a `cancel` of the window reaches it.
        store_panpak = h.dir / 'data/panpak/bin/panpak'
        real = store_panpak.with_name('panpak.real')
        store_panpak.rename(real)
        store_panpak.write_text(f'#!/bin/sh\necho "$*" >> {h.dir}/asked\ncase "$1$3" in checkorg.example.app) ;; *) exec {real} "$@";; esac\n'
                                'read -r word\necho "{\\"said\\": \\"$word\\"}"\n')
        store_panpak.chmod(0o755)
        try:
            out, p = window(h, 'check')
        finally:
            store_panpak.unlink()
            real.rename(store_panpak)
        assert out['nothing'] == '[]' and 'cancel' in out['cancelled'] and '"busy"' in out['again'] and 'E2004' in out['none'], p
        assert (h.dir / 'asked').read_text().count('check --json=1 org.example.app\n') == 1 and not (limits / 'check-org.example.none').exists()
        made = (limits / 'check-org.example.app').stat().st_mtime
        assert time.time() - made < 30, made
        print('a search goes through once in a minute for each app, and the window can stop it PASS')

        # A version that the daily job made ready: the window enters it, and one that goes away meanwhile does not stop it.
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), operations.Server)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        more = f'[update]\nurl = "http://127.0.0.1:{server.server_address[1]}/a.panpak"\n'

        def app():
            d = json.loads(run([BIN / 'panpak', 'list', '--json'], h.env).stdout)
            return next(a for a in d['data']['apps'] if a['id'] == 'org.example.app')

        h.install(pack('other', 'org.example.app', APP, more=more))
        for how in ('update', 'leave'):
            new = pack('other', 'org.example.app', APP, more=more)
            operations.Server.body = new.read_bytes()
            run([BIN / 'panpak', 'background', '--force', '--allow-insecure-http', 'org.example.app'], h.env)
            before = app()
            assert before['updates']['ready'], before
            if how == 'update':
                # One operation that changes something at a time for each person: of any app, whoever asks.
                with open(h.dir / 'data/panpak/locks/front-end.bg', 'a') as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX)
                    for args in (('update', '--json', 'org.example.app'), ('rollback', '--json', 'org.example.app'), ('remove', '--json', 'org.example.two')):
                        last = json.loads(run([BIN / 'panpak', *args], h.env, False).stdout.splitlines()[-1])
                        assert last['error']['class'] == 'busy' and 'another operation of a front end' in last['error']['technical'], last
                    out, p = window(h, 'update')
                    assert '"busy"' in out['update'] and 'another operation of a front end' in out['update'], p
                    # A search that could not begin does not use up the minute: ten seconds later it may be tried again.
                    mark = limits / 'check-org.example.app'
                    mark.unlink(missing_ok=True)
                    out, p = window(h, 'search')
                    age = time.time() - mark.stat().st_mtime
                    assert '"busy"' in out['search'] and 'another operation of a front end' in out['search'] and 49 < age < 60, (age, p)
                    out, p = window(h, 'search')
                    assert 'You just checked' in out['search'], p
                assert app() == before
            out, p = window(h, how, before['updates']['offer'])
            if how == 'update':
                assert '"busy"' in p.stdout.split('wrong offer')[1].splitlines()[0] and '"done"' in out['update'], p
            for _ in range(100):
                if app()['version'] == before['updates']['ready']:
                    break
                time.sleep(0.1)
            assert app()['version'] == before['updates']['ready'], (how, app())
        print('the version that was offered enters, and no other; also when the window goes away; one operation at a time, for the window and any other front end PASS')

        # A hostile window with the automatic updates off: `check` downloads, and an offer that it made up itself does not bring in what may not enter.
        run([BIN / 'panpak', 'config', 'set', 'background.updates', 'off'], h.env)
        appdir = h.dir / 'data/panpak/apps/org.example.app'
        trust = appdir / 'trust'
        store_panpak.rename(real)
        store_panpak.write_text(f'#!/bin/sh\n[ "$1" = check ] && exec {real} check "$2" --allow-insecure-http "$3"\nexec {real} "$@"\n')  # the server of this test has no TLS
        store_panpak.chmod(0o755)

        def force(new, change=None):
            """What `check` and `update` said, and whether another version is in place."""
            operations.Server.body = new.read_bytes()
            (limits / 'check-org.example.app').unlink(missing_ok=True)
            was, kept = os.path.realpath(appdir / 'current'), trust.read_text()
            p = subprocess.Popen([h.dir / '.local/bin' / ID, 'force'], env=h.env, stdout=subprocess.PIPE, stdin=subprocess.PIPE, text=True)
            said = {}
            try:
                for line in p.stdout:
                    k, _, rest = line.strip().partition(' ')
                    said[k] = rest
                    if k == 'go':
                        if change:
                            assert change(kept) != kept
                            trust.write_text(change(kept))
                        said['staged'] = str((appdir / 'pending').is_symlink())
                        records = [Path(os.path.realpath(appdir / n)) for n in ('pending', 'current')]
                        offer = ':'.join(operations.blake3(r.read_bytes()).hex() if r.is_file() else '00' * 32 for r in records)
                        p.stdin.write(offer + '\n')
                        p.stdin.flush()
                assert p.wait(60) == 0
            finally:
                trust.write_text(kept)
            return said, os.path.realpath(appdir / 'current') != was

        def line(name, value):
            return lambda t: ''.join(f'{name}={value}\n' if l.startswith(name + '=') else l for l in t.splitlines(True))

        try:
            # Of another key: nothing is staged. (Nothing was before it either.)
            said, entered = force(pack('ours', 'org.example.app', APP, more=more))
            assert '"class":"trust"' in said['check'] and said['staged'] == 'False' and '"error"' in said['update'] and not entered, said
            said, entered = force(pack('other', 'org.example.app', APP, more=more + '[permissions]\nnetwork = true\n'))
            assert '"unanswered"' in said['check'] and said['staged'] == 'True' and said['offer'] == 'None' and '"unanswered"' in said['update'] and not entered, said
            good = pack('other', 'org.example.app', APP, more=more)
            said, entered = force(good, line('floor', 99))
            assert '"ready"' in said['check'] and '"class":"version"' in said['update'] and not entered, said
            other = next(l for l in (h.dir / f'data/panpak/apps/{ID}/trust').read_text().splitlines() if l.startswith('root='))[5:]
            said, entered = force(good, line('root', other))
            assert '"ready"' in said['check'] and '"class":"trust"' in said['update'] and not entered, said
            # The same version with nothing changed enters: the refusals above are of what was changed. Nobody clicked (THREAT-MODEL.md, KL-50).
            said, entered = force(good)
            assert '"done"' in said['update'] and entered, said
        finally:
            store_panpak.unlink()
            real.rename(store_panpak)
            run([BIN / 'panpak', 'config', 'set', 'background.updates', 'on'], h.env)
        print('a window that makes up its offers: not a version that asks for more, not one below the floor, not one of another key PASS')

        # The process that reads the window ends: the window sees it at once. Nobody can make the channel again.
        p = subprocess.Popen([h.dir / '.local/bin' / ID, 'wait'], env=h.env, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
        while p.stdout.readline().strip() != 'ready':
            pass
        children = subprocess.run(['pgrep', '-P', str(p.pid), '-f', 'panpak-window-reader'], capture_output=True, text=True).stdout.split()
        assert len(children) == 1, children
        status = Path(f'/proc/{children[0]}/status').read_text()
        assert 'Seccomp:\t2' in status and 'NoNewPrivs:\t1' in status, status
        os.kill(int(children[0]), signal.SIGKILL)
        assert p.communicate(timeout=20)[0].strip() == "end ['EOF']" and p.returncode == 0
        print('the process that reads the window has no rights, and its end is the end of the channel PASS')

        # A document of a thousand apps goes through whole; one with no end is cut, which is an answer with nothing in it, and the channel goes on.
        real = h.dir / 'data/panpak/bin/panpak'
        real.rename(real.with_name('panpak.away'))
        real.write_text('#!/bin/sh\ncase "$1" in\nlist) head -c 2500000 /dev/zero | tr "\\0" x; echo ;;\nsizes) head -c 5000000 /dev/zero | tr "\\0" x; echo ;;\n*) echo short ;;\nesac\n')
        real.chmod(0o755)
        out, p = window(h, 'long')
        real.with_name('panpak.away').rename(real)
        assert (out['list'], out['sizes'], out['version']) == ('1 2500000', '0 0', '1 5'), p
        # A command that only reads is ended after a minute, a start or an update never: the alarm that each one finds set.
        real.rename(real.with_name('panpak.away'))
        real.write_text('#!/usr/bin/python3\nimport signal\nprint(signal.alarm(0))\n')
        real.chmod(0o755)
        (limits / 'starts').write_text('')
        read, _ = window(h, 'long')
        start, _ = window(h, 'start')
        real.with_name('panpak.away').rename(real)
        assert read['version'] == '1 2' and start['start'] == '0', (read, start)
        print('a long document goes through, one with no end does not; a command that only reads has a minute PASS')

        began = time.time()
        out, p = window(h, 'silent')
        assert out['silent'] == 'done' and time.time() - began < 30, (time.time() - began, p)
        print('a window that never reads holds up nobody PASS')

        out, p = window(h, cmd=first)
        assert (out['mark'], out['sockets']) == ('copy', '[]'), p
        trust = h.dir / f'data/panpak/apps/{ID}/trust'
        kept = trust.read_text()
        trust.write_text(kept.replace(next(l for l in kept.splitlines() if l.startswith('floor=')), 'floor=99'))
        out, p = window(h)
        assert (out['mark'], out['sockets']) == ('old', '[]'), p
        run([BIN / 'panpak', 'config', 'set', 'background.updates', 'off'], h.env)
        out, p = window(h)
        assert (out['mark'], out['sockets']) == ('old-by-hand', '[]'), p
        run([BIN / 'panpak', 'config', 'set', 'background.updates', 'on'], h.env)
        trust.write_text(kept)
        o = Home(tmp, 'other')
        o.install(o.pack(keys['other'], program=WINDOW))
        theirs = o.dir / f'data/panpak/apps/{ID}/trust'
        for floor in (None, 'floor=99'):
            # With another key it is a copy in protected mode too: a newer Panpak would not help.
            if floor:
                theirs.write_text(theirs.read_text().replace(next(l for l in theirs.read_text().splitlines() if l.startswith('floor=')), floor))
            out, p = window(o)
            assert (out['mark'], out['sockets']) == ('copy', '[]'), (floor, p)
        o = Home(tmp, 'id')
        o.install(o.pack(keys['ours'], 'org.example.app', program=WINDOW))
        out, p = window(o, cmd=o.dir / '.local/bin/org.example.app')
        assert (out['mark'].strip(), out['sockets']) == ('', '[]'), p
        print('no channel from the file, in protected mode, with another key or another id; the window knows which PASS')

        for more in ('host = "always"', 'host = "on-request"', 'network = true'):
            try:
                h.pack(keys['ours'], more=f'[permissions]\n{more}\n')
            except AssertionError as e:
                assert 'never has full access or the internet' in str(e), e
            else:
                sys.exit(f'pack took a window with {more}')
        # The window is updated also by a panpak that it cannot speak with any more; another app is not.
        for app_id, class_ in ((ID, 'busy'), ('org.example.app', 'contract')):
            p = run([BIN / 'panpak', 'update', '--json=2', app_id, '00:11'], h.env, False)
            assert json.loads(p.stdout.splitlines()[-1])['error']['class'] == class_, p.stdout
        print('pack refuses full access and the internet for the window; it can always be updated PASS')


if __name__ == '__main__':
    main()
