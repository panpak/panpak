#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A release made by `panpak release` and installed by `install-runtime` (RELEASE.md).

- The `.sha256` beside the tarball is SHA-256 in the format of `sha256sum`: `sha256sum -c` accepts it.
- `install-runtime <tarball> --release-key <key>` installs it in an isolated store.
- A `.sha256` that does not match (zeros, or the SHA-256 of other bytes) refuses the tarball, and nothing is installed.
- The `.sig` is a signature with a label, for one archive, version and target: a signature of the bytes alone, the signature of a package with the same key, and a good one with another version, target
  or archive are refused, and nothing is installed, not even the pin. So is a release for another architecture, and an archive whose VERSION is not the signed one.
- A release has every program that `build.sh` builds: with one missing, `panpak release` stops, names it and writes nothing.
- An older release is refused with both versions, and nothing changes, unless `--allow-downgrade` is given; the same version and a newer one go in.
"""
import hashlib
import io
import tarfile
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

TARGET = 'x86_64-unknown-linux-musl'


def run(args, env, cwd=None, ok=True):
    p = subprocess.run([str(x) for x in args], env=env, cwd=cwd, capture_output=True, text=True, timeout=120)
    assert (p.returncode == 0) == ok, p.stdout + p.stderr
    return p


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-release-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'),
                   LC_ALL='C', SOURCE_DATE_EPOCH='1700000000')
        # `panpak release` takes the binaries from target/<triple>/release of the folder it runs in: a folder with the binaries of this build.
        work = tmp / 'work'
        rel = work / 'target' / TARGET / 'release'
        rel.mkdir(parents=True)
        for b in ('panpak', 'panpak-stub'):
            shutil.copy2(BIN / b, rel / b)
        (rel / 'panpak-sandbox-helper').write_text('#!/bin/sh\nexit 1\n')
        key = run([BIN / 'panpak', 'key', 'new', '-o', tmp / 'release.key'], env).stdout
        public = next(line.split()[1] for line in key.splitlines() if line.startswith('key:'))
        out = tmp / 'dist'
        # The programs that build.sh builds, from its own command: all of them are in a release, and without one there is none.
        built = re.findall(r'-p (panpak[a-z-]*)', next(l for l in (ROOT / 'build.sh').read_text().splitlines() if l.startswith('cargo build ')))
        assert len(built) >= 3, built
        for b in built:
            (rel / b).rename(tmp / 'away')
            p = run([BIN / 'panpak', 'release', '--version', '9.9.9', '--secret-file', tmp / 'release.key', '--target', TARGET, '--out-dir', out], env, cwd=work, ok=False)
            assert f'release/{b} cannot be read; nothing was made' in p.stderr and not out.exists(), (b, p.stderr)
            (tmp / 'away').rename(rel / b)
        print('panpak release stops when a program of the build is missing PASS')
        # The official key of the Panpak app does not exist yet, so no build is official; a key given for a build of one's own is refused by itself.
        official = [BIN / 'panpak', 'release', '--official', '--version', '9.9.9', '--secret-file', tmp / 'release.key', '--target', TARGET, '--out-dir', out]
        for own, says in (({}, 'this is not an official build'), ({'PANPAK_APP_KEY': 'x'}, 'PANPAK_APP_KEY is set')):
            p = run(official, {**env, **own}, cwd=work, ok=False)
            assert says in p.stderr and not out.exists(), p.stderr
        print('panpak release --official stops without the official key, and with a key of your own PASS')
        run([BIN / 'panpak', 'release', '--version', '9.9.9', '--secret-file', tmp / 'release.key', '--target', TARGET, '--out-dir', out], env, cwd=work)
        tar = out / f'panpak-9.9.9-{TARGET}.tar.gz'
        sidecar = Path(str(tar) + '.sha256')
        with tarfile.open(tar) as t:
            assert sorted(Path(n).name for n in t.getnames()) == sorted([*built, 'VERSION']), t.getnames()
        line = sidecar.read_text()
        assert line == f'{hashlib.sha256(tar.read_bytes()).hexdigest()}  {tar.name}\n', line
        run(['sha256sum', '-c', sidecar.name], env, cwd=out)
        print('the .sha256 of a release is SHA-256 and sha256sum -c accepts it PASS')

        # A sidecar that does not match refuses the tarball (the error is the one of the hash) and nothing is written: no pin, no runtime, no copy of panpak.
        good = line
        for bad in ('0' * 64 + f'  {tar.name}\n', hashlib.sha256(b'other').hexdigest() + f'  {tar.name}\n'):
            sidecar.write_text(bad)
            p = run([BIN / 'panpak', 'install-runtime', tar, '--release-key', public], env, ok=False)
            assert 'SHA-256 mismatch' in p.stderr, p.stderr
            store = tmp / 'data/panpak'
            assert not (store / 'runtimes').exists() and not (store / 'bin').exists(), 'nothing installed'
        sidecar.write_text(good)
        print('a .sha256 that does not match refuses the tarball and installs nothing PASS')

        # The signature: one label, one archive, one version, one target.
        sig = Path(str(tar) + '.sig')
        text = sig.read_text()
        lines = dict(line.split('=') for line in text.splitlines()[1:])
        assert text.startswith('panpak/release/v1\n') and lines['version'] == '9.9.9' and lines['target'] == TARGET, text
        assert lines['sha256'] == hashlib.sha256(tar.read_bytes()).hexdigest(), text
        sk = Ed25519PrivateKey.from_private_bytes(bytes.fromhex((tmp / 'release.key').read_text().strip()))

        def message(version, target, sha):
            m = b'panpak/release/v1\0'
            for s in (version, target):
                m += struct.pack('<H', len(s)) + s.encode()
            return m + bytes.fromhex(sha)

        assert sk.sign(message('9.9.9', TARGET, lines['sha256'])).hex() == lines['signature'], 'the message of RELEASE.md'

        def refused(new, why, path=tar):
            Path(str(path) + '.sig').write_bytes(new if isinstance(new, bytes) else new.encode())
            p = run([BIN / 'panpak', 'install-runtime', path, '--release-key', public], env, ok=False)
            assert why in p.stderr, (why, p.stderr)
            assert not (tmp / 'data/panpak/runtimes').exists(), 'nothing installed, no pin'

        def with_signature(b):
            return text.replace(lines['signature'], b.hex())

        raw = tar.read_bytes()
        refused(sk.sign(raw), 'not of the form')                                        # the form of before
        refused(with_signature(sk.sign(raw)), 'invalid release signature')              # the bytes alone, without a label
        refused(with_signature(sk.sign(bytes.fromhex(lines['sha256']))), 'invalid release signature')
        tree = tmp / 'tree'
        tree.mkdir()
        (tree / 'app').write_text('#!/bin/sh\n')
        (tree / 'app').chmod(0o755)
        (tree / 'panpak.toml').write_text('[app]\nid = "org.example.sig"\nname = "Sig"\nversion = "1"\nentry = "app"\n')
        run([BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'release.key', '-o', tmp / 'p.panpak'], env)
        package = (tmp / 'p.panpak').read_bytes()
        of_package = package[-80 - 64:-80]
        man_off, man_len = struct.unpack('<QQ', package[-80 + 32:-80 + 48])
        version, flags = struct.unpack('<II', package[-80 + 8:-80 + 16])
        sk.public_key().verify(of_package, b'panpak/package/v1\0' + struct.pack('<II', version, flags) + package[-32:] + package[man_off:man_off + man_len])
        refused(with_signature(of_package), 'invalid release signature')     # the signature of a package, with the same key
        refused(text.replace('version=9.9.9', 'version=9.9.8'), 'invalid release signature')
        refused(text.replace(TARGET, 'aarch64-unknown-linux-musl'), 'invalid release signature')
        refused(text.replace(lines['sha256'], '0' * 64), 'of another archive')
        # Signed for real, but for another machine, or for a version that the archive is not.
        for version, target, why in (('9.9.9', 'riscv64-unknown-linux-musl', 'this release is for riscv64'), ('1.0.0', TARGET, 'entry outside panpak-1.0.0-')):
            new = text.replace('9.9.9', version).replace(TARGET, target).replace(lines['signature'], sk.sign(message(version, target, lines['sha256'])).hex())
            sig.write_text(new)
            p = run([BIN / 'panpak', 'install-runtime', tar, '--release-key', public], env, ok=False)
            assert why in p.stderr, (why, p.stderr)
            left = tmp / 'data/panpak/runtimes'
            assert not left.exists() or not list(left.iterdir()), f'something stayed: no runtime, no pin, no staging: {list(left.iterdir())}'
        sig.write_text(text)
        # Signed for real too, but the archive says another version inside its folder, has a file beside the folder, or a link that leads out of it.
        for what, why in (('version', 'is not the release 9.9.9'), ('beside', 'entry outside panpak-9.9.9-'), ('link', 'or not a plain file')):
            other = tmp / what / tar.name
            other.parent.mkdir()
            with tarfile.open(tar) as old, tarfile.open(other, 'w:gz') as new:
                if what == 'link':
                    link = tarfile.TarInfo(f'panpak-9.9.9-{TARGET}')
                    link.type, link.linkname = tarfile.SYMTYPE, str(tmp / 'outside')
                    (tmp / 'outside').mkdir()
                    new.addfile(link)
                for m in old.getmembers():
                    data = old.extractfile(m).read() if m.isfile() else b''
                    if what == 'version' and m.name.endswith('/VERSION'):
                        data = b'1.0.0'
                        m.size = len(data)
                    new.addfile(m, io.BytesIO(data))
                    if what == 'beside' and m.name.endswith('/panpak-stub'):
                        m.name = 'panpak-stub'
                        new.addfile(m, io.BytesIO(data))
            sha = hashlib.sha256(other.read_bytes()).hexdigest()
            Path(f'{other}.sha256').write_text(f'{sha}  {other.name}\n')
            Path(f'{other}.sig').write_text(text.replace(lines['sha256'], sha).replace(lines['signature'], sk.sign(message('9.9.9', TARGET, sha)).hex()))
            p = run([BIN / 'panpak', 'install-runtime', other, '--release-key', public], env, ok=False)
            assert why in p.stderr, (why, p.stderr)
            left = tmp / 'data/panpak/runtimes'
            assert not left.exists() or not list(left.iterdir()), f'something stayed: {list(left.iterdir())}'
            assert what != 'link' or not list((tmp / 'outside').iterdir()), 'a file was written through the link'
        print('a signature without the label, of a package, or of another archive, version or target is refused PASS')

        p = run([BIN / 'panpak', 'install-runtime', tar, '--release-key', public], env)
        store = tmp / 'data/panpak'
        assert (store / 'runtimes/release-key').read_text().strip() == public, p.stdout
        assert (store / 'bin/panpak').read_bytes() == (BIN / 'panpak').read_bytes()
        assert (store / 'bin/panpak-sandbox-helper').read_bytes() == (rel / 'panpak-sandbox-helper').read_bytes()
        print('install-runtime installs a release checked with SHA-256 and its signature PASS')

        def release(version):
            # Each release has a `panpak` of its own bytes, so that the test sees which one is in the store.
            (rel / 'panpak').write_bytes((BIN / 'panpak').read_bytes() + version.encode())
            run([BIN / 'panpak', 'release', '--version', version, '--secret-file', tmp / 'release.key', '--target', TARGET, '--out-dir', out], env, cwd=work)
            return out / f'panpak-{version}-{TARGET}.tar.gz'

        def state():
            # Not `panpak.version`: every command that may change the installation writes it when it is missing (what the copy in the store says of itself).
            return {str(p.relative_to(store)): (p.read_bytes(), p.stat().st_ino) for p in store.rglob('*')
                    if p.is_file() and not p.is_symlink() and p.name != 'panpak.version'}

        def install(version, *options, ok=True):
            return run([BIN / 'panpak', 'install-runtime', releases[version], *options], env, ok=ok)

        def inside():
            return (store / 'bin/panpak').read_bytes()[len((BIN / 'panpak').read_bytes()):].decode(), (store / 'runtimes/release').read_text()

        def refused_as_older(version, have):
            before = state()
            p = install(version, ok=False)
            assert f'this is Panpak {version}, older than the installed one ({have}): nothing was installed' in p.stderr, p.stderr
            assert 'PANPAK-E4001' in p.stderr and '--allow-downgrade' in p.stderr, p.stderr
            assert state() == before, 'a refused release changed the store'

        releases = {v: release(v) for v in ('9.9.10-rc1', '9.9.8', '9.9.10', '0.0.9')}
        releases['9.9.9'] = tar
        assert (store / 'runtimes/release').read_text() == '9.9.9\n'
        refused_as_older('9.9.8', '9.9.9')
        install('9.9.9')
        install('9.9.10')
        assert inside() == ('9.9.10', '9.9.10\n'), inside()
        refused_as_older('9.9.9', '9.9.10')
        refused_as_older('9.9.10-rc1', '9.9.10')
        install('9.9.8', '--allow-downgrade')
        assert inside() == ('9.9.8', '9.9.8\n'), inside()
        install('9.9.9')     # from the older one, a newer one goes in without the option
        # The option opens this check only: a bad signature stays refused.
        good_sig = Path(f"{releases['9.9.8']}.sig").read_text()
        Path(f"{releases['9.9.8']}.sig").write_text(good_sig.replace('version=9.9.8', 'version=9.9.7'))
        assert 'invalid release signature' in install('9.9.8', '--allow-downgrade', ok=False).stderr
        # Without the record (an installation of before), or with one that cannot be read or says less, the programs say their version.
        program = run([BIN / 'panpak', '--version'], env).stdout.split()[1]
        for record in (None, b'\xff\xfe', b'../x\n', b'', b'0.0.1\n'):
            (store / 'runtimes/release').unlink(missing_ok=True)
            if record is not None:
                (store / 'runtimes/release').write_bytes(record)
            run([store / 'bin/panpak', 'list'], env)
            refused_as_older('0.0.9', program)
        # A copy in the store newer than the record and than the `panpak` that runs: a build from the sources, or a downgrade that stopped half way.
        (store / 'bin/panpak.version').write_text('9.9.10 1\n')
        refused_as_older('9.9.10-rc1', '9.9.10')
        install('9.9.10')
        assert inside() == ('9.9.10', '9.9.10\n'), inside()
        # The first use, in an empty store: older than the `panpak` that runs is refused too, and no key is pinned.
        empty = dict(env, HOME=str(tmp / 'new'), XDG_DATA_HOME=str(tmp / 'new/data'))
        (tmp / 'new').mkdir()
        p = run([BIN / 'panpak', 'install-runtime', releases['0.0.9'], '--release-key', public], empty, ok=False)
        assert f'this is Panpak 0.0.9, older than the installed one ({program})' in p.stderr, p.stderr
        assert not (tmp / 'new/data/panpak/runtimes').exists(), 'nothing installed, no pin'
        # A stop at the first file (a folder in its place): the version is written already, so an older release does not go over a half of this one.
        abi = next(p.parent.name for p in (store / 'runtimes').glob('*/panpak-stub'))
        (tmp / 'new/data/panpak/runtimes' / abi / 'panpak-stub/x').mkdir(parents=True)
        run([BIN / 'panpak', 'install-runtime', releases['9.9.10'], '--release-key', public], empty, ok=False)
        assert (tmp / 'new/data/panpak/runtimes/release').read_text() == '9.9.10\n'
        assert 'PANPAK-E4001' in run([BIN / 'panpak', 'install-runtime', releases['9.9.9']], empty, ok=False).stderr
        print('an older release is refused and changes nothing, without --allow-downgrade PASS')


if __name__ == '__main__':
    main()
