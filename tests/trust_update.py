#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Who may sign an app, over HTTP (PANPAK-FORMAT.md 3.2): `panpak key new`, the first install that has to say whom it trusts, the succession of the signing key
(by the old key, and by the recovery key whose 24 words the author kept), what a thief of the signing key can and cannot do, and the note for a change of channel
that takes the same revision with other bytes; going back to an earlier version across a change of the key. Real binaries (build the release first), an isolated store, a local server with Range support.
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.trust'
SIGNER = '''import sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
sys.stdout.buffer.write(Ed25519PrivateKey.from_private_bytes(bytes.fromhex(open(sys.argv[1]).read().strip())).sign(sys.stdin.buffer.read()))
'''


def run(args, env, ok=True, timeout=60):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=timeout)
    if ok is True:
        assert p.returncode == 0, p.stdout + p.stderr
    elif ok is False:
        assert p.returncode != 0, p.stdout + p.stderr
    return p


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-trust-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        runtime = isolation.runtime_dir('trustupdat-rt-')
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(runtime), LC_ALL='C')
        env.pop('WAYLAND_DISPLAY', None)
        env.pop('PANPAK_RECOVERY', None)  # the keys here come from `key new`, with their own recovery commitment
        sock = socket.socket()
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
        sock.close()

        def new_key(name):
            """`panpak key new -o`: the key, its commitment beside it, and the 24 words that are shown once (kept in a file here, as a person keeps them on paper)."""
            p = run([BIN / 'panpak', 'key', 'new', '-o', tmp / f'{name}.key'], env)
            words = [w for l in p.stdout.splitlines() if l.startswith('    ') for w in l.split()]
            assert len(words) == 24, p.stdout
            (tmp / f'{name}.words').write_text(' '.join(words) + '\n')
            pub = next(l.split()[-1] for l in p.stdout.splitlines() if l.startswith('key:'))
            commit = (tmp / f'{name}.key.recovery').read_text().strip()
            assert commit.startswith('blake3:') and (tmp / f'{name}.key').stat().st_mode & 0o777 == 0o600
            return pub, commit

        pub_a, rec_a = new_key('a')   # the author's key and recovery key
        pub_b, _ = new_key('b')       # the next signing key, with the recovery commitment of a (given by --recovery)
        pub_t, rec_t = new_key('t')   # a thief: his own key, his own recovery key
        pub_c, rec_c = new_key('c')   # the author's new key after a recovery, with a new recovery commitment

        said = {}

        def pack(name, key, release='', extra=(), domain=''):
            tree = tmp / f'tree-{name}'
            tree.mkdir()
            (tree / 'hello').write_text(f'#!/bin/sh\necho "{name}"\n')
            (tree / 'hello').chmod(0o755)
            (tree / 'panpak.toml').write_text(
                f'[app]\nid="{ID}"\nname="Trust"\nversion="{name}"\nentry="hello"\n{release}{domain}[update]\nurl="http://127.0.0.1:{port}/remote.panpak"\n')
            out = tmp / f'{name}.panpak'
            signs = ['--secret-file', tmp / f'{key}.key'] if key else []
            said[name] = run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', *signs, '-o', out, *extra], env).stderr
            return out

        serve = tmp / 'serve'
        serve.mkdir()
        serving = lambda p: (serve / 'remote.panpak').write_bytes(Path(p).read_bytes())
        store = tmp / 'data/panpak'
        appdir = store / 'apps' / ID

        def state():
            return dict(l.split('=', 1) for l in (appdir / 'trust').read_text().splitlines() if '=' in l)

        def update(flags=(), ok=True):
            return run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', *flags, ID], env, ok=ok)

        # 0. Packing without a key is an error that names the command, and a key is never made by itself.
        bare = {**env, 'HOME': str(tmp / 'nokey'), 'XDG_CONFIG_HOME': str(tmp / 'nokey/config')}
        (tmp / 'nokey').mkdir()
        p = run([BIN / 'panpak', 'pack', tmp / 'nokey', '--stub', BIN / 'panpak-stub', '-o', tmp / 'x.panpak'], bare, ok=False)
        assert 'PANPAK-E1000' in p.stderr and 'panpak key new' in p.stderr, p.stderr
        assert not (tmp / 'nokey/config').exists(), 'a key or a folder was made'
        # A key made without its recovery commitment (an old key, a key from elsewhere) is refused too, and the way out is named.
        (tmp / 'old.key').write_text((bytes([77]) * 32).hex() + '\n')
        (tmp / 'old.key').chmod(0o600)
        (tmp / 'tree-old').mkdir()
        (tmp / 'tree-old/hello').write_text('x')
        (tmp / 'tree-old/panpak.toml').write_text(f'[app]\nid="{ID}"\nname="T"\nversion="1"\nentry="hello"\n')
        p = run([BIN / 'panpak', 'pack', tmp / 'tree-old', '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'old.key', '-o', tmp / 'x.panpak'], env, ok=False)
        assert 'recovery commitment' in p.stderr and 'panpak key new' in p.stderr, p.stderr
        print('pack without a key, or without the recovery commitment, says which command makes them PASS')

        v1 = pack('v1', 'a')
        # 1. The first install says whom it trusts. --yes alone is not enough, a wrong key is refused even with --yes, and nothing is pinned or made ready.
        install = ['install', '--yes', '--runtime', BIN / 'panpak-stub']
        p = run([BIN / 'panpak', *install, v1], env, ok=False)
        assert 'PANPAK-E1003' in p.stderr and '--expect-key' in p.stderr and '--trust-first-key' in p.stderr, p.stderr
        assert not appdir.exists() or not (appdir / 'trust').exists()
        p = run([BIN / 'panpak', *install, '--expect-key', pub_t, v1], env, ok=False)
        assert 'PANPAK-E1004' in p.stderr and pub_a in p.stderr, p.stderr
        assert not (appdir / 'trust').exists() and not (appdir / 'current').exists() and not (tmp / '.local/bin' / ID).exists(), 'a wrong key left something behind'
        # No terminal and no flag: the question cannot be asked, and the message says what to give instead.
        p = run([BIN / 'panpak', 'install', '--runtime', BIN / 'panpak-stub', v1], env, ok=False)
        assert 'PANPAK-E5004' in p.stderr and '--expect-key' in p.stderr, p.stderr
        run([BIN / 'panpak', *install, '--trust-first-key', v1], env)
        print('the first install: --yes alone refused, a wrong --expect-key refused with nothing left, --trust-first-key accepted PASS')
        out = run([BIN / 'panpak', 'list'], env).stdout
        assert '127.0.0.1 (author)' in out, out
        st = state()
        assert st['root'] == pub_a and st['recovery'] == rec_a and st['source'] == 'author' and st['floor'] == '0', st
        doctor = run([BIN / 'panpak', 'doctor'], env).stdout
        assert 'Updates: from 127.0.0.1, named by the author.' in doctor, doctor
        print('the trust record has the root, the recovery commitment and the source; list and doctor say where updates come from PASS')

        server = subprocess.Popen([sys.executable, ROOT / 'tests/range_server.py', serve, str(port), 'normal'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.4)
            # 2. The same key: an ordinary update, and an ordinary way back.
            run([BIN / 'panpak', 'keep-previous', ID], env)
            start = lambda ok=True: run([tmp / '.local/bin' / ID], env, ok=ok)
            rollback = lambda ok=True: run([BIN / 'panpak', 'rollback', ID], env, ok=ok)
            links = lambda: tuple(os.readlink(appdir / n) for n in ('current', 'previous'))
            v2 = pack('v2', 'a', extra=['--previous', v1])
            serving(v2)
            assert 'updated' in update().stdout
            v2_record = (appdir / 'current').resolve()
            rollback()
            assert start().stdout == 'v1\n'
            rollback()
            assert start().stdout == 'v2\n'
            # 3. The author changes the signing key: the old key signs the new one, and the recovery commitment stays.
            # Without the succession the new key is refused (made first: once a succession is made, the chain is kept beside the key and every package carries it).
            v3bare = pack('v3bare', 'b', extra=['--recovery', rec_a], release='[release]\nrevision = 3\n')
            serving(v3bare)
            p = update(ok=False)
            assert 'PANPAK-E1005' in p.stderr and 'succession' in p.stderr, p.stderr
            v3 = pack('v3', 'b', extra=['--previous', v2, '--rotate-from-file', tmp / 'a.key', '--recovery', rec_a])
            assert (tmp / 'b.key.chain').exists(), 'the chain is kept beside the new key'
            # Two more releases, with no option about the succession: they carry the chain by themselves. The client has not seen v3 or v3b: it stays on the old key
            # until v3c, and follows the chain from there.
            v3b = pack('v3b', 'b', extra=['--previous', v3])
            v3c = pack('v3c', 'b', extra=['--previous', v3b])
            serving(v3c)
            p = update()
            assert 'changed their signing key in the regular way' in p.stderr + p.stdout, p.stdout + p.stderr
            st = state()
            assert st['root'] == pub_b and st['recovery'] == rec_a, st
            changes = json.loads(run([BIN / 'panpak', 'inspect', '--json', ID], env).stdout)['data']['app']['updates']['changes']
            assert int(st['key_changed']) > 0 and [c['key'] for c in changes] == ['key'], (st, changes)
            print('a succession by the old key moves the pin, the recovery commitment stays, and later releases carry the chain with no option PASS')

            # 3b. The versions before the change of the key would be refused at every start: going back to one is refused before a link moves, with the reason.
            before = links()
            p = rollback(ok=False)
            assert 'PANPAK-E1004' in p.stderr and 'Cannot go back to version v2 of Trust: the author has changed the key that signs the app. Version v3c stays installed.' in p.stderr, p.stderr
            assert links() == before and start().stdout == 'v3c\n', 'a refused rollback changed the app'
            # The question after two failed starts offers the last version that worked: not one that could not start.
            os.symlink(os.path.relpath(v2_record, appdir), appdir / 'last_good')
            p = run([BIN / 'panpak', 'rollback', '--ask', ID], env, ok=False)
            assert 'no earlier version that worked' in p.stderr, p.stderr
            # With a previous version of the same key, that one is taken instead of the last good one of the old key.
            v3d = pack('v3d', 'b', extra=['--previous', v3c])
            serving(v3d)
            update()
            os.path.lexists(appdir / 'last_good') or os.symlink(os.path.relpath(v2_record, appdir), appdir / 'last_good')
            rollback()
            assert start().stdout == 'v3c\n'
            rollback()
            assert start().stdout == 'v3d\n'
            (appdir / 'last_good').unlink()
            print('going back across a change of the key is refused with the reason and changes nothing; with a version of the same key it works PASS')

            # 4. A thief of the signing key b: he can sign a succession to his own key that keeps the commitment (that is what the key is for), but never one that
            # changes the commitment.
            # `pack` stops that change when it can see the commitment of before; a thief does not show it (here: the key alone, and no --previous), and the app is what refuses.
            (tmp / 'stolen.key').write_text((tmp / 'b.key').read_text())
            (tmp / 'stolen.key').chmod(0o600)
            greedy = pack('v4greedy', 't', release='[release]\nrevision = 7\nfloor = 2\n', extra=['--rotate-from-file', tmp / 'stolen.key', '--recovery', rec_t])
            serving(greedy)
            p = update(ok=False)
            assert 'PANPAK-E1005' in p.stderr and 'recovery commitment' in p.stderr, p.stderr
            assert state()['root'] == pub_b
            thief = pack('v4thief', 't', release='[release]\nrevision = 7\nfloor = 7\n', extra=['--previous', v3d, '--rotate-from-file', tmp / 'b.key', '--recovery', rec_a])
            serving(thief)
            update()
            assert state()['root'] == pub_t and state()['recovery'] == rec_a
            assert state()['floor'] == '7', state()
            print('a thief cannot change the recovery commitment; with the signing key he can move the pin (until the author recovers) PASS')

            # 5. The author uses the 24 words: a new root and a new commitment, accepted from a pin that the thief moved.
            # First on a copy of this computer, with a package made without the thief's: its floor (7) is above the version of the author, and does not hold.
            copy = tmp / 'copy'
            (copy / '.local/bin').mkdir(parents=True)
            shutil.copytree(tmp / 'data', copy / 'data', symlinks=True)
            there = {**env, 'HOME': str(copy), 'XDG_DATA_HOME': str(copy / 'data'), 'XDG_CACHE_HOME': str(copy / 'cache'), 'XDG_CONFIG_HOME': str(copy / 'config')}
            _, rec_d = new_key('d')
            low_pkg = pack('v5low', 'd', release='[release]\nrevision = 3\nfloor = 2\n', extra=['--recover-with', tmp / 'a.words', '--recovery', rec_d])
            # The same package installed from its file, on another copy: the floor of the thief does not hold there either.
            by_file = tmp / 'copy-install'
            shutil.copytree(tmp / 'data', by_file / 'data', symlinks=True)
            (by_file / '.local/bin').mkdir(parents=True)
            e_file = {**env, 'HOME': str(by_file), 'XDG_DATA_HOME': str(by_file / 'data'), 'XDG_CACHE_HOME': str(by_file / 'cache'), 'XDG_CONFIG_HOME': str(by_file / 'config')}
            p = run([BIN / 'panpak', 'install', '--yes', '--allow-downgrade', '--runtime', BIN / 'panpak-stub', low_pkg], e_file)
            now = (by_file / 'data/panpak/apps' / ID / 'trust').read_text()
            assert 'floor=2\n' in now and f'recovery={rec_d}\n' in now and pub_t not in now, now + p.stderr
            serving(low_pkg)
            pinned = copy / 'data/panpak/apps' / ID / 'trust'
            of_thief = pinned.read_text()
            run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', '--allow-downgrade', ID], there)
            low = dict(l.split('=', 1) for l in (copy / 'data/panpak/apps' / ID / 'trust').read_text().splitlines() if '=' in l)
            assert low['floor'] == '2' and low['recovery'] == rec_d and low['seen_revision'] == '3', low
            assert 'floor=2\n' in (copy / 'data/panpak/userdata/.owners' / ID).read_text()
            # The same change stopped once the new version was in place: the record still names the thief's key first, with his floor. The next command completes it.
            pinned.write_text(of_thief.replace(f'root={pub_t}\n', f'root={pub_t}\nroot={low["root"]}\n'))
            assert pinned.read_text().count('root=') == 2
            p = run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], there)
            assert 'took control of the app back' in p.stderr + p.stdout, p.stdout + p.stderr
            text = pinned.read_text()
            after = dict(l.split('=', 1) for l in text.splitlines() if '=' in l)
            assert pub_t not in text and all(after[k] == low[k] for k in ('root', 'recovery', 'floor', 'seen_revision')), text
            # A recovery that keeps the key and changes only the commitment, stopped at the same point: the two keys of the record are the same one.
            _, rec_e = new_key('e')
            before = pinned.read_text()
            serving(pack('v5same', 'd', release='[release]\nrevision = 4\nfloor = 2\n', extra=['--previous', tmp / 'v5low.panpak', '--recover-with', tmp / 'd.words', '--recovery', rec_e]))
            run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], there)
            assert f'recovery={rec_e}\n' in pinned.read_text(), pinned.read_text()
            pinned.write_text(before.replace(f'root={low["root"]}\n', f'root={low["root"]}\n' * 2))
            run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', ID], there)
            text = pinned.read_text()
            assert text.count('root=') == 1 and f'recovery={rec_e}\n' in text and rec_d not in text, text
            # Two recoveries, one after the other: an app that pins the key from before both follows them. The second keeps the key (new words only), or makes a new
            # one, whose file has no steps beside it: they are taken from the package before.
            _, rec_f = new_key('f')
            of_e = pack('v6e', 'e', release='[release]\nrevision = 5\nfloor = 2\n', extra=['--previous', tmp / 'v5low.panpak', '--recover-with', tmp / 'd.words', '--recovery', rec_f])
            # Made first without the package before, then with it: the second time the steps are found.
            alone = ['--recover-with', tmp / 'd.words', '--recovery', rec_f]
            new_key('g')
            pack('v7alone', 'g', release='[release]\nrevision = 5\nfloor = 2\n', extra=alone)
            again = pack('v7again', 'g', release='[release]\nrevision = 5\nfloor = 2\n', extra=['--previous', tmp / 'v5low.panpak', *alone])
            # The same for a step of the signing key, when the file of the steps beside the old key was lost.
            pub_h, _ = new_key('h')
            (tmp / 'e.key.chain').unlink()
            by_key = pack('v7key', 'h', release='[release]\nrevision = 6\nfloor = 2\n', extra=['--previous', of_e, '--rotate-from-file', tmp / 'e.key', '--recovery', rec_f])
            # The package that carries only the new change of key says so. With a package before that is not the one before this change, that is said. The others say nothing.
            new_key('i')
            pack('v7other', 'i', release='[release]\nrevision = 5\nfloor = 2\n', extra=['--previous', v2, *alone])
            only = 'carries only the new change of key'
            assert only in said['v7alone'] and 'you published with --previous' in said['v7alone'], said['v7alone']
            assert 'is signed with another key' in said['v7other'] and 'Give the last package that you published' in said['v7other'], said['v7other']
            # A change of the signing key that forgets --recovery makes no package.
            new_key('l')
            lost = run([BIN / 'panpak', 'pack', tmp / 'tree-v7key', '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'l.key', '-o', tmp / 'v7lost.panpak', '--previous', of_e,
                        '--rotate-from-file', tmp / 'e.key'], env, ok=False).stderr
            assert f'a change of key keeps the recovery commitment, or no app takes the package: expected {rec_f}' in lost and not (tmp / 'v7lost.panpak').exists(), lost
            assert not [n for n in ('v1', 'v2', 'v3b', 'v5same', 'v6e', 'v7again', 'v7key') if 'WARNING: this package' in said[n]], said
            # A key used through a command: the steps come from the package before (tests/sign_command.py has every case).
            (tmp / 'signer.py').write_text(SIGNER)
            signs = ['--sign-command', f'{sys.executable} {tmp}/signer.py {tmp}/h.key', '--public-key', pub_h, '--recovery', rec_f]
            pack('v8', None, extra=['--previous', by_key, *signs])
            pack('v9', None, extra=['--previous', tmp / 'v8.panpak', *signs])
            assert 'panpak pack: WARNING' not in said['v8'] + said['v9'], (said['v8'], said['v9'])
            steps = [p.read_bytes().count(b'[[trust.chain]]') for p in (by_key, tmp / 'v8.panpak', tmp / 'v9.panpak')]
            assert steps[0] > 0 and len(set(steps)) == 1, steps
            for n, two in enumerate((tmp / 'v5same.panpak', of_e, again, by_key)):
                late = tmp / f'late-{n}'
                shutil.copytree(tmp / 'data', late / 'data', symlinks=True)
                (late / '.local/bin').mkdir(parents=True)
                e_late = {**env, 'HOME': str(late), 'XDG_DATA_HOME': str(late / 'data'), 'XDG_CACHE_HOME': str(late / 'cache'), 'XDG_CONFIG_HOME': str(late / 'config')}
                serving(two)
                run([BIN / 'panpak', 'update', '--allow-insecure-http', '--timeout', '5', '--allow-downgrade', ID], e_late)
                now = (late / 'data/panpak/apps' / ID / 'trust').read_text()
                assert f'recovery={(rec_e, rec_f, rec_f, rec_f)[n]}\n' in now and pub_t not in now, now
            print('an app from before two recoveries follows both, with the same key and with a new one PASS')
            back = pack('v5', 'c', extra=['--previous', thief, '--recover-with', tmp / 'a.words'])
            assert 'WARNING: this package' not in said['v5'], 'the steps of the key before a recovery are not needed: ' + said['v5']
            serving(back)
            p = update()
            assert 'took control of the app back' in p.stderr + p.stdout, p.stdout + p.stderr
            st = state()
            assert st['root'] == pub_c and st['recovery'] == rec_c, st
            # The file of the owner beside the data follows the key: the ones before it, the thief's too, are kept in it, not as owners.
            owner = (store / 'userdata/.owners' / ID).read_text()
            assert f'\nkey={pub_c}\n' in owner, (st, owner)
            assert sorted(l.split('=', 1)[1] for l in owner.splitlines() if l.startswith('earlier=')) == sorted([pub_a, pub_b, pub_t]), owner
            # The thief is out: his next package has no succession from c, and his old key is not the pin.
            serving(pack('v6thief', 't', extra=['--previous', back, '--recovery', rec_a]))
            p = update(ok=False)
            assert 'PANPAK-E1005' in p.stderr, p.stderr
            # And an install over the installed app with another key is refused as before.
            p = run([BIN / 'panpak', *install, '--trust-first-key', tmp / 'v6thief.panpak'], env, ok=False)
            assert 'PANPAK-E1004' in p.stderr, p.stderr
            # A wrong word is caught before anything is signed.
            (tmp / 'wrong.words').write_text((tmp / 'a.words').read_text().replace((tmp / 'a.words').read_text().split()[0], 'xxxx', 1))
            tree = tmp / 'tree-v5'
            p = run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'c.key', '--recover-with', tmp / 'wrong.words', '-o', tmp / 'x2.panpak'], env, ok=False)
            assert 'word 1 is not in the list of the recovery words' in p.stderr and 'xxxx' not in p.stderr, p.stderr
            print('the recovery key (the 24 words) takes the app back from a thief, and a wrong word is caught PASS')

            # 6. A change of channel that takes the same revision with other bytes is told by `doctor`, with the note kept in the trust record.
            serving(pack('v7', 'c', extra=['--previous', back]))
            update()
            installed_rev = 9  # v1 to v3d are revisions 1 to 6, v4thief 7, v5 8 (`--previous`); v6 was refused; v7 is revision 9
            same = pack('v7beta', 'c', release=f'[release]\nrevision = {installed_rev}\nchannel = "beta"\n')
            serving(same)
            update(['--switch-channel'])
            assert 'switch_note=stable to beta at revision 9' in (appdir / 'trust').read_text(), (appdir / 'trust').read_text()
            doctor = run([BIN / 'panpak', 'doctor'], env).stdout
            assert 'with the same number as the one you had' in doctor and 'error of the author' in doctor and 'stable to beta at revision' in doctor, doctor
            print('a change of channel with the same revision and other bytes is noted and doctor says so PASS')
        finally:
            server.terminate()
            server.wait(timeout=5)
    print('trust update PASS')


if __name__ == '__main__':
    main()
