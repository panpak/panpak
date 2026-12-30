#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Changes of the signing key by an author whose key is in a token or in another program (`pack --sign-command`, PANPAK-FORMAT.md 3.2): the steps come from the package given with
`--previous`; the old key, the new one or both sign through a command; the 24 words with a new key in a command; what `pack` says when steps are missing. A fake command signs with
keys of the test. Real binaries (build the release first), an isolated home.
"""
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import appimage_head  # noqa: E402
import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.token'
# It keeps what it was asked to sign; with `broken` in place of the key it fails.
SIGNER = '''import sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
asked = sys.stdin.buffer.read()
open(sys.argv[1] + '.asked', 'ab').write(asked[:24].split(b'\\0')[0] + b'\\n')
if len(sys.argv) > 2:
    sys.exit('the token was taken away')
sys.stdout.buffer.write(Ed25519PrivateKey.from_private_bytes(bytes.fromhex(open(sys.argv[1]).read().strip())).sign(asked))
'''


def forge(package, out, secret, change=lambda man: man):
    """The same package with the key of `secret` as its root, signed by it: what a stranger can make of any package (PANPAK-FORMAT.md 5)."""
    sk = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(secret))
    data = bytearray(package.read_bytes())
    foot = data[-80:]
    version, flags = struct.unpack_from('<II', foot, 8)
    at, size = struct.unpack_from('<QQ', foot, 32)
    man = re.sub(rb'(?m)^root = \["ed25519:[0-9a-f]{64}"\]', f'root = ["ed25519:{sk.public_key().public_bytes_raw().hex()}"]'.encode(), bytes(data[at:at + size]), count=1)
    man = change(man)
    assert len(man) == size and (man != data[at:at + size])
    data[at:at + size] = man
    # The block of the signature: one entry (type, flags, length: 8 bytes), then its 64 bytes.
    data[at + size + 8:at + size + 72] = sk.sign(b'panpak/package/v1\0' + struct.pack('<II', version, flags) + bytes(foot[48:80]) + man)
    out.write_bytes(data)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-sign-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'),
                   XDG_RUNTIME_DIR=str(isolation.runtime_dir('signcmd-rt-')), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        for v in ('WAYLAND_DISPLAY', 'DISPLAY', 'PANPAK_RECOVERY', 'PANPAK_SECRET_FILE'):
            env.pop(v, None)
        (tmp / 'signer.py').write_text(SIGNER)

        def run(*args, ok=True, where=None):
            p = subprocess.run([str(BIN / 'panpak'), *map(str, args)], env=where or env, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
            assert (p.returncode == 0) == ok, (args, p.stdout, p.stderr)
            return p

        pub, rec, n = {}, {}, 0
        for name in 'abcdefg':
            p = run('key', 'new', '-o', tmp / f'{name}.key')
            words = [w for line in p.stdout.splitlines() if line.startswith('    ') for w in line.split()]
            (tmp / f'{name}.words').write_text(' '.join(words) + '\n')
            pub[name] = next(line.split()[-1] for line in p.stdout.splitlines() if line.startswith('key:'))
            rec[name] = (tmp / f'{name}.key.recovery').read_text().strip()

        def by(name, *more):
            return f'{sys.executable} {tmp}/signer.py {tmp}/{name}.key{"".join(" " + m for m in more)}'

        def token(name, words='a', *more):
            """The options of a package that the key `name` signs through the command."""
            return ['--sign-command', by(name, *more), '--public-key', pub[name], '--recovery', rec[words]]

        def old_token(name, *more):
            return ['--rotate-from-command', by(name, *more), '--rotate-from-key', pub[name]]

        def written():
            """Every file under the folder of the test, with its size and time, but the notes that the signing program of the test leaves."""
            return {str(p): (p.lstat().st_size, p.lstat().st_mtime_ns) for p in tmp.rglob('*') if not p.is_dir() and p.suffix != '.asked'}

        def pack(*args, ok=True):
            """One more version: the package, the number of its steps, what was said."""
            nonlocal n
            n += 1
            tree = tmp / f'tree{n}'
            tree.mkdir()
            (tree / 'hello').write_text(f'#!/bin/sh\necho {n}\n')
            (tree / 'hello').chmod(0o755)
            (tree / 'panpak.toml').write_text(f'[app]\nid = "{ID}"\nname = "Token"\nversion = "{n}"\nentry = "hello"\n[release]\nrevision = {n}\n')
            out = tmp / f'{n}.panpak'
            before = written()
            p = run('pack', tree, '--stub', BIN / 'panpak-stub', '-o', out, *args, ok=ok)
            assert out.exists() == ok, 'a package was left' if out.exists() else 'no package'
            # What is refused writes no file at all: no package, no part of one, no steps beside a key.
            assert ok or written() == before, set(written().items()) ^ set(before.items())
            return out, out.read_bytes().count(b'[[trust.chain]]') if ok else 0, p.stderr

        def follows(first, last):
            """An app that has `first` takes `last`, whatever was between them."""
            home = tmp / f'home{n}-{first.stem}'
            (home / '.local/bin').mkdir(parents=True)
            e = {**env, 'HOME': str(home), 'XDG_DATA_HOME': str(home / 'data'), 'XDG_CACHE_HOME': str(home / 'cache'), 'XDG_CONFIG_HOME': str(home / 'config')}
            run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', first, where=e)
            run('install', '--yes', last, where=e)

        # No change yet: nothing to say with the first package, and one line when a later one has no package before it.
        v1, steps, said = pack(*token('a'))
        assert steps == 0 and 'panpak pack: WARNING' not in said, said
        v2, steps, said = pack(*token('a'), '--previous', v1)
        assert steps == 0 and 'panpak pack: WARNING' not in said, said
        _, _, said = pack(*token('a'))
        assert 'come from the last package that you published: give it with --previous' in said, said
        print('a key in a command, never changed PASS')

        # The old key in a file and the new one in a command; then both in commands; then the next package, with no change.
        v4, steps, said = pack('--rotate-from-file', tmp / 'a.key', *token('b'), '--previous', v2)
        assert steps == 1, said
        (tmp / 'b.key.asked').unlink()
        v5, steps, said = pack(*old_token('b'), *token('c'), '--previous', v4)
        assert steps == 2 and 'panpak pack: WARNING' not in said, said
        # Each command is told what it signs, and the two never get the same kind of message.
        assert said.index('the old key signs the change of key') < said.index('the new key signs the package'), said
        kinds = [(tmp / f'{k}.key.asked').read_bytes().splitlines()[-1] for k in 'bc']
        assert kinds[0] != kinds[1] and kinds[1].startswith(b'panpak/package/v1'), kinds
        v6, steps, said = pack(*token('c'), '--previous', v5)
        assert steps == 2 and 'panpak pack: WARNING' not in said, said
        follows(v2, v6)
        follows(v4, v6)
        print('the old key, the new one, or both in a command; an app that missed two changes takes the next package PASS')

        # The old key in a command and the new one in a file: its steps stay beside it from then on.
        v7, steps, said = pack(*old_token('c'), '--secret-file', tmp / 'd.key', '--recovery', rec['a'], '--previous', v6)
        assert steps == 3, said
        v8, steps, said = pack('--secret-file', tmp / 'd.key', '--previous', v7)
        assert steps == 3, said
        # That file is lost: they come from the package before. An older package has fewer steps, and takes none away.
        chain = tmp / 'd.key.chain'
        kept = chain.read_text()
        chain.unlink()
        # The commitment of the file beside the key is of the words that `key new` made with it, not of the ones that hold: it is never taken from the package.
        _, steps, said = pack('--secret-file', tmp / 'd.key', '--previous', v8)
        assert steps == 0 and 'the recovery commitment is another' in said and f'Compare {rec["a"]}, the one of that version, with the one of your own 24 words' in said, said
        v9, steps, said = pack('--secret-file', tmp / 'd.key', '--recovery', rec['a'], '--previous', v8)
        assert steps == 3 and 'panpak pack: WARNING' not in said, said
        chain.write_text(kept)
        _, steps, said = pack('--secret-file', tmp / 'd.key', '--previous', v7)
        assert steps == 3 and 'panpak pack: WARNING' not in said, said
        follows(v2, v9)
        # A file that has only the last step: the package has it and more.
        blocks = re.split(r'(?=\[\[chain\]\])', kept)
        chain.write_text(blocks[0] + blocks[-1])
        _, steps, said = pack('--secret-file', tmp / 'd.key', '--previous', v9)
        assert steps == 3 and 'panpak pack: WARNING' not in said, said
        chain.write_text(kept)
        print('a new key in a file, and a file of the steps that was lost or cut PASS')

        # The package of another key of the author, or another commitment: made, with a warning that says which.
        for args, what in ((token('e'), f'is signed with another key ({pub["d"]})'), (token('d', 'b'), 'the recovery commitment is another')):
            _, steps, said = pack(*args, '--previous', v9)
            assert steps == 0 and what in said and 'PANPAK-E1005' in said, said
        # A change of key with other words: no app would follow it, so there is no package, and it says which commitment was expected and where that comes from. The old key is not asked to
        # sign. With the old key in a command or in a file; from the package of before, and from the file beside the old key.
        (tmp / 'd.key.asked').unlink(missing_ok=True)
        for args, place in (((*old_token('d'), *token('e', 'e'), '--previous', v9), 'the package given with --previous'),
                            (('--rotate-from-file', tmp / 'd.key', *token('e', 'e')), 'the file of the changes beside the old key'),
                            (('--rotate-from-file', tmp / 'd.key', '--secret-file', tmp / 'e.key', '--previous', v9), 'the file of the changes beside the old key')):
            _, _, said = pack(*args, ok=False)
            assert f'PANPAK-E5002: a change of key keeps the recovery commitment, or no app takes the package: expected {rec["a"]}, from {place}' in said and rec['e'] in said, said
        assert not (tmp / 'd.key.asked').exists()
        # The same with no package before: nothing can be compared, and it says what has to hold.
        _, _, said = pack(*old_token('d'), *token('e', 'e'))
        assert f'({rec["e"]}) has to be the one of the packages that you published' in said, said
        print('steps that do not lead to the key are left out, and it is said PASS')

        # Somebody else signs a step from a key of theirs to the key of the author, and a package with it: anybody can. Nothing of it enters, with a key in a command or in a file (whose
        # own file of the steps is not there), or beside a change of key.
        thief = tmp / 'thief'
        thief.mkdir()
        p = run('key', 'new', '-o', thief / 't.key')
        pub_t = next(line.split()[-1] for line in p.stdout.splitlines() if line.startswith('key:'))
        theirs = (thief / 't.key.recovery').read_text().strip()
        (thief / 'to-e').write_text((tmp / 'e.key').read_text())
        (thief / 'to-e').chmod(0o600)
        # The test has both keys, so `pack` makes the step; a stranger writes the same bytes without the key of the author.
        made, steps, _ = pack('--rotate-from-file', thief / 't.key', '--secret-file', thief / 'to-e', '--recovery', theirs)
        assert steps == 1
        forged = tmp / 'forged.panpak'
        forge(made, forged, (thief / 't.key').read_text().strip())
        for args, steps_of_ours in ((('--secret-file', tmp / 'e.key'), 0), (token('e'), 0), ((*old_token('e'), *token('g')), 1)):
            out, steps, said = pack(*args, '--previous', forged)
            text = out.read_bytes()
            assert steps == steps_of_ours and theirs.encode() not in text and 'panpak pack: WARNING' in said, (args, steps, said)
        # The same when the steps of the author are in the file beside the key: they stay, in the package and in the file.
        (thief / 'to-d').write_text((tmp / 'd.key').read_text())
        (thief / 'to-d').chmod(0o600)
        made, _, _ = pack('--rotate-from-file', thief / 't.key', '--secret-file', thief / 'to-d', '--recovery', theirs)
        forge(made, forged, (thief / 't.key').read_text().strip())
        for args, steps_of_ours in ((('--secret-file', tmp / 'd.key'), 3), ((*old_token('d'), '--secret-file', tmp / 'x.key', '--recovery', rec['a']), 1), (('--rotate-from-file', tmp / 'd.key', *token('e')), 4)):
            if tmp / 'x.key' in args:
                run('key', 'new', '-o', tmp / 'x.key')
            out, steps, said = pack(*args, '--previous', forged)
            text = out.read_bytes()
            assert steps == steps_of_ours and theirs.encode() not in text and pub_t.encode() not in text and 'panpak pack: WARNING' in said, (args, steps, said)
        assert chain.read_text() == kept and theirs not in (tmp / 'x.key.chain').read_text()
        print('a package of somebody else, with a step that leads to the key of the author, gives nothing PASS')

        # The 24 words, with the new key in a command: also when the token of before is lost. The changes of the key before are not needed.
        v13, steps, said = pack('--recover-with', tmp / 'a.words', *token('f', 'f'), '--previous', v9)
        assert steps == 1, said
        v14, steps, said = pack(*token('f', 'f'), '--previous', v13)
        assert steps == 1 and 'panpak pack: WARNING' not in said, said
        for old in (v2, v5, v9):
            follows(old, v14)
        # Anybody can sign a package with the commitment of these words (it is public), with a step of theirs or without a good one: `pack` says whose package it is, also when it takes
        # no step from it (v9 has only steps of the signing key).
        assert f'signed with {pub["d"]}: give the last package' in pack('--recover-with', tmp / 'a.words', *token('f', 'f'), '--previous', v9)[2]
        assert f'signed with {pub["f"]}' in pack('--recover-with', tmp / 'f.words', *token('g', 'g'), '--previous', v14)[2]
        stranger, _, _ = pack('--secret-file', thief / 't.key', '--recovery', rec['a'])
        _, steps, said = pack('--recover-with', tmp / 'a.words', *token('f', 'f'), '--previous', stranger)
        assert steps == 1 and f'signed with {pub_t}: give the last package' in said, said
        print('the 24 words with a new key in a command PASS')

        # After a recovery the changes of the signing key before it are not needed: nothing to say, with a key in a file too (the package of the recovery was never published).
        run('key', 'new', '-o', tmp / 'r.key')
        run('key', 'new', '-o', tmp / 'x2.key')
        rec_r = (tmp / 'r.key.recovery').read_text().strip()
        r1, _, _ = pack('--rotate-from-file', tmp / 'a.key', '--secret-file', tmp / 'r.key', '--recovery', rec['a'], '--previous', v2)
        # Another computer of the author keeps the file of before the recovery.
        elsewhere = tmp / 'elsewhere'
        elsewhere.mkdir()
        for name in ('r.key', 'r.key.chain'):
            shutil.copy2(tmp / name, elsewhere / name)
        r2, _, _ = pack('--recover-with', tmp / 'a.words', '--secret-file', tmp / 'r.key', '--recovery', rec_r, '--previous', r1)
        run('key', 'new', '-o', tmp / 's.key')
        change = ('--rotate-from-file', elsewhere / 'r.key', '--secret-file', tmp / 's.key', '--previous', r2)
        # The commitment that the author gives is the one of the last package: the change is made, and the old file is named. One that neither has is refused, and so is a first change of
        # key that does not say which commitment holds.
        _, _, said = pack(*change, '--recovery', rec['b'], ok=False)
        assert 'expected' in said and 'PANPAK-E5002' in said, said
        r3, steps, said = pack(*change, '--recovery', rec_r)
        assert steps == 2 and 'WARNING: the file of the changes beside the old key has another recovery commitment' in said, said
        follows(r1, r3)
        follows(r2, r3)
        _, _, said = pack('--rotate-from-file', tmp / 'b.key', '--secret-file', tmp / 'x2.key', ok=False)
        assert 'PANPAK-E5002: a change of key keeps the recovery commitment' in said and 'give it with --recovery' in said, said
        _, steps, said = pack('--secret-file', tmp / 'r.key', '--previous', r1)
        assert steps == 1 and 'panpak pack: WARNING' not in said, said

        # A change in the package of before with a signature that does not hold: it is not copied, and it is said.
        broken = tmp / 'broken.panpak'
        forge(v4, broken, (tmp / 'b.key').read_text().strip(), lambda man: re.sub(rb'(?m)^(sig = ")(..)', lambda m: m[1] + (b'00' if m[2] != b'00' else b'11'), man, count=1))
        _, steps, said = pack(*old_token('b'), *token('c'), '--previous', broken)
        assert steps == 1 and 'are not in this one: an app that still has an older key will refuse' in said, said

        # `convert` takes the changes from the installed version, when its key signs and the file beside the key is lost. The commitment has to be given.
        home = tmp / 'installs'
        (home / '.local/bin').mkdir(parents=True)
        e = {**env, 'HOME': str(home), 'XDG_DATA_HOME': str(home / 'data'), 'XDG_CACHE_HOME': str(ROOT / 'target/tmp-tests'), 'XDG_CONFIG_HOME': str(home / 'config')}
        (ROOT / 'target/tmp-tests').mkdir(parents=True, exist_ok=True)
        run('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', r1, where=e)
        (tmp / 'r.key.chain').unlink()
        src = tmp / 'appdir'
        src.mkdir()
        (src / 'hello').write_text('#!/bin/sh\necho converted\n')
        (src / 'hello').chmod(0o755)
        (src / 'token.desktop').write_text('[Desktop Entry]\nType=Application\nName=Token\nExec=hello\nIcon=token\n')
        subprocess.run(['mksquashfs', src, tmp / 'token.squashfs', '-noappend', '-no-progress', '-quiet', '-all-root'], check=True, capture_output=True)
        appimage_head.wrap(tmp / 'token.squashfs')
        for given, steps in ((rec['a'], 1), (None, 0)):
            out = tmp / f'converted-{steps}.panpak'
            p = run('convert', tmp / 'token.squashfs', '--version', '99', '--id', ID, '--name', 'Token', '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'r.key', '--entry', 'hello', '-o', out,
                    where={**e, **({'PANPAK_RECOVERY': given} if given else {})})
            assert out.read_bytes().count(b'[[trust.chain]]') == steps, p.stderr
            assert ('an app that has the installed version will refuse this one' in p.stderr and 'PANPAK_RECOVERY' in p.stderr) == (not given), p.stderr
        print('after a recovery, a change that does not hold, and the installed version for convert PASS')

        # Nine changes: a package holds eight, and it is said.
        last, notes = None, []
        for k in range(10):
            run('key', 'new', '-o', tmp / f'n{k}.key')
            more = ['--rotate-from-file', tmp / f'n{k - 1}.key', '--previous', last] if k else []
            last, steps, said = pack('--secret-file', tmp / f'n{k}.key', '--recovery', (tmp / 'n0.key.recovery').read_text().strip(), *more)
            assert steps == min(k, 8), (k, steps)
            assert ('panpak pack: WARNING' in said) == (k == 1), (k, said)  # the first change
            notes.append('newest changes of key: an app that still has an older key cannot take this update' in said)
        assert notes == [False] * 9 + [True], notes
        print('more changes than a package holds PASS')

        # A token that does not sign, for the change or for the package: no package and no file beside a key.
        before = sorted(p.name for p in tmp.glob('*.chain'))
        for args in ((*old_token('f', 'broken'), *token('g', 'f')), (*old_token('f'), *token('g', 'f', 'broken'))):
            _, _, said = pack(*args, '--previous', v14, ok=False)
            assert 'failed (' in said and ('--rotate-from-command' if 'broken' in args[1] else '--sign-command') in said, said
        # The command signs with another key than the one it was given for.
        _, _, said = pack('--rotate-from-command', by('a'), '--rotate-from-key', pub['f'], *token('g', 'f'), '--previous', v14, ok=False)
        assert 'PANPAK-E1001' in said, said
        assert sorted(p.name for p in tmp.glob('*.chain')) == before
        assert not [p.name for p in tmp.iterdir() if '.panpak' in p.name and p.suffix != '.panpak'], 'a part of a package was left'
        # The new key is in a file, and the package cannot be made: the change is not kept beside the key.
        (tmp / 'not-there').mkdir()
        run('pack', tmp / 'not-there', '--stub', BIN / 'panpak-stub', '-o', tmp / 'x.panpak', *old_token('f'), '--secret-file', tmp / 'g.key', '--recovery', rec['f'], ok=False)
        assert not (tmp / 'g.key.chain').exists()
        # Ways that do not go together, and a change to the same key.
        for args in ((*old_token('f'), '--rotate-from-file', tmp / 'a.key', *token('g', 'f')), ('--rotate-from-command', 'x', *token('g', 'f')), ('--rotate-from-key', pub['f'], *token('g', 'f')),
                     ('--secret-file', tmp / 'a.key', *token('g', 'f')), (*old_token('g'), *token('g', 'f'))):
            _, _, said = pack(*args, ok=False)
            assert 'PANPAK-E5002' in said, said
        print('a command that fails leaves nothing PASS')


if __name__ == '__main__':
    main()
