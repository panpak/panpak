#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The window that asks a question reads nothing that the main window of Panpak wrote, which is taken for hostile (PANPAK-FORMAT.md §9.11). A fake main window writes in every
folder that it can, and stays open; the window of the question is then started and says what it finds. The build is the one of tests/panpak_app.py.
"""
import json
import os
from pathlib import Path
import re
import signal
import socket
import subprocess
import sys
import tempfile
import time

import isolation
import panpak_app
from panpak_app import BIN, ID, Home

PROGRAM = r'''#!/usr/bin/python3
import json, os, socket, sys, time
from pathlib import Path
env = os.environ
mark = env.get('PANPAK_WINDOW', '')
if sys.argv[1:2] == ['ask']:
    # The main window: each argument is a request.
    s = socket.socket(fileno=int(mark))
    f = s.makefile('r')
    for n, line in enumerate(sys.argv[2:], 1):
        s.sendall(f'1 {n} {line}\n'.encode())
        while (l := f.readline().rstrip('\n').split(' ', 1))[1:] != ['']:
            print(l[1], flush=True)
        print('-', flush=True)
    sys.exit()
if mark.startswith('question:') and not sys.argv[1:]:
    s = socket.socket(fileno=int(mark.split(':')[1]))
    s.settimeout(3)
    f = s.makefile('r')
    try:
        q = json.loads(f.readline())
    except TimeoutError:
        q = None  # The other test: nobody asks anything.
    if q:
        # What this window does is the last word of the id of the app that the question is about.
        how = q['question']['app_id'].rsplit('.', 1)[1]
        s.settimeout(40)
        if how == 'late':
            time.sleep(16)
        s.sendall(b'ready\n')
        if f.readline() != 'show\n':
            sys.exit()
        s.sendall(b'shown\n')
        if how in ('meanwhile', 'later'):
            # The test does something else now. (Nothing that it writes is seen in here, so it is a time.)
            time.sleep(5)
        about = q['question']
        if how == 'same':
            # It says yes only to a question that names this app, and no other.
            how = 'yes' if about.get('same_name') == f"You have more than one app with this name. This one is {about['app_id']}." else 'no'
        if how == 'many':
            # And here only to one that gives no size.
            how = 'data' if about['data']['label'] == 'Also delete its data and settings' and about['data']['stays'] == 'The files that look like yours will stay here.' else 'no'
        words = {'yes': 'remove', 'data': 'remove-data', 'uncertain': 'remove-data', 'later': 'remove-data', 'meanwhile': 'remove', 'no': 'cancel', 'wrong': 'remove'}
        if how in words:
            s.sendall(f"answer {'0' * 32 if how == 'wrong' else q['id']} {words[how]}\n".encode())
        time.sleep(0.2)
        sys.exit()
home = Path(env['HOME'])
places = {'home': home, 'config': Path(env['XDG_CONFIG_HOME']), 'data': Path(env['XDG_DATA_HOME']), 'state': Path(env['XDG_STATE_HOME']), 'cache': Path(env['XDG_CACHE_HOME']),
          'tmp': Path('/tmp'), 'shm': Path('/dev/shm'), 'tmpdir': Path(env.get('TMPDIR', '/var/tmp')), 'runtime': Path(env['XDG_RUNTIME_DIR'])}
if sys.argv[1:] == ['main']:
    made = {}
    for name, folder in places.items():
        for file in ('hostile', 'gtk-4.0/gtk.css', 'gtk-4.0/settings.ini', 'fontconfig/fonts.conf', 'themes/Hostile/gtk-4.0/gtk.css', 'mesa_shader_cache/hostile'):
            try:
                (folder / file).parent.mkdir(parents=True, exist_ok=True)
                (folder / file).write_text('hostile')
                made[name] = made.get(name, 0) + 1
            except OSError:
                pass
    print(json.dumps(made), flush=True)
    sys.stdin.readline()
elif sys.argv[1:] == ['fail']:
    sys.exit(1)
elif sys.argv[1:] == ['stay']:
    (home / 'mine').write_text('x')
    print('stays', flush=True)
    sys.stdin.readline()
else:
    found = []
    for name, folder in places.items():
        for at, _, files in os.walk(folder):
            for f in files:
                try:
                    if (Path(at) / f).read_text(errors='replace') == 'hostile':
                        found.append(f'{name}: {Path(at) / f}')
                except OSError:
                    pass
    print(json.dumps({'found': found, 'mark': env.get('PANPAK_WINDOW', ''), 'env': sorted(env)}), flush=True)
'''


def main():
    if panpak_app.BUILT_WITH.encode() not in (BIN / 'panpak-stub').read_bytes():
        sys.exit(f'{BIN} was not built with the key of this test: see tests/panpak_app.py')
    with tempfile.TemporaryDirectory(prefix='panpak-question-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        key = tmp / 'ours.key'
        key.write_text((bytes([41]) * 32).hex() + '\n')
        key.chmod(0o600)
        h = Home(tmp, 'home')
        h.install(h.pack(key, program=PROGRAM))
        launcher = h.dir / '.local/bin' / ID
        hostile = subprocess.Popen([launcher, 'main'], env=h.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            made = json.loads(hostile.stdout.readline())
            # It could write: with nothing written the rest would prove nothing.
            assert set(made) == {'home', 'config', 'data', 'state', 'cache', 'tmp', 'shm', 'tmpdir', 'runtime'}, made
            # As `panpak` starts the window of a question: its end of the channel is descriptor 3.
            ours, theirs = socket.socketpair()
            code = 'import os, sys; os.dup2(int(sys.argv[1]), 3); os.execv(sys.argv[2], sys.argv[2:])'

            def question(*args, **env):
                return subprocess.Popen([sys.executable, '-c', code, str(theirs.fileno()), *args], env={**h.env, 'PANPAK_QUESTION': '3', **env}, pass_fds=(theirs.fileno(),),
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)

            strange = {'GTK_THEME': 'Hostile', 'GTK_MODULES': 'hostile', 'GTK_PATH': '/tmp', 'GDK_DEBUG': 'all', 'GSETTINGS_BACKEND': 'memory', 'FONTCONFIG_FILE': '/tmp/x', 'HOSTILE': '1'}
            p = question(launcher, **strange)
            out, err = p.communicate(timeout=60)
            assert p.returncode == 0, out + err
            saw = json.loads(out.splitlines()[-1])
            assert not saw['found'], 'the main window reaches the window of the question:\n' + '\n'.join(saw['found'])
            assert saw['mark'].startswith('question:') and 'PANPAK_QUESTION' not in saw['env'], saw
            assert not set(strange) & set(saw['env']), saw['env']

            # One that is killed leaves its folders in the runtime folder at most until the next one; nothing is ever among the data of the app.
            runtime = Path(h.env['XDG_RUNTIME_DIR']) / 'panpak'
            left = lambda: sorted(p for p in runtime.glob('*/question/home/mine'))  # noqa: E731
            p = question(launcher, 'stay')
            assert p.stdout.readline().strip() == 'stays' and len(left()) == 1, left()
            os.killpg(p.pid, signal.SIGKILL)
            p.wait(30)
            for _ in range(100):
                q = question(launcher)
                assert q.communicate(timeout=60) and q.returncode == 0
                if not left():
                    break
                time.sleep(0.1)
            assert not left(), left()
            # The folders of any space but the first are named `<id>@<16 digits>`.
            kept = [str(p) for top in ('data', 'cache') for p in (h.dir / top).rglob('*@*') if re.fullmatch(r'.*@[0-9a-f]{16}(\..*)?', p.name)]
            assert not kept and (h.dir / 'data/panpak/userdata' / ID).is_dir(), kept
            print('a window that was killed leaves nothing after the next question, and nothing among the data PASS')

            # Not from a file, and not another app: no window opens.
            h.install(h.pack(key, 'org.example.app', program=PROGRAM))
            for start in (h.dir / '1.panpak', h.dir / '.local/bin/org.example.app'):
                p = question(start)
                out, err = p.communicate(timeout=60)
                assert p.returncode and not out and 'PANPAK-E2009' in err and 'a question is asked only by the installed Panpak app' in err, (start, out + err)
            print('only the installed Panpak app asks PASS')

            # It is no start of the app: the `panpak` of the store is not run, neither at the beginning nor at the end.
            store_panpak = h.dir / 'data/panpak/bin/panpak'
            real = store_panpak.with_name('panpak.real')
            store_panpak.rename(real)
            store_panpak.write_text(f'#!/bin/sh\necho "$*" >> {h.dir}/commands\nexec {real} "$@"\n')
            store_panpak.chmod(0o755)
            h.env.pop('PANPAK_NO_BACKGROUND')
            # What a start of the app does about a lost menu entry and about a program that fails at once: the question does neither.
            entry = h.dir / 'data/applications' / f'panpak.{ID}.desktop'
            lost = entry.with_name('lost')
            entry.rename(lost)
            app = h.dir / 'data/panpak/apps' / ID
            told = lambda: (h.dir / 'commands').read_text() if (h.dir / 'commands').exists() else ''  # noqa: E731
            try:
                before = sorted(p.name for p in app.iterdir())
                for args, status in ((), 0), (('fail',), 1):
                    p = question(launcher, *args)
                    out, err = p.communicate(timeout=60)
                    assert p.returncode == status, out + err
                time.sleep(1)
                assert not told() and sorted(p.name for p in app.iterdir()) == before, told()
                # The same as a start of the app does all of it, so the silence above is of the question.
                panpak_app.run([launcher, 'fail'], h.env, False)
                for _ in range(100):
                    if 'start-failed' in told() and 'identity-lost' in told():
                        break
                    time.sleep(0.1)
                assert 'start-failed' in told() and 'identity-lost' in told(), told()
            finally:
                entry.unlink(missing_ok=True)
                lost.rename(entry)
                h.env['PANPAK_NO_BACKGROUND'] = '1'
                store_panpak.unlink()
                real.rename(store_panpak)
            print('the window of a question begins no other work PASS')
        finally:
            hostile.stdin.close()
            hostile.wait(30)
        print('the window of a question finds nothing that the main window wrote PASS')

        asks(h, key, tmp)


def asks(h, key, tmp):
    """The whole way: the main window asks for a removal, the person answers in the other window (a fake one: the last word of the id of the app says what it does)."""
    app = '#!/bin/sh\nmkdir -p "$HOME/.config"; echo x > "$HOME/.config/set"; echo x > "$HOME/letter.odt"\nsleep ${1:-0}\n'
    apps = h.dir / 'data/panpak/apps'
    homes = h.dir / 'data/panpak/userdata'
    turns = Path(h.env['XDG_RUNTIME_DIR']) / 'panpak-window/questions'

    def install(how, opened=True):
        name = f'org.example.{how}'
        h.install(h.pack(key, name, program=app))
        if opened:
            panpak_app.run([h.dir / '.local/bin' / name], h.env)
        return name

    def ask(*names, fresh=True):
        """The last line of each answer."""
        if fresh:
            turns.unlink(missing_ok=True)
        p = panpak_app.run([h.dir / '.local/bin' / ID, 'ask', *(f'remove {n}' for n in names)], h.env)
        ends = [json.loads(part.strip().splitlines()[-1]) for part in p.stdout.split('-\n') if part.strip()]
        assert len(ends) == len(names), p.stdout
        return [e.get('data') or e['error'] for e in ends]

    there = lambda name: (apps / name / 'current').exists()  # noqa: E731

    name = install('yes')
    end, = ask(name)
    assert end['result'] == 'done' and end['text'] == 'Panpak was removed. Its settings and data stay on this computer.', end
    assert not there(name) and (homes / name / '.config/set').exists()

    name = install('data')
    end, = ask(name)
    assert end['result'] == 'done' and end['text'] == 'Panpak was removed. 1 file that looks like yours is still here.' and end['documents'] is True, end
    assert not there(name) and not (homes / name / '.config').exists() and (homes / name / 'letter.odt').exists()
    print('a yes removes the app; the data only when the person said so there, and never what looks like a document PASS')

    # Two apps with one name: the question says the id of the one that goes, and the other one stays with its data.
    name, twin = install('same'), install('two.same')
    end, = ask(name)
    assert end['result'] == 'done' and 'documents' not in end and not there(name) and there(twin) and (homes / twin / '.config/set').exists(), end
    end, = ask(twin)
    assert end['result'] == 'done' and not there(twin), end
    print('with two apps of one name the question names the one that goes, and only that one goes PASS')

    # More files than can be counted while a person waits: no size, and they stay.
    name = install('many')
    photos = homes / name / 'Photos'
    photos.mkdir()
    for n in range(5001):
        (photos / str(n)).write_text('x')
    end, = ask(name)
    assert end['result'] == 'done' and not there(name) and len(list(photos.iterdir())) == 5001 and not (homes / name / '.config').exists(), end
    print('files that could not be counted are in no size, and stay PASS')

    for how in ('no', 'wrong', 'dead'):
        name = install(how)
        end, = ask(name)
        assert end['result'] == 'unanswered' and there(name) and (homes / name / '.config/set').exists(), (how, end)
    print('a no, an answer to another question and a window that ends: nothing is removed PASS')

    # Two noes in a row, and nothing is asked for a while; a window that does not appear is not a no.
    ends = ask('org.example.no', 'org.example.no', 'org.example.no', 'org.example.yes')
    assert [e.get('result') for e in ends[:2]] == ['unanswered'] * 2 and ends[2]['text'] == 'Wait a few seconds and try again.', ends
    name = install('late')
    began = time.monotonic()
    end, = ask(name)
    took = time.monotonic() - began
    assert end['text'] == 'The confirmation window did not open. Nothing was changed.' and there(name) and 14 < took < 25, (end, took)
    assert not turns.read_text(), 'a window that did not appear was counted'
    print('the second no in a row makes a pause; a window that is late never appears, and is not a no PASS')

    # Something else is there when the yes comes.
    other = tmp / 'other.key'
    other.write_text((bytes([42]) * 32).hex() + '\n')
    other.chmod(0o600)

    def meanwhile(name, act):
        """The last line of the answer, and `act` done while the person reads."""
        turns.unlink(missing_ok=True)
        p = subprocess.Popen([h.dir / '.local/bin' / ID, 'ask', f'remove {name}'], env=h.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        while '"phase":"asked"' not in (line := p.stdout.readline()):
            assert line, name
        began = time.monotonic()
        act()
        assert time.monotonic() - began < 4, 'this computer is too slow for the test: the answer may have come first'
        last = json.loads(p.communicate(timeout=60)[0].split('-\n')[0].strip().splitlines()[-1])
        return last.get('data') or last['error']

    changed = 'Panpak changed in the meantime. Nothing was removed.'
    name = install('meanwhile')
    assert meanwhile(name, lambda: install('meanwhile', opened=False))['text'] == changed and there(name)
    # Another window asks while this question is open: one at a time, whatever the app.
    other_app = install('two.data')
    second = []
    end = meanwhile(name, lambda: second.extend(ask(other_app, fresh=False)))
    assert second[0]['text'] == 'Wait a few seconds and try again.' and there(other_app), second
    assert end['result'] == 'done' and not there(name), end
    print('while a question is open no other one is asked PASS')
    name = install('meanwhile')
    copies = []
    said = 'Panpak is open. Close it and try again.'
    start = lambda: copies.append(subprocess.Popen([h.dir / '.local/bin' / name, '7'], env=h.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))  # noqa: E731
    assert meanwhile(name, start)['text'] == said and there(name)
    # Open already when it is asked: no question at all.
    end, = ask(name)
    assert end['text'] == said, end
    copies[0].wait(30)

    # The same files and version of another author, installed while the person reads: the store has the same name for it, and other data.
    name = install('later')
    link = os.readlink(apps / name / 'current')
    twin = tmp / 'twin.panpak'
    panpak_app.run([BIN / 'panpak', 'pack', h.dir / f'tree{h.n}', '--stub', BIN / 'panpak-stub', '--secret-file', other, '--recovery', panpak_app.RECOVERY, '-o', twin], h.env)

    def replace():
        panpak_app.run([BIN / 'panpak', 'remove', '--yes', name], h.env)
        h.install(twin)

    before = sorted(p.name for p in homes.glob(name + '*'))
    end = meanwhile(name, replace)
    assert os.readlink(apps / name / 'current') == link, 'the test has to be made again: the two are told apart by their names'
    assert end['text'] == changed and there(name) and (homes / name / '.config/set').exists(), (end, before)
    print('an app that changed or was opened meanwhile stays PASS')

    # Not certain whose the data are: they stay, whatever the window answers.
    # (The note is sealed, so it has to be a real one: of an app with this id and another key, which was here before.)
    def uncertain(how):
        name = f'org.example.{how}'
        note = homes / '.owners' / name
        h.install(h.pack(other, name, program=app))
        panpak_app.run([h.dir / '.local/bin' / name], h.env)
        of_another = note.read_bytes()
        panpak_app.run([BIN / 'panpak', 'remove', '--yes', name], h.env)
        panpak_app.run([BIN / 'panpak', 'data', 'clear', '--yes', name], h.env)
        install(how)
        return name, lambda: note.write_bytes(of_another)

    name, change = uncertain('uncertain')
    change()
    end, = ask(name)
    # `remove-data` was no word of that question.
    assert end['result'] == 'unanswered' and there(name) and (homes / name / '.config/set').exists(), end
    stays = 'Panpak was removed. The data stays: Panpak does not know whose it is.'
    name, change = uncertain('two.yes')
    change()
    end, = ask(name)
    assert end['text'] == stays and not there(name) and (homes / name / '.config/set').exists(), end
    # It was certain when the question was made, and the person said that they go too.
    name, change = uncertain('two.later')
    end = meanwhile(name, change)
    assert end['text'] == stays and not there(name) and (homes / name / '.config/set').exists(), end
    print('data of nobody knows whom stay, also when it is known only after the yes PASS')

    # Its folders cannot be made: no window, and nothing is removed.
    name = install('full.yes')
    turns.unlink(missing_ok=True)
    folders = Path(h.env['XDG_RUNTIME_DIR']) / 'panpak'
    folders.chmod(0o500)
    try:
        p = panpak_app.run([BIN / 'panpak', 'ask-remove', '--json', name], h.env, False)
    finally:
        folders.chmod(0o700)
    end = json.loads(p.stdout.splitlines()[-1])
    assert end['error']['text'] == 'The confirmation window did not open. Nothing was changed.' and there(name), end
    end, = ask(name)
    assert end['result'] == 'done' and not there(name), end
    print('without folders of its own no window opens PASS')

    # An app that is not whole goes too.
    name = install('broken.yes')
    (apps / name / 'current').unlink()
    end, = ask(name)
    assert end['result'] == 'done' and not (apps / name).exists(), end
    print('an app without its version is removed PASS')


if __name__ == '__main__':
    main()
