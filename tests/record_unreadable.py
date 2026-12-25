#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A record that this panpak cannot read is not a record that is not there (PANPAK-FORMAT.md 6.8), with real binaries in isolated stores.

The record of an installed version can be of a newer panpak (a critical field that this one does not know), damaged, or under a name that does not say its files. Checked:
the collection takes nothing of such an app, also when it runs after the removal of another app, and takes nothing at all when the name does not help; an app that is
really removed is still collected; a staged version of a newer panpak stays staged; an older package never takes the place of a version that cannot be read; `list` and
`doctor` say which case it is, and that the files are missing when they are.
"""
import os
from pathlib import Path
import struct
import subprocess
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import sigfmt
from gc_unreadable import ROOT, lab, run
from incremental import BIN, PUBLIC

KEY = Ed25519PrivateKey.from_private_bytes(bytes([41]) * 32)
A, B = 'org.example.incremental', 'org.example.other'
PANPAK = BIN / 'panpak'
LEFT = []


def check(ok, what, detail=''):
    print(f'  {"ok  " if ok else "FAIL"} {what}')
    if not ok:
        LEFT.append(f'{what}: {str(detail).strip()[:600]}')


def pack(work, env, app_id, version, revision, body='payload'):
    tree = work / f'tree-{app_id}-{version}'
    tree.mkdir()
    (tree / 'hello').write_text(f'#!/bin/sh\necho "{body}"\n')
    (tree / 'hello').chmod(0o755)
    (tree / 'data.bin').write_bytes((body.encode() + bytes(range(256))) * 700)
    (tree / 'panpak.toml').write_text(f'[app]\nid="{app_id}"\nname="T"\nversion="{version}"\nentry="hello"\n[update]\nkey="ed25519:{PUBLIC}"\n[release]\nrevision={revision}\n')
    out = work / f'{app_id}-{version}.panpak'
    run([PANPAK, 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', work / 'secret.key', '-o', out], env)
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
    if os.geteuid() != 0:
        _, env, store = lab('u-list')
        before = things(store)
        (store / 'packages').chmod(0)
        out = run(gc, env, ok=False)
        (store / 'packages').chmod(0o755)
        check(things(store) == before, 'nothing of the store is taken', before - things(store))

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

    if os.geteuid() != 0:
        _, env, store = lab('u-key')
        rec, key = record(store, A), store / 'apps' / A / 'trust'
        had = key.read_bytes()
        key.chmod(0)
        out = install(env, two, ok=False)
        key.chmod(0o644)
        check(out.returncode != 0 and record(store, A) == rec and key.read_bytes() == had, 'the key of the app cannot be read: it is not a first install', out.stdout + out.stderr)

    print('missing files')
    _, env, store = lab('u-files')
    tree = store / 'trees' / root_of(record(store, A))
    tree.chmod(0o755)   # a folder that cannot be written cannot be moved
    tree.rename(store / 'moved')
    listed, doctor = run([PANPAK, 'list'], env).stdout, run([PANPAK, 'doctor'], env, ok=False).stdout
    check('its files are missing' in listed, 'list does not say ok', listed)
    check(f'KO   {A}: its files are missing' in doctor, 'doctor says it', doctor)

    for d in sorted((ROOT / 'target' / 'tmp-tests').glob('panpak-gcu-u-*')):
        subprocess.run(['chmod', '-R', 'u+w', str(d)], check=False)
    if LEFT:
        sys.exit('FAILED:\n' + '\n'.join(LEFT))
    print('what this panpak cannot read is kept, and said PASS')


if __name__ == '__main__':
    main()
