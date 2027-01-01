#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The operations of a front end (docs/JSON.md): `update`, `rollback` and `remove` with `--json`, over HTTP. The events, one per line; a cancel; a front end that goes away in the
middle; the version that was offered and no other; the refusals and what the list remembers of them; the new address of the updates. Real binaries (build the release
first), an isolated store, a local server.
"""
import contextlib
import fcntl
import http.server
import json
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'conformance'))
from b3 import blake3  # noqa: E402
import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN, PUBLIC  # noqa: E402

ID = 'org.example.operations'
# The same file in every version.
SHARED = random.Random(1).randbytes(4_000_000)


class Server(http.server.BaseHTTPRequestHandler):
    body, mode, asked, left = b'', 'normal', 0, 0
    held, go = threading.Event(), threading.Event()

    def log_message(self, *a):
        pass

    def do_GET(self):
        Server.asked += 1
        if Server.mode == 'slow':
            time.sleep(0.4)
        if Server.mode == 'hold':
            # This request gets its answer when the test says so.
            Server.held.set()
            Server.go.wait(30)
        if Server.mode == 'missing':
            return self.send_error(404)
        size, m = len(self.body), re.fullmatch(r'bytes=(\d*)-(\d*)', self.headers.get('Range', ''))
        a, b = (int(m[1]), min(int(m[2] or size - 1), size - 1)) if m and m[1] else (max(0, size - int(m[2])) if m else 0, size - 1)
        self.send_response(206 if m else 200)
        if m:
            self.send_header('Content-Range', f'bytes {a}-{b}/{size}')
        self.send_header('Content-Length', str(b - a + 1))
        # This server closes after each answer, and says so: a client that did not know could send its next request into a connection that is just closing.
        self.send_header('Connection', 'close')
        self.end_headers()
        # `cut`: after `left` answers only a part arrives.
        Server.left -= 1
        whole = Server.mode != 'cut' or Server.left >= 0
        try:
            self.wfile.write(self.body[a:b + 1] if whole else self.body[a:a + (b - a) // 2])
        except OSError:
            pass
        if not whole:
            self.close_connection = True


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-operations-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('operations-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C', DBUS_SESSION_BUS_ADDRESS='unix:path=/nonexistent/panpak-test-no-bus')
        for v in ('WAYLAND_DISPLAY', 'DISPLAY', 'LANGUAGE'):
            env.pop(v, None)
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Server)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = server.server_address[1]
        for name, byte in (('secret', 41), ('other', 43)):
            (tmp / f'{name}.key').write_text((bytes([byte]) * 32).hex() + '\n')
            (tmp / f'{name}.key').chmod(0o600)

        def run(*args, ok=True):
            p = subprocess.run([str(BIN / 'panpak'), *map(str, args)], env=env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
            assert ok is None or (p.returncode == 0) == ok, (args, p.stdout, p.stderr)
            return p

        def pack(version, release='', previous=None, key='secret', host='127.0.0.1', extra=''):
            tree = tmp / f'tree-{version}-{key}'
            tree.mkdir()
            (tree / 'hello').write_text(f'#!/bin/sh\necho "{version}"\n')
            (tree / 'hello').chmod(0o755)
            (tree / 'shared').write_bytes(SHARED)
            pin = f'key="ed25519:{PUBLIC}"\n' if key == 'secret' else ''
            (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="Operations"\nversion="{version}"\nentry="hello"\n{release}'
                                              f'[update]\nurl="http://{host}:{port}/remote.panpak"\n{pin}{extra}')
            out = tmp / f'{version}-{key}.panpak'
            run('pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / f'{key}.key', '-o', out, *(('--previous', previous) if previous else ()))
            return out

        def events(p):
            """Every line is a document; the last one, and no other, is the end or an error."""
            lines = [json.loads(x) for x in p.stdout.splitlines()]
            assert lines, p
            for d in lines[:-1]:
                assert d['data']['event'] == 'progress' and d['data']['text'], d
            last = lines[-1]
            assert 'error' in last or last['data']['event'] == 'end', last
            assert ('error' in last) == (p.returncode != 0), (p.returncode, last)
            return [d['data'] for d in lines[:-1]], last

        def update(*offer, ok=True):
            return events(run('update', '--json', '--allow-insecure-http', ID, *offer, ok=ok))

        def app():
            d = json.loads(run('list', '--json').stdout)
            return next(a for a in d['data']['apps'] if a['id'] == ID)

        r1 = pack('1.0')
        r2 = pack('2.0', previous=r1)
        r3 = pack('3.0', previous=r2)
        r4 = pack('4.0', previous=r3)
        moved = pack('5.0', previous=r4, host='localhost')
        fork = pack('2.0b', '[release]\nrevision = 2\n', previous=r1)
        asks = pack('6.0', '[release]\nrevision = 6\n', previous=moved, host='localhost', extra='[permissions]\nnetwork = true\n')
        later = pack('7.0', '[release]\nrevision = 7\n', previous=asks, host='localhost', extra='[permissions]\nnetwork = true\n')
        stranger = pack('9.9', '[release]\nrevision = 9\n', key='other')
        appdir = tmp / 'data/panpak/apps' / ID

        @contextlib.contextmanager
        def open_copy():
            copies = isolation.app_runtime_dir(runtime, ID)
            copies.mkdir(parents=True, exist_ok=True)
            copies.chmod(0o700)
            with open(copies / 'lock', 'a') as copy:
                fcntl.flock(copy, fcntl.LOCK_SH)
                yield

        def serve(p, mode='normal', left=1):
            Server.body, Server.mode, Server.left = Path(p).read_bytes(), mode, left

        run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', r1)

        # 1. The connection stops, before the signature is checked and then after: nothing changes, trying again makes sense, and only a version that was signed is named.
        titles = []
        for left in range(1, 9):
            serve(r2, 'cut', left)
            steps, last = update(ok=False)
            e = last['error']
            assert (e['class'], e['retry']) == ('network', True), e
            assert e['text'] == 'The connection was interrupted. Version 1.0 stays.', e
            titles.append(e['title'])
            if steps[-1]['phase'] == 'download':
                break
        assert titles[0] == 'The update failed' and titles[-1] == 'The update to 2.0 failed', titles
        assert app()['version'] == '1.0' and app()['updates']['refused'] is None
        print('a connection that stops PASS')

        # 2. A cancel while it downloads: nothing changes, and it is not an error.
        serve(r2, 'slow')
        p = subprocess.Popen([BIN / 'panpak', 'update', '--json', '--allow-insecure-http', ID], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        for line in p.stdout:
            d = json.loads(line)['data']
            assert d['event'] == 'progress' and d['cancellable'], d
            if d['phase'] == 'download':
                break
        p.stdin.write('cancel\n')
        p.stdin.flush()
        last = json.loads(p.stdout.read().splitlines()[-1])
        assert p.wait(30) == 0 and last['data']['result'] == 'cancelled', last
        assert app()['version'] == '1.0' and app()['updates']['ready'] is None
        # And one asked for while it is prepared: that step waits for the lock of the app, which is held here until the request is there. Without what the first try left,
        # so that there is a slow download in which the lock is taken.
        shutil.rmtree(tmp / 'data/panpak/staging' / ID, ignore_errors=True)
        with open(tmp / 'data/panpak/locks' / f'{ID}.lock') as lock:
            p = subprocess.Popen([BIN / 'panpak', 'update', '--json', '--allow-insecure-http', ID], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            seen = []
            for line in p.stdout:
                d = json.loads(line)['data']
                assert d['event'] == 'progress' and d['cancellable'], d
                if d['phase'] == 'download' and 'download' not in seen:
                    fcntl.flock(lock, fcntl.LOCK_EX)
                seen.append(d['phase'])
                if d['phase'] == 'prepare':
                    break
            p.stdin.write('cancel\n')
            p.stdin.flush()
            time.sleep(0.5)
            assert p.poll() is None, 'it waits for the lock'
        last = json.loads(p.stdout.read().splitlines()[-1])
        assert p.wait(30) == 0 and last['data']['result'] == 'cancelled', last
        assert app()['version'] == '1.0' and app()['updates']['ready'] is None and not (appdir / 'pending').is_symlink()
        print('a cancel PASS')

        # 3. The same update, whole: the steps in their order, the numbers of the download never go back.
        serve(r2)
        steps, last = update()
        phases = list(dict.fromkeys(s['phase'] for s in steps))
        assert phases == ['check', 'download', 'prepare', 'apply'], phases
        done = [s['done'] for s in steps if s.get('done') is not None]
        assert done == sorted(done), done
        assert not steps[-1]['cancellable'], steps
        assert last['data']['result'] == 'done' and last['data']['text'] == 'Operations was updated to version 2.0.', last
        assert app()['version'] == '2.0'
        _, last = update()
        assert last['data']['result'] == 'done' and last['data']['text'] == 'Operations is up to date.', last
        print('an update and its steps PASS')

        # 4. A package of another key, and one that does not continue the installed version: refused, without the number of a file that nobody signed; the list remembers it
        # until a check ends well.
        for package, cls, text in ((stranger, 'trust', 'It is not signed by the author of Operations. Version 2.0 stays.'),
                                   (fork, 'version', 'It does not follow on from the version that you have. Version 2.0 stays.')):
            serve(package)
            _, last = update(ok=False)
            e = last['error']
            assert (e['class'], e['retry'], e['text']) == (cls, False, text) and e['detail'], e
            assert '9.9' not in json.dumps(last), last
            a = app()
            assert a['version'] == '2.0' and a['updates']['refused']['text'] == text and a['updates']['refused']['title'] == 'Update refused', a
            assert a['lines'][0]['key'] == 'refused' and a['updates']['state'] == 'unknown' and 'up to date' not in a['version_text'], a
            # No network is no news: the refusal is still there.
            Server.mode, Server.left = 'cut', 0
            update(ok=False)
            assert app()['updates']['refused'] is not None
        # A check at the terminal that ends well counts too.
        serve(r2)
        run('update', '--allow-insecure-http', ID)
        assert app()['updates']['refused'] is None

        # The daily job starts while the person updates at the terminal, and waits for that; its own check then finds no network. The refusal that the update forgot does not
        # come back with what the job had read before.
        asked = Server.asked
        run('update', '--allow-insecure-http', ID)
        answers = Server.asked - asked
        serve(stranger)
        update(ok=False)
        assert app()['updates']['refused'] is not None
        serve(r2, 'hold')
        terminal = subprocess.Popen([BIN / 'panpak', 'update', '--allow-insecure-http', ID], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        assert Server.held.wait(30)
        job = subprocess.Popen([BIN / 'panpak', 'background', '--force', '--allow-insecure-http', ID], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        time.sleep(1)
        assert job.poll() is None, 'it waits for the lock of the app'
        # The terminal gets its answers, and the job none.
        Server.mode, Server.left = 'cut', answers
        Server.go.set()
        assert terminal.wait(30) == 0
        _, said = job.communicate(timeout=30)
        assert 'the check for an update of' in said and 'failed' in said, said
        assert app()['updates']['refused'] is None, 'the refusal came back'
        print('a refusal that was forgotten PASS')

        # Troubles of this computer: no package was refused, and it is not the connection.
        trust = (appdir / 'trust').read_bytes()
        (appdir / 'trust').write_text('format=1\n')
        _, last = update(ok=False)
        (appdir / 'trust').write_bytes(trust)
        e = last['error']
        assert (e['code'], e['title']) == ('PANPAK-E1004', 'Operations cannot be updated') and 'can no longer check who the author' in e['text'], e
        assert e['retry'] is False and 'the record of the author' in e['technical'], e
        assert app()['updates']['refused'] is None
        serve(r3)
        staging = tmp / 'data/panpak/staging' / ID
        assert not staging.exists()
        staging.parent.mkdir(exist_ok=True)
        staging.write_text('')
        _, last = update(ok=False)
        staging.unlink()
        e = last['error']
        assert e['class'] != 'network' and not e['retry'] and app()['version'] == '2.0', e
        assert (e['title'], e['text']) == ('The update to 3.0 failed', 'Version 2.0 stays.') and 'Not a directory' in e['technical'], e
        # A server that does not have the file.
        Server.mode = 'missing'
        _, last = update(ok=False)
        e = last['error']
        assert (e['title'], e['text']) == ('The update failed', 'Version 2.0 stays.') and '404' in e['technical'] and not e['retry'], e
        print('the refusals and what is not one PASS')

        # 5. The front end goes away in the middle: the update goes on to its end.
        serve(r3, 'slow')
        p = subprocess.Popen([BIN / 'panpak', 'update', '--json', '--allow-insecure-http', ID], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        p.stdout.readline()
        for f in (p.stdin, p.stdout, p.stderr):
            f.close()
        p.wait(60)
        assert app()['version'] == '3.0', app()
        print('a front end that goes away PASS')

        # 6. A version that the daily job made ready: only the offer of the list enters, with no network.
        serve(r4)
        run('background', '--force', '--allow-insecure-http', ID)
        a = app()
        offer = a['updates']['offer']
        assert a['updates']['ready'] == '4.0' and offer, a
        _, last = update('0' * 64 + ':' + '0' * 64, ok=False)
        assert last['error']['class'] == 'busy' and app()['version'] == '3.0', last
        asked = Server.asked
        steps, last = update(offer)
        assert last['data']['result'] == 'done' and app()['version'] == '4.0' and Server.asked == asked, last
        assert app()['updates']['offer'] is None
        # The same button pressed again: it is already there.
        _, last = update(offer)
        assert last['data']['result'] == 'done' and app()['version'] == '4.0', last
        print('the version that was offered PASS')

        # 7. The updates come from another address: said with the one of before.
        assert app()['updates']['changes'] == []
        serve(moved)
        _, last = update()
        assert last['data']['result'] == 'done' and app()['version'] == '5.0', (last, (appdir / 'trust').read_text())
        changes = app()['updates']['changes']
        assert [c['key'] for c in changes] == ['host'] and 'from localhost.' in changes[0]['text'] and 'from 127.0.0.1.' in changes[0]['text'], changes
        # Back to the address of before, and forward again. Two versions share most of their files, which count once.
        events(run('rollback', '--json', ID))
        assert app()['version'] == '4.0' and app()['updates']['changes'] == []
        events(run('rollback', '--json', ID))
        assert app()['version'] == '5.0'
        sizes = json.loads(run('sizes', '--json', ID).stdout)['data']
        assert len(SHARED) < sizes['app']['bytes'] < 2 * len(SHARED) and sizes['app']['text'].endswith('B') and set(sizes) == {'app', 'data', 'cache'}, sizes
        print('a new address PASS')

        # 8. A new permission waits for the person: nothing enters.
        serve(asks)
        _, last = update()
        assert last['data']['result'] == 'unanswered' and app()['version'] == '5.0' and app()['updates']['offer'] is None, last
        # An open copy (its lock): the person says yes, and the version waits for the end of the copy. With no copy open it enters, and is not said to wait.
        with open_copy():
            run('update', '--accept-new-permissions', '--allow-insecure-http', ID)
            _, last = update()
            assert last['data']['result'] == 'staged' and app()['version'] == '5.0', last
            for args in (('rollback', '--json', ID), ('remove', '--json', ID)):
                _, last = events(run(*args, ok=False))
                assert last['error']['class'] == 'busy' and app()['version'] == '5.0', last
                e = last['error']
                assert e['title'] == ('Operations could not go back to the previous version' if args[0] == 'rollback' else 'Operations was not removed') and 'lose' in e['text'], e
        _, last = update()
        assert last['data']['result'] == 'done' and app()['version'] == '6.0', last
        # A version that asks for nothing more than 6.0 is ready; then the person goes back to 5.0, and over that one it does ask.
        serve(later)
        run('background', '--force', '--allow-insecure-http', ID)
        assert app()['updates']['state'] == 'ready', app()
        ready = app()['updates']['offer'].split(':')[0]
        events(run('rollback', '--json', ID))
        a = app()
        assert a['version'] == '5.0' and a['updates']['state'] == 'waits_for_you' and a['updates']['offer'] is None, a
        _, last = update()
        assert last['data']['result'] == 'unanswered' and app()['version'] == '5.0', last
        # The list makes no offer of it. A front end that makes one up, from what it saw and the version that is installed, gets the same answer.
        made_up = f"{ready}:{blake3((tmp / 'data/panpak/apps' / ID / 'current').read_bytes()).hex()}"
        _, last = update(made_up)
        assert last['data']['result'] == 'unanswered' and app()['version'] == '5.0', last
        print('a question that nobody answered PASS')

        # 9. Back, and away: the data stays. No option answers in the place of the person.
        for args in (('update', '--json', '--yes', ID), ('remove', '--json', '--purge-data', ID), ('rollback', '--json', '--yes', ID)):
            p = run(*args, ok=False)
            assert json.loads(p.stdout)['error']['code'] == 'PANPAK-E5012', p.stdout
        _, last = events(run('rollback', '--json', ID))
        assert last['data']['result'] == 'done' and '6.0' in last['data']['text'] and app()['version'] == '6.0', last
        _, last = events(run('remove', '--json', ID))
        assert last['data']['result'] == 'done' and last['data']['text'] == 'You removed Operations. Its data stays on this computer.', last
        assert not (appdir / 'current').exists()
        _, last = events(run('remove', '--json', ID + 'x', ok=False))
        assert last['error']['class'] == 'not_installed', last
        assert last['error']['text'] == 'The app is not installed on this computer.' and last['error']['title'], last
        print('back and away PASS')

        # 10. A search by hand: it downloads the new version and does not put it in place.
        def check(ok=True):
            return events(run('check', '--json', '--allow-insecure-http', ID, ok=ok))

        def start():
            p = subprocess.run([str(tmp / 'data/panpak/bin/panpak-stub'), 'run', str(appdir / 'current')], env=dict(env, PANPAK_NO_BACKGROUND='1'), capture_output=True, text=True, timeout=30)
            # The version, which the app says last: a note on the menu entry can come before it.
            return p.stdout.strip().splitlines()[-1] if p.stdout.strip() else ''

        run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', r1)
        serve(r1)
        assert check()[1]['data']['result'] == 'current'
        serve(r2)
        said, last = check()
        assert last['data'] == {'event': 'end', 'result': 'ready', 'text': 'Version 2.0 is ready'}, last
        assert any(e['phase'] == 'download' and e.get('version') == '2.0' and e['done'] <= e['total'] for e in said if 'total' in e), said
        a = app()
        assert (a['version'], a['updates']['now'], a['updates']['text']) == ('1.0', True, 'Version 2.0 is ready'), a
        # The automatic updates are on: the next start brings it, as any other.
        assert start() == '2.0'
        # A server that says nothing: a short wait, and trying again makes sense.
        serve(r3, 'hold')
        Server.held.clear(), Server.go.clear()
        began = time.time()
        _, last = check(ok=False)
        Server.go.set()
        assert last['error']['title'] == 'The check failed' and last['error']['class'] in ('network', 'offline') and last['error']['retry'] and time.time() - began < 15, (last, time.time() - began)
        # With the automatic updates off what was looked for by hand enters only by hand: not at a start, not when the app ends, whatever the list says meanwhile.
        run('config', 'set', 'background.updates', 'off')
        serve(r3)
        assert check()[1]['data']['result'] == 'ready'
        assert start() == '2.0' and start() == '2.0'
        run('background', '--exit', ID)
        a = app()
        assert (a['version'], a['updates']['now'], a['updates']['text']) == ('2.0', True, 'Version 3.0 is ready'), a
        # With the app open too: the next start would not bring it in.
        with open_copy():
            a = app()
            assert (a['updates']['now'], a['updates']['text']) == (True, 'Version 3.0 is ready'), a
        _, last = update(app()['updates']['offer'])
        assert last['data']['result'] == 'done' and app()['version'] == '3.0' and start() == '3.0', last
        # A click with a copy open: the person asked for it, so it enters when the copy is closed. Also in the terminal.
        for version, by in ((r4, 'window'), (moved, 'terminal')):
            serve(version)
            check()
            with open_copy():
                if by == 'window':
                    _, last = update(app()['updates']['offer'])
                    assert last['data']['result'] == 'staged', last
                    a = app()
                    assert (a['version'], a['updates']['now'], a['updates']['text']) == ('3.0', False, 'Version 4.0 starts the next time you open the app'), a
                else:
                    run('update', '--allow-insecure-http', ID)
            assert start() == version.name.split('-')[0], by
        # An address that is not there any more is said as for an update.
        serve(r1, 'missing')
        _, last = check(ok=False)
        assert last['error']['title'] and last['error']['text'] == 'Version 5.0 stays.' and last['error']['class'] == 'internal', last
        run('install', '--yes', '--allow-downgrade', '--runtime', BIN / 'panpak-stub', r3)
        # The same in protected mode: the floor of the author is the version that was found.
        trust = appdir / 'trust'
        kept = trust.read_text()
        floor = next(l for l in kept.splitlines() if l.startswith('floor='))
        trust.write_text(kept.replace(floor, 'floor=4'))
        serve(r4)
        check()
        must = lambda: [l['text'] for l in app()['lines'] if l['key'] == 'must_update']
        with open_copy():
            a = app()
            assert a['updates']['now'] and must() == ['Needs to be updated.'] and 'internet' not in a['updates']['why'], a
            _, last = update(a['updates']['offer'])
            assert last['data']['result'] == 'staged', last
            assert not app()['updates']['now'] and must() == ['Needs to be updated. Close it and open it again.'], app()
        assert start() == '4.0' and must() == []
        trust.write_text(trust.read_text().replace('floor=4', floor))
        run('install', '--yes', '--allow-downgrade', '--runtime', BIN / 'panpak-stub', r3)
        # On again before that click: it is one like any other.
        serve(r4)
        check()
        run('config', 'set', 'background.updates', 'on')
        assert start() == '4.0'
        print('a search by hand PASS')
        server.shutdown()


if __name__ == '__main__':
    main()
