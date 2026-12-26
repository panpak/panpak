#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A record that this panpak cannot read is not a record that is not there (PANPAK-FORMAT.md 6.8), with real binaries in isolated stores.

The record of an installed version can be of a newer panpak (a critical field that this one does not know), damaged, or under a name that does not say its files. Checked:
the collection takes nothing of such an app, also when it runs after the removal of another app, and takes nothing at all when the name does not help; an app that is
really removed is still collected; a staged version of a newer panpak stays staged; an older package never takes the place of a version that cannot be read; `list` and
`doctor` say which case it is, and that the files are missing when they are. A link of an app that this panpak does not know keeps the version that it names; a rollback says when
the last version that worked cannot be used; what `list` and `doctor` advise (`panpak repair`, and the command that it names when the server has moved on) works.
"""
import fcntl
import os
from pathlib import Path
import re
import shlex
import shutil
import socket
import struct
import subprocess
import sys
import time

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


def pack(work, env, app_id, version, revision, body='payload', previous=None, secret=41, url=None, permissions=''):
    tree = work / f'tree-{app_id}-{version}-{secret}'
    key, public = work / f'secret-{secret}.key', Ed25519PrivateKey.from_private_bytes(bytes([secret]) * 32).public_key().public_bytes_raw().hex()
    key.write_text((bytes([secret]) * 32).hex() + '\n')
    key.chmod(0o600)
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "{body}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'data.bin').write_bytes((body.encode() + bytes(range(256))) * 700)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{app_id}"\nname="T"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{public}"\n' + (f'url="{url}"\n' if url else '') + f'[release]\nrevision={revision}\n{permissions}')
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


def runs(env, line):
    ok, said = starts(env, A)
    return ok and line in said.splitlines()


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

    for tag, spoil in (('damaged', truncated), ('missing', Path.unlink)):
        work, env, store = lab(f'u-back-{tag}')
        first = record(store, A)
        install(env, pack(work, env, A, '2', 2, 'two'))
        second = record(store, A)
        link(store, A, 'last_good', first)
        install(env, pack(work, env, A, '3', 3, 'three'))
        spoil(first)
        out = run([PANPAK, 'rollback', A], env, ok=False)
        said = [out.stdout.find('that worked is damaged or missing: going back to version 2'), out.stdout.find('Back to T 2')]
        check(out.returncode == 0 and record(store, A) == second and -1 < said[0] < said[1], f'the version to go back to is {tag}: the previous one comes back, and that is said first', out.stdout + out.stderr)

    work, env, store = lab('u-back-link')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    good = store / 'apps' / A / 'last_good'
    for tag, make in (('absolute', lambda: good.symlink_to(first)), ('a file', lambda: good.write_text('x'))):
        make()
        second = record(store, A)
        out = run([PANPAK, 'rollback', A], env, ok=False)
        check(out.returncode != 0 and record(store, A) == second and 'cannot be read' in out.stderr, f'the link to it cannot be read ({tag}): nothing changes', out.stdout + out.stderr)
        good.unlink()
    link(store, A, 'last_good', first)
    if os.geteuid() == 0:
        isolation.skip_part('record_unreadable: a rollback to a record that cannot be read', 'root reads it')
    else:
        first.chmod(0)
        out = run([PANPAK, 'rollback', A], env, ok=False)
        first.chmod(0o644)
        check(out.returncode != 0 and record(store, A) == second and 'could not be read now' in out.stderr, 'the system does not give it: nothing changes', out.stdout + out.stderr)
    truncated(first)
    out = run([PANPAK, 'rollback', A], env, ok=False)
    check(out.returncode != 0 and record(store, A) == second and 'is damaged, and no other version can be used now' in out.stderr, 'damaged, and it is the only one: nothing changes, and that is said', out.stdout + out.stderr)

    print('a link that this panpak does not know')
    for tag, spoil in (('readable', None), ('of a newer Panpak', newer), ('damaged', truncated)):
        work, env, store = lab('u-link')
        first = record(store, A)
        with_extras(store, root_of(first))
        install(env, pack(work, env, A, '2', 2, 'two'))
        second = record(store, A)
        link(store, A, 'pinned-by-the-person', first)
        install(env, pack(work, env, A, '3', 3, 'three'))
        (store / 'apps' / A / 'previous').unlink()
        if spoil:
            spoil(first)
        run(gc, env)
        left = things(store)
        kept = {f'packages/{first.name}', f'trees/{root_of(first)}', f'farms/{root_of(first)}', f'captured/{root_of(first)}.toml', f'pyc/{root_of(first)}'}
        check(kept <= left, f'{tag}: the version that it names stays, with its files', kept - left)
        check(not any(root_of(second) in t for t in left), f'{tag}: a version that nothing names goes', [t for t in left if root_of(second) in t])
    work, env, store = lab('u-link-chain')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    (store / 'apps' / A / 'of-the-future').symlink_to('previous')
    link(store, A, 'last_good', record(store, A))   # so `previous` is not kept for itself
    run(gc, env)
    check(any(root_of(first) in t for t in things(store)), 'one that leads to a record through another link keeps it')
    work, env, store = lab('u-link-odd')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    (store / 'apps' / A / 'previous').unlink()
    before = things(store)
    odd = store / 'apps' / A / 'of-the-future'
    odd.symlink_to(first)
    out = run(gc, env).stdout
    check(things(store) == before and 'does not know the link of-the-future' in out, 'one that cannot be followed: the whole app stays', out)
    odd.unlink()
    left_by_a_stop = store / 'apps' / A / 'current.tmp999999'
    left_by_a_stop.symlink_to(f'../../packages/{first.name}')
    if os.geteuid() == 0:
        isolation.skip_part('record_unreadable: the folder of an app that cannot be listed', 'root lists it')
    else:
        (store / 'apps' / A).chmod(0o300)
        out = run(gc, env).stdout
        (store / 'apps' / A).chmod(0o755)
        check(things(store) == before, 'the folder of the app cannot be listed: the whole app stays', out)
    away = work / 'a-disk'
    (store / 'apps' / A).rename(away)
    (store / 'apps' / A).symlink_to(work / 'not-mounted')
    out = run(gc, env).stdout
    check(things(store) == before and 'its folder cannot be read' in out, 'the folder of the app is a link to a disk that is not there: the whole app stays', out)
    (store / 'apps' / A).unlink()
    away.rename(store / 'apps' / A)
    run(gc, env)
    check(not any(root_of(first) in t for t in things(store)), 'what a stop left of a link that is known keeps nothing')

    print('a record that no link names')
    unread = [('not given by the system', lambda r: r.chmod(0), True)] if os.geteuid() else []
    for tag, spoil, stays in (('of a newer Panpak', newer, True), ('damaged', truncated, False), *unread):
        work, env, store = lab('u-nolink')
        first = record(store, A)
        install(env, pack(work, env, A, '2', 2, 'two'))
        (store / 'apps' / A / 'previous').unlink()
        spoil(first)
        out = run(gc, env).stdout
        check(any(root_of(first) in t for t in things(store)) == stays and ('no link names' in out) == stays, f'{tag}: {"it stays, and that is said" if stays else "it goes"}', out)
    work, env, store = lab('u-dropped')
    first = record(store, A)
    install(env, pack(work, env, A, '2', 2, 'two'))
    newer(first)
    link(store, A, 'last_good', record(store, A))   # the installed version has worked: the previous one is not kept
    run(gc, env)
    check(not any(root_of(first) in t for t in things(store)), 'a previous version of a newer Panpak that is not needed any more goes, as any other')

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
        'the recovery commitment damaged': had.replace(b'recovery=blake3:', b'recovery=blake3:x'),
        'the floor damaged': had.replace(b'floor=', b'floor=x'),
        'a second floor, damaged': had + b'floor=x\n',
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
            check('asks before it gives it to an app that it cannot confirm' in out.stderr, f'{what}: what a removal means for the data is said', out.stderr)
            check((key.read_bytes() if key.exists() else None) == now, f'{what}: the file is as it was')
        if what != 'whole':
            ok, said = starts(env, A)
            check(not ok and 'PANPAK-E1004' in said and 'asks before it gives it to an app that it cannot confirm' in said and 'unauthorized' not in said, f'{what}: the start says what it is, not that the package is of somebody else', said)
        key.write_bytes(had)
    print('a key file of a newer Panpak, or with a key of a type that this one does not know')
    line = had.index(b'format=1\n')
    of_the_future = {
        'a higher format': had.replace(b'format=1\n', b'format=3\n'),
        'a higher format, with lines of its own': b'format=7\n[keys]\nroot = "ed448:AbC"\n',
        'a higher format, cut': had[:line] + b'format=3\nroo',
        'a key of another type': had[:root - len(b'ed25519:')] + b'ml-dsa-65:' + had[root:],
        'a commitment of another type': had.replace(b'recovery=blake3:', b'recovery=sha3-256:'),
    }
    for what, now in of_the_future.items():
        key.write_bytes(now)
        ok, started = starts(env, A)
        said = {
            'the start': started, 'list': run([PANPAK, 'list'], env).stdout, 'doctor': run([PANPAK, 'doctor'], env, ok=False).stdout,
            'update': run([PANPAK, 'update', A], env, ok=False).stderr,
            'install': install(env, mine, ok=False).stderr, 'install of another key': install(env, other, ok=False).stderr,
        }
        wrong = {n: s for n, s in said.items() if 'update Panpak' not in s or 'panpak remove' in s}
        check(not ok and not wrong, f'{what}: the app does not start, and everything says to update Panpak and never to remove the app', wrong or started)
        run(gc, env)
        check(key.read_bytes() == now and record(store, A) == rec and rec.exists(), f'{what}: the file and the app are as they were')
    key.write_bytes(had.replace(b'format=1\n', b''))
    ok, said = starts(env, A)
    check(ok and "author's key" not in run([PANPAK, 'list'], env).stdout, 'a file from before the number of the format: the app starts', said)

    print('a key file that is whole but not the one of the installed version')
    text = had.decode()
    foreign = Ed25519PrivateKey.from_private_bytes(bytes([42]) * 32).public_key().public_bytes_raw().hex()
    other_key = 'names another key than the one of the installed version'
    key.write_text(re.sub('root=ed25519:.*', f'root=ed25519:{foreign}', text))
    said = [run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout]
    check(all(other_key in s and f'panpak remove {A}' in s for s in said) and not starts(env, A)[0], 'another key: list and doctor say it, and the app does not start', said)
    # Two keys while one is replaced; a commitment that the author changed after this version, as a rollback leaves it.
    for what, now in (('two keys', re.sub('(root=ed25519:.*)', rf'\1\nroot=ed25519:{foreign}', text)), ('a later commitment', re.sub('recovery=blake3:.*', 'recovery=blake3:' + 'ab' * 32, text)), ('the right one', text)):
        key.write_text(now)
        said = run([PANPAK, 'list'], env).stdout + run([PANPAK, 'doctor'], env, ok=False).stdout
        check(starts(env, A)[0] and "author's key" not in said, f'{what}: the app starts, and no removal is advised', said)

    print('protected mode with a key file that cannot be read')
    protected = [PANPAK, 'protected', '--json']
    key.write_bytes(had.replace(b'floor=0', b'floor=9'))
    (key.parent / 'protected').write_text('9\n')
    check('"floor":9' in run([*protected, A], env).stdout.replace(' ', ''), 'whole: the app is in the mode', run([*protected, A], env).stdout)
    for what, now in (('a newer format', had.replace(b'format=1\n', b'format=3\n')), ('damaged', had.replace(b'floor=0', b'floor=x'))):
        key.write_bytes(now)
        one, every, internet = run([*protected, A], env, ok=False), run(protected, env), run([PANPAK, 'allow-internet', '--yes', A], env, ok=False)
        plain = run([PANPAK, 'protected', A], env, ok=False)
        check(plain.returncode != 0 and 'not in protected mode' not in plain.stdout and f'{A}: not known' in run([PANPAK, 'protected'], env).stdout, f'{what}: nor in the plain text', plain.stdout + plain.stderr)
        check(one.returncode != 0 and f'"unreadable":["{A}"]' in every.stdout.replace(' ', ''), f'{what}: `protected` does not say that the app is out of the mode', one.stdout + every.stdout)
        check(internet.returncode != 0 and "author's key" in internet.stderr and (key.parent / 'protected').exists(), f'{what}: `allow-internet` says why, and changes nothing', internet.stdout + internet.stderr)
    (key.parent / 'protected').unlink()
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
        ok, said = starts(env, A)
        check(not ok and 'could not be read now' in said and 'panpak remove' not in said, 'not given by the system: the start is refused and does not ask for a removal', said)
        key.chmod(0o644)
    key.unlink()
    said = [run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout, starts(env, A)[1], run([PANPAK, 'update', A], env, ok=False).stderr]
    check(all('panpak remove' in s and 'asks before it gives it to an app that it cannot confirm' in s for s in said), 'missing: list, doctor, the start and update say the same way out, and what it means for the data', said)
    key.write_bytes(had.replace(b'floor=', b'floor=x'))
    whole = newer(rec)
    said = [run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout, run([PANPAK, 'update', A], env, ok=False).stderr, install(env, mine, ok=False).stderr,
            run([PANPAK, 'allow-unsafe-versions', '--yes', A], env, ok=False).stderr]
    check(all('newer Panpak' in s and 'panpak remove' not in s for s in said), 'an app made with a newer Panpak, with a key file that this one does not read: only the newer Panpak is said', said)
    rec.write_bytes(whole)
    if os.geteuid():
        rec.chmod(0)
        said = [run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout]
        rec.chmod(0o644)
        check(all('its record could not be read now' in s and 'panpak remove' not in s for s in said), 'a record that the system does not give, with a key file that is not whole: no removal is asked', said)
    key.write_bytes(had)
    install(env, mine)
    link(store, A, 'previous', rec)
    whole = newer(record(store, A))
    key.write_bytes(had.replace(b'floor=', b'floor=x'))
    out = run([PANPAK, 'rollback', A], env, ok=False)
    check(out.returncode != 0 and 'newer Panpak' in out.stderr and 'panpak remove' not in out.stderr, 'a rollback of it says only the newer Panpak too', out.stdout + out.stderr)
    record(store, A).write_bytes(whole)
    here = record(store, A)
    key.write_bytes(had.replace(b'format=1\n', b'format=3\n'))
    out = run([PANPAK, 'rollback', A], env, ok=False)
    check(out.returncode != 0 and record(store, A) == here and 'update Panpak' in out.stderr and 'panpak remove' not in out.stderr, 'a rollback with a key file of a newer Panpak: nothing changes', out.stdout + out.stderr)
    key.write_bytes(had)

    print('the floor, for a start that names the record and not the app')
    net = 'org.example.net'
    file = pack(work, env, net, '1', 1, '$(grep -c : /proc/net/dev)', permissions='[permissions]\nnetwork = true\n')
    install(env, file)
    interfaces = lambda path: run([BIN / 'panpak-stub', 'run', path], env, ok=False).stdout.strip()
    paths = [store / 'apps' / net / 'current', record(store, net)]
    before = [interfaces(p) for p in paths]
    trust = store / 'apps' / net / 'trust'
    trust.write_text(trust.read_text().replace('floor=0', 'floor=2'))
    after = [interfaces(p) for p in paths]
    if before[0] in ('', '1'):
        isolation.skip_part('record_unreadable: the floor of a start by the path of the record', 'no network interface to take away, or no view')
    else:
        check(before[0] == before[1] and after == ['1', '1'], 'protected mode holds for both: no network', [before, after])
        # The package file by itself is not started while the record cannot be read: it is not one without a floor.
        whole = trust.read_text().replace('floor=2', 'floor=0')
        owner = store / 'userdata' / '.owners' / net
        run([PANPAK, 'sync-owner', net], env, ok=False)
        kept = owner.read_bytes()
        alone = lambda: run([file], env, ok=False).stdout.strip()
        trust.write_text(whole)
        check(alone() == before[0], 'the package file by itself: the network is there', alone())
        for what, text in [('of a newer Panpak', whole.replace('format=1', 'format=3')), ('damaged', whole.replace('floor=0', 'floor=x')),
                           ('with two floors set aside', whole + 'waived_floor=0\nwaived_floor=9\n')]:
            trust.write_text(text)
            out = run([file], env, ok=False)
            check(out.returncode != 0 and out.stdout == '' and 'PANPAK-E' in out.stderr, f'the package file by itself, the record {what}: it does not start, and says why', out.stdout + out.stderr)
            run([PANPAK, 'gc'], env, ok=False)
            run([PANPAK, 'sync-owner', net], env, ok=False)
            check(trust.read_text() == text and owner.read_bytes() == kept, f'the record {what}: neither it nor what is kept beside the data changes')
        trust.write_text(whole)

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

    print('all the files missing, with an update URL')
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        port = s.getsockname()[1]
    work, env, store = lab('u-repair')
    served = work / 'served'
    served.mkdir()
    url = f'http://127.0.0.1:{port}/remote.panpak'
    one = pack(work, env, A, '1.1', 2, 'one', previous=work / 'v1.panpak', url=url)
    two = pack(work, env, A, '1.2', 3, 'two', previous=one, url=url)
    install(env, one)
    server = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(served), str(port), 'normal'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            with socket.socket() as s:
                if s.connect_ex(('127.0.0.1', port)) == 0:
                    break
            time.sleep(0.1)
        else:
            sys.exit('the server of the test did not start')
        repair = [PANPAK, 'repair', '--allow-insecure-http', A]   # the flag only for the server of the test
        for tag, offered in (('the installed version', one), ('a later version', two)):
            shutil.copy2(offered, served / 'remote.panpak')
            tree = store / 'trees' / root_of(record(store, A))
            tree.chmod(0o755)
            tree.rename(work / f'moved-{offered.name}')
            said = run([PANPAK, 'list'], env).stdout + run([PANPAK, 'doctor'], env, ok=False).stdout
            check(said.count(f'its files are missing: run `panpak repair {A}`') == 2, 'list and doctor say what to run', said)
            out = run(repair, env, ok=False)
            if offered is one:
                check(out.returncode == 0 and runs(env, 'one'), f'the server has {tag}: repair brings every file back and the app starts', out.stdout + out.stderr)
                continue
            named = re.search(r'`panpak (install [^`]*)`', out.stderr)
            check(out.returncode != 0 and named, f'the server has {tag}: repair changes nothing and names the command', out.stdout + out.stderr)
            if named:
                out = run([PANPAK, *shlex.split(named[1]), '--allow-insecure-http', '--yes'], env, ok=False)
                check(out.returncode == 0 and '@1.2@' in record(store, A).name and runs(env, 'two'), 'that command puts the later version, and the app starts', out.stdout + out.stderr)
        # The same with one damaged file: the URL has moved on, and the command that `repair` names has to do.
        three = pack(work, env, A, '1.3', 4, 'three', previous=two, url=url)
        shutil.copy2(three, served / 'remote.panpak')
        victim = store / 'trees' / root_of(record(store, A)) / 'data.bin'
        victim.chmod(0o644)
        victim.write_bytes(b'x' * 10)
        victim.chmod(0o444)
        out = run(repair, env, ok=False)
        named = re.search(r'`panpak (install [^`]*)`', out.stderr)
        check(out.returncode != 0 and named, 'one damaged file, and the server has a later version: repair names the command', out.stdout + out.stderr)
        if named:
            out = run([PANPAK, *shlex.split(named[1]), '--allow-insecure-http', '--yes'], env, ok=False)
            whole = (store / 'trees' / root_of(record(store, A)) / 'data.bin').read_bytes() == (b'three' + bytes(range(256))) * 700
            check(out.returncode == 0 and '@1.3@' in record(store, A).name and whole and runs(env, 'three'), 'that command puts the later version with whole files, and the app starts', out.stdout + out.stderr)
    finally:
        server.terminate()
        server.wait()

    for d in sorted((ROOT / 'target' / 'tmp-tests').glob('panpak-gcu-u-*')):
        subprocess.run(['chmod', '-R', 'u+w', str(d)], check=False)
        shutil.rmtree(d, ignore_errors=True)
    if LEFT:
        sys.exit('FAILED:\n' + '\n'.join(LEFT))
    print('what this panpak cannot read is kept, and said PASS')


if __name__ == '__main__':
    main()
