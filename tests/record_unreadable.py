#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A record that this panpak cannot read is not a record that is not there (PANPAK-FORMAT.md 6.8), with real binaries in isolated stores.

The record of an installed version can be of a newer panpak (a critical field that this one does not know), damaged, or under a name that does not say its files. Checked:
the collection takes nothing of such an app, also when it runs after the removal of another app, and takes nothing at all when the name does not help; an app that is
really removed is still collected; a staged version of a newer panpak stays staged; an older package never takes the place of a version that cannot be read; `list` and
`doctor` say which case it is, and that the files are missing when they are.
"""
import fcntl
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import isolation
import sigfmt
from gc_unreadable import ROOT, lab, run
from incremental import BIN

KEY = Ed25519PrivateKey.from_private_bytes(bytes([41]) * 32)
A, B = 'org.example.incremental', 'org.example.other'
PANPAK = BIN / 'panpak'
LEFT = []


def check(ok, what, detail=''):
    print(f'  {"ok  " if ok else "FAIL"} {what}')
    if not ok:
        LEFT.append(f'{what}: {str(detail).strip()[:600]}')


def pack(work, env, app_id, version, revision, body='payload', previous=None, secret=41):
    tree = work / f'tree-{app_id}-{version}-{secret}'
    key, public = work / f'secret-{secret}.key', Ed25519PrivateKey.from_private_bytes(bytes([secret]) * 32).public_key().public_bytes_raw().hex()
    key.write_text((bytes([secret]) * 32).hex() + '\n')
    key.chmod(0o600)
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "{body}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'data.bin').write_bytes((body.encode() + bytes(range(256))) * 700)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{app_id}"\nname="T"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{public}"\n[release]\nrevision={revision}\n')
    out = work / f'{app_id}-{version}-{secret}.panpak'
    run([PANPAK, 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, *(['--previous', previous] if previous else []), '-o', out], env)
    return out


def install(env, pkg, *more, ok=True):
    return run([PANPAK, 'install', '--yes', '--trust-first-key', *more, pkg], env, ok=ok)


def record(store, app_id, link='current'):
    return (store / 'apps' / app_id / link).resolve()


def root_of(rec):
    return rec.name.split('@')[2].removesuffix('.rec')


def newer(rec):
    """The same version as a newer panpak would keep it: signed by the same key, with a critical field that this one does not know."""
    old = rec.read_bytes()
    foot = bytearray(old[-80:])
    ver, flags, _, _, moff, mlen = struct.unpack('<IIQQQQ', foot[8:48])
    man = old[moff:moff + mlen].replace(b'critical = [', b'critical = ["permissions.of_the_future", ', 1)
    assert len(man) > mlen, 'no critical list in the manifest'
    foot[40:48] = struct.pack('<Q', len(man))
    rec.write_bytes(old[:moff] + man + sigfmt.block(KEY.sign(sigfmt.message(ver, flags, bytes(foot[48:80]), man))) + bytes(foot))
    return old


def truncated(rec):
    old = rec.read_bytes()
    rec.write_bytes(old[:len(old) // 2])
    return old


def things(store):
    out = set()
    for sub in ('packages', 'trees', 'farms', 'blobs', 'captured', 'pyc'):
        d = store / sub
        out |= {f'{sub}/{p.name}' for p in d.iterdir()} if d.exists() else set()
    return out


def with_extras(store, root):
    """What a start leaves for a version: the record of its start script and its compiled Python files."""
    (store / 'captured').mkdir(exist_ok=True)
    (store / 'captured' / f'{root}.toml').write_text('x = 1\n')
    (store / 'pyc' / root).mkdir(parents=True, exist_ok=True)
    (store / 'pyc' / root / 'a.pyc').write_bytes(b'x')


def held(store, app_id):
    """The lock of an app, taken as a panpak command that works on it takes it."""
    f = open(store / 'locks' / f'{app_id}.lock', 'a')
    fcntl.flock(f, fcntl.LOCK_EX)
    return f


def link(store, app_id, name, rec):
    p = store / 'apps' / app_id / name
    tmp = p.with_name('new-link')
    tmp.symlink_to(f'../../packages/{rec.name}')
    tmp.replace(p)


def starts(env, app_id):
    p = run([BIN / 'panpak-stub', 'run', Path(env['XDG_DATA_HOME']) / 'panpak/apps' / app_id / 'current'], env, ok=False)
    return p.returncode == 0, p.stdout + p.stderr


def main():
    (ROOT / 'target' / 'tmp-tests').mkdir(parents=True, exist_ok=True)
    gc = [PANPAK, 'gc']

    print('the installed version')
    for tag, spoil, word in (('new', newer, 'newer Panpak'), ('cut', truncated, 'damaged')):
        _, env, store = lab(f'u-{tag}')
        rec = record(store, A)
        with_extras(store, root_of(rec))
        old = spoil(rec)
        before = things(store)
        out = run(gc, env).stdout
        check(things(store) == before, f'{word}: the collection takes nothing of it', before - things(store))
        check(word in out, f'{word}: the collection says why', out)
        listed = run([PANPAK, 'list'], env).stdout
        check(word in listed and (word == 'damaged') == ('install the app again' in listed), f'{word}: list says it', listed)
        rec.write_bytes(old)
        ok, said = starts(env, A)
        check(ok and 'hi' in said, f'{word}: read again, the app starts', said)

    print('a staged version')
    work, env, store = lab('u-staged')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    second = record(store, A)
    link(store, A, 'current', first)
    link(store, A, 'pending', second)
    newer(second)
    before = things(store)
    run(gc, env)
    out = run([PANPAK, 'apply', A], env, ok=False)
    run(gc, env)
    check(things(store) == before and (store / 'apps' / A / 'pending').is_symlink(), 'made with a newer Panpak: it stays staged with its files', before - things(store))
    check('newer Panpak' in out.stdout + out.stderr, 'made with a newer Panpak: apply says it', out.stdout + out.stderr)

    print('a name that does not say the files')
    _, env, store = lab('u-name')
    rec = record(store, A)
    odd = rec.with_name('odd.rec')
    rec.rename(odd)
    link(store, A, 'current', odd)
    newer(odd)
    (store / 'packages' / f'{B}@1@{"ee" * 32}.rec').write_bytes(b'junk')
    (store / 'trees' / ('dd' * 32)).mkdir()
    before = things(store)
    out = run(gc, env).stdout
    check(things(store) == before, 'nothing of the store is taken, not even what is dead', before - things(store))
    check('kept whole: everything' in out, 'the collection says it', out)

    print('a folder that cannot be listed')
    for sub in ('packages', 'apps'):
        if os.geteuid() == 0:
            isolation.skip_part('record_unreadable: a folder that cannot be listed', 'root lists it')
            break
        _, env, store = lab('u-list')
        before = things(store)
        (store / sub).chmod(0)
        out = run(gc, env, ok=False).stdout
        (store / sub).chmod(0o755)
        check(things(store) == before, f'{sub}/: nothing of the store is taken', before - things(store))
        check('kept whole: everything' in out and 'os error' in out, f'{sub}/: the collection says why', out)

    print('other apps that cannot be told apart')
    _, env, store = lab('u-strange')
    newer(record(store, A))
    (store / 'apps' / A).rename(store / 'apps' / 'not an app')
    before = things(store)
    run(gc, env)
    check(things(store) == before, 'a folder of apps/ that is not an app: the files of its version stay', before - things(store))
    work, env, store = lab('u-busy')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    (store / 'apps' / A / 'previous').unlink()
    newer(first)
    before = things(store)
    lock = held(store, A)
    run(gc, env)
    lock.close()
    check(things(store) == before, 'an app that is busy: the files of its version stay', before - things(store))

    print('the removal of another app')
    work, env, store = lab('u-other')
    install(env, pack(work, env, B, '1', 1, 'other'))
    a, b = root_of(record(store, A)), root_of(record(store, B))
    of_a = {t for t in things(store) if a in t}
    newer(record(store, A))
    run([PANPAK, 'remove', '--yes', B], env)
    left = things(store)
    check(of_a <= left, 'the files of the app that cannot be read stay', of_a - left)
    check(not any(b in t for t in left), 'the files of the removed app go', [t for t in left if b in t])
    links = {p.name for p in (store / 'blobs').iterdir() if p.is_file() and p.stat().st_nlink == 1}
    check(not links, 'its blobs go too', links)

    print('two apps with the same files')
    work, env, store = lab('u-same')
    install(env, pack(work, env, B, '1', 1, 'same'))
    third = 'org.example.third'
    install(env, pack(work, env, third, '1', 1, 'same'))
    same = root_of(record(store, B)) == root_of(record(store, third))
    rec = record(store, B)
    data = bytearray(rec.read_bytes())
    data[-72:-68] = struct.pack('<I', 9)   # the version of the format in the footer
    rec.write_bytes(data)
    run([PANPAK, 'remove', '--yes', third], env)
    check(same and (store / 'trees' / root_of(rec) / '.complete').exists(), 'the removal of one leaves the files that the other, of a newer format, uses')

    print('the removal of the app that cannot be read')
    _, env, store = lab('u-itself')
    rec = record(store, A)
    newer(rec)
    run([PANPAK, 'remove', '--yes', A], env)
    left = [t for t in things(store) if root_of(rec) in t]
    check(not left, 'its files go', left)

    print('a rollback')
    work, env, store = lab('u-back')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    second = record(store, A)
    link(store, A, 'last_good', first)
    install(env, pack(work, env, A, '3', 3, 'three'))
    third = record(store, A)
    assert first.exists() and record(store, A, 'previous') == second
    newer(first)
    out = run([PANPAK, 'rollback', A], env, ok=False)
    check(first.exists() and out.returncode != 0 and record(store, A) == third and 'newer Panpak' in out.stderr,
          'the version to go back to is of a newer Panpak: no other one takes its place', out.stdout + out.stderr)

    print('a package over a version that cannot be read')
    work, env, store = lab('u-over')
    one, two = pack(work, env, A, '1.1', 2, 'older'), pack(work, env, A, '3', 3, 'three')
    install(env, two)
    rec = record(store, A)
    old = newer(rec)
    out = install(env, one, ok=False)
    check(out.returncode != 0 and record(store, A) == rec and 'newer Panpak' in out.stderr, 'made with a newer Panpak: an older package does not take its place', out.stdout + out.stderr)
    out = install(env, two, ok=False)
    check(out.returncode != 0 and record(store, A) == rec, 'nor does any other package', out.stdout + out.stderr)
    rec.write_bytes(old)
    truncated(rec)
    out = install(env, one, '--accept-new-permissions', ok=False)
    check(out.returncode != 0 and 'PANPAK-E4001' in out.stderr and record(store, A) == rec, 'damaged: an older package needs --allow-downgrade', out.stdout + out.stderr)
    out = install(env, two, '--accept-new-permissions', ok=False)
    check(out.returncode == 0 and starts(env, A)[0], 'damaged: the same package repairs it', out.stdout + out.stderr)
    truncated(record(store, A))
    out = install(env, one, '--accept-new-permissions', '--allow-downgrade', ok=False)
    check(out.returncode == 0 and '@1.1@' in record(store, A).name, 'damaged: --allow-downgrade puts the older one', out.stdout + out.stderr)

    print('the key of the app: a package of another key is never a first install')
    work, env, store = lab('u-key')
    rec, key = record(store, A), store / 'apps' / A / 'trust'
    mine, other, had = pack(work, env, A, '2', 2, 'two'), pack(work, env, A, '3', 3, 'other', secret=42), key.read_bytes()
    root = had.index(b'ed25519:') + len(b'ed25519:')
    cases = {
        'whole': had,
        'empty': b'',
        'cut in the middle': had[:len(had) // 2],
        'cut before the last character': had[:-1],
        'the word root damaged': had.replace(b'root=', b'rOot='),
        'the key damaged': had[:root] + b'zz' + had[root + 2:],
        'the floor damaged': had.replace(b'floor=', b'floor=x'),
        'not text': had + b'\xff\n',
        'other text': b'this is another file\n',
        'missing': None,
    }
    for what, now in cases.items():
        if now is None:
            key.unlink()
        else:
            key.write_bytes(now)
        for who, pkg in (('another key', other), ('the same key', mine)):
            if what == 'whole' and pkg == mine:
                continue
            out = install(env, pkg, ok=False)
            said = f'panpak remove {A}' in out.stderr or what == 'whole'
            check(out.returncode != 0 and 'PANPAK-E1004' in out.stderr and said and record(store, A) == rec, f'{what}: a package of {who} is refused', out.stdout + out.stderr)
            check((key.read_bytes() if key.exists() else None) == now, f'{what}: the file is as it was')
        key.write_bytes(had)
    if os.geteuid() == 0:
        isolation.skip_part('record_unreadable: a key file that cannot be read', 'root reads it')
    else:
        key.chmod(0)
        for who, pkg in (('another key', other), ('the same key', mine)):
            out = install(env, pkg, ok=False)
            check(out.returncode != 0 and record(store, A) == rec, f'not given by the system: a package of {who} is refused', out.stdout + out.stderr)
        said = run([PANPAK, 'list'], env).stdout + run([PANPAK, 'doctor'], env, ok=False).stdout
        check(said.count("author's key could not be read now") == 2 and 'panpak remove' not in said, 'not given by the system: list and doctor do not ask for a removal', said)
        key.chmod(0o644)

    print('the way out: removed by the person, installed again, with its data')
    data = store / 'userdata' / A / 'data' / 'kept'
    data.parent.mkdir(parents=True, exist_ok=True)
    data.write_text('mine')
    key.write_bytes(b'')
    listed, doctor = run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout
    check("author's key is damaged" in listed and f"KO   {A}: the record of its author's key is damaged" in doctor, 'list and doctor say it', listed + doctor)
    run([PANPAK, 'remove', '--yes', A], env)
    check(data.read_text() == 'mine', 'the removal leaves the data')
    out = run([PANPAK, 'install', '--yes', mine], env, ok=False)
    check(out.returncode != 0 and not (store / 'apps' / A / 'current').exists(), '--yes alone does not say whom to trust', out.stdout + out.stderr)
    out = install(env, mine, ok=False)
    check(out.returncode == 0 and starts(env, A)[0] and data.read_text() == 'mine', 'installed again by a choice of the person: it starts, with its data', out.stdout + out.stderr)
    out = install(env, pack(work, env, 'org.example.fresh', '1', 1, 'new', secret=42), ok=False)
    check(out.returncode == 0, 'an app that was never installed is installed as always', out.stdout + out.stderr)

    work, env, store = lab('u-key-staged')
    first, key = record(store, A), store / 'apps' / A / 'trust'
    install(env, pack(work, env, A, '2', 2, 'two'))
    second = record(store, A)
    link(store, A, 'current', first)
    link(store, A, 'pending', second)
    key.write_bytes(key.read_bytes().replace(b'floor=', b'floor=x'))
    out = run([PANPAK, 'apply', A], env, ok=False)
    check(out.returncode != 0 and record(store, A) == first and record(store, A, 'pending') == second, 'no floor: a staged version is not applied half way', out.stdout + out.stderr)

    print('missing files, and the way out that is said')
    for tag, over in (('same', 1), ('later', 2)):
        work, env, store = lab(f'u-files-{tag}')
        one = pack(work, env, A, '1.1', 2, 'one', previous=work / 'v1.panpak')   # a release with a history
        install(env, one)
        two = pack(work, env, A, '1.2', 3, 'two', previous=one)
        tree = store / 'trees' / root_of(record(store, A))
        tree.chmod(0o755)   # a folder that cannot be written cannot be moved
        tree.rename(store / 'moved')
        listed, doctor = run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout
        check('its files are missing: install the app again' in listed, 'list does not say ok', listed)
        check(f'KO   {A}: its files are missing' in doctor, 'doctor says it', doctor)
        out = install(env, one if over == 1 else two, ok=False)
        check(out.returncode == 0 and starts(env, A)[0], f'the {tag} version is installed again and starts', out.stdout + out.stderr)

    for d in sorted((ROOT / 'target' / 'tmp-tests').glob('panpak-gcu-u-*')):
        subprocess.run(['chmod', '-R', 'u+w', str(d)], check=False)
        shutil.rmtree(d, ignore_errors=True)
    if LEFT:
        sys.exit('FAILED:\n' + '\n'.join(LEFT))
    print('what this panpak cannot read is kept, and said PASS')


if __name__ == '__main__':
    main()
