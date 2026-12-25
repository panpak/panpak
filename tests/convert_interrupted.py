#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A conversion that is stopped leaves nothing, and a package is there whole or not at all, with real binaries.

`convert` unpacks in a folder of the cache and `pack` writes the package. Before, a stop (Ctrl+C, a kill, a power cut) left the folder for ever and a package cut in the middle under
its final name, in the place of the one that was there. Checked, with SIGINT, SIGTERM, SIGHUP and SIGKILL, while the AppImage is being unpacked and while the package is
being written: the output folder is as it was, and the earlier package has the same bytes; after the first three the work folder is gone at once and the program
ended by that signal; after a SIGKILL it goes with the next conversion, or with `panpak gc`; the folder of a conversion that is running is never touched, nor one that an
earlier panpak made. `pack` and its patches file are checked too. A power cut cannot be tried here: the file has no name until it is on the disk (panpak/src/outfile.rs).
"""
import contextlib
import hashlib
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

import isolation
import appimage_head

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.interrupted'
PANPAK = BIN / 'panpak'
ASKED = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)   # the person or the system asks the program to end
SECRET = bytes([44]) * 32
SIGNER = '''import sys, time
from pathlib import Path
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
msg = sys.stdin.buffer.read()
Path(sys.argv[1]).write_text('asked')
time.sleep(float(sys.argv[2]))
sys.stdout.buffer.write(Ed25519PrivateKey.from_private_bytes(bytes([44]) * 32).sign(msg))
'''


def wait_for(cond, what, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        if cond():
            return
        time.sleep(0.005)
    raise AssertionError(f'not seen in {seconds} s: {what}')


def end_all(started):
    """Nothing that this test started stays alive when it fails (one is stopped, another sleeps). Only the ones still running: a number that is free may be of another program."""
    for p in started:
        if p.poll() is not None:
            continue
        with contextlib.suppress(ProcessLookupError):
            os.killpg(p.pid, signal.SIGKILL)


def signals(ignore_hup):
    """In the new process: as in a terminal, whatever who started this test had ignored."""
    for s in ASKED:
        signal.signal(s, signal.SIG_IGN if ignore_hup and s == signal.SIGHUP else signal.SIG_DFL)


def listing(d):
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(d.iterdir())}


def main():
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    public = Ed25519PrivateKey.from_private_bytes(SECRET).public_key().public_bytes_raw().hex()
    base = ROOT / 'target' / 'test-work'
    base.mkdir(parents=True, exist_ok=True)
    started = []
    with tempfile.TemporaryDirectory(prefix='panpak-interrupted-', dir=base) as tmp, contextlib.ExitStack() as at_end:
        at_end.callback(end_all, started)
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CACHE_HOME=str(tmp / 'cache'), XDG_CONFIG_HOME=str(tmp / 'config'), LC_ALL='C', PANPAK_NO_BACKGROUND='1')
        (tmp / 'secret.key').write_text(SECRET.hex() + '\n')
        (tmp / 'secret.key').chmod(0o600)
        (tmp / 'signer.py').write_text(SIGNER)
        src = tmp / 'src'
        (src / 'usr/bin').mkdir(parents=True)
        (src / 'usr/bin/app').write_text('#!/bin/sh\necho hi\n')
        (src / 'usr/bin/app').chmod(0o755)
        block = os.urandom(1 << 20)
        for i in range(300):
            (src / f'usr/data{i}').write_bytes(i.to_bytes(4, 'little') + block)
        image = tmp / 'app.squashfs'
        subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root', '-noD', '-noF'], check=True, capture_output=True)
        appimage_head.wrap(image)
        work, out, asked = tmp / 'cache/panpak/convert', tmp / 'out', tmp / 'asked'
        out.mkdir()
        pkg = out / 'app.panpak'

        def start(what=None, ignore_hup=False):
            asked.unlink(missing_ok=True)
            cmd = what or [PANPAK, 'convert', image, '--version', '1.0', '--id', ID, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--entry', 'usr/bin/app', '-o', pkg]
            started.append(subprocess.Popen([str(x) for x in cmd], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True,
                                            preexec_fn=lambda: signals(ignore_hup)))
            return started[-1]

        def run(*cmd):
            return subprocess.run([str(x) for x in (PANPAK, *cmd)], env=env, capture_output=True, text=True)

        def folders():
            return sorted(p.name for p in work.iterdir()) if work.exists() else []

        def whole(p):
            return run('inspect', p).returncode == 0

        def unpacking(p):
            wait_for(lambda: any(len(list((work / f).glob('usr/data*'))) > 3 for f in folders()), 'files in the work folder')

        def writes(pid):
            """Does the process have a file of the output folder open? One with no name is `<folder>/#<number> (deleted)`."""
            for f in os.listdir(f'/proc/{pid}/fd'):
                with contextlib.suppress(OSError):   # closed meanwhile
                    if os.readlink(f'/proc/{pid}/fd/{f}').startswith(f'{out}/'):
                        return True
            return False

        def packing(p):
            def reached():
                assert p.poll() is None, f'the conversion ended before it was seen writing: {p.communicate()}'
                return writes(p.pid)
            wait_for(reached, 'the package is being written')

        def end(p, sig, what, before):
            os.kill(p.pid, sig)
            said = p.communicate(timeout=30)
            assert p.returncode == -sig, f'{what}: ended with {p.returncode}: {said}'
            assert 'PANPAK-' not in said[1], f'{what}: an error of its own making was printed: {said[1]}'
            assert listing(out) == before, f'{what}: the output folder changed: {listing(out)}'

        for earlier in (False, True):
            if earlier:
                p = start()
                said = p.communicate(timeout=120)
                assert p.returncode == 0 and whole(pkg) and pkg.stat().st_mode & 0o777 == 0o755, said
                assert folders() == [], folders()
            before = listing(out)
            for when, reach in (('while it unpacks', unpacking), ('while it writes the package', packing)):
                for sig in ASKED:
                    p = start()
                    reach(p)
                    end(p, sig, f'{sig.name} {when}', before)
                    assert folders() == [], f'{sig.name} {when}: left {folders()}'
                p = start()
                reach(p)
                end(p, signal.SIGKILL, f'SIGKILL {when}', before)
                left = folders()
                assert len(left) == 1, left
                # Nobody holds it: the next conversion takes it away. That one, stopped in the middle but alive, is held: the collection leaves it, with one of an earlier panpak.
                p = start()
                wait_for(lambda: folders() and left[0] not in folders(), 'the folder that was left behind goes')
                unpacking(p)
                os.kill(p.pid, signal.SIGSTOP)
                running = folders()
                (work / 'unpack-old123').mkdir()
                said = run('gc').stdout
                assert folders() == running + ['unpack-old123'] and 'unpack-old123' in said and 'unfinished' not in said, (said, folders())
                os.kill(p.pid, signal.SIGKILL)
                p.communicate(timeout=30)
                said = run('gc', '--dry-run').stdout
                assert 'would remove 1 unfinished conversion' in said and 'nothing to collect' not in said and folders() == running + ['unpack-old123'], (said, folders())
                said = run('gc').stdout
                assert 'removed 1 unfinished conversion' in said and folders() == ['unpack-old123'], (said, folders())
                (work / 'unpack-old123').rmdir()
                assert listing(out) == before, listing(out)
            print(f'  convert, {"over an earlier package" if earlier else "a new package"}: Ctrl+C, kill, end of the session: the output folder is as it was, and no work folder stays')

        # The end of a session (the request to end, and the hang-up right after it), and a terminal that is closed (the hang-up, twice).
        before = listing(out)
        for first in (signal.SIGTERM, signal.SIGHUP):
            p = start()
            unpacking(p)
            os.kill(p.pid, first)
            time.sleep(0.01)
            with contextlib.suppress(ProcessLookupError):
                os.kill(p.pid, signal.SIGHUP)
            p.communicate(timeout=30)
            assert p.returncode == -first and folders() == [] and listing(out) == before, (first, p.returncode, folders())

        # A signal that the caller ignores (nohup) does not stop it.
        p = start(ignore_hup=True)
        unpacking(p)
        os.kill(p.pid, signal.SIGHUP)
        said = p.communicate(timeout=120)
        assert p.returncode == 0 and whole(pkg) and folders() == [], (p.returncode, said, folders())
        print('  a hang-up that the caller ignores does not stop a conversion')

        # `pack` from a folder, with its patches: stopped when both are complete and only the signature is missing.
        tree = tmp / 'tree'
        shutil.copytree(src, tree)
        (tree / 'panpak.toml').write_text(f'[app]\nid="{ID}"\nname="T"\nversion="1"\nentry="usr/bin/app"\n')
        p1, p2 = tmp / 'p1.panpak', out / 'p2.panpak'
        recovery = 'blake3:' + 'ab' * 32
        r = run('pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', tmp / 'secret.key', '--recovery', recovery, '-o', p1)
        assert r.returncode == 0, r.stderr
        data = tree / 'usr/data1'
        was = data.read_bytes()
        data.write_bytes(was[:100_000] + b'other' + was[100_005:])   # not at the end: a last chunk under 4 KiB gets no patch

        def pack(seconds):
            signer = f'{sys.executable} {tmp}/signer.py {asked} {seconds}'
            return [PANPAK, 'pack', tree, '--stub', BIN / 'panpak-stub', '--previous', p1, '--sign-command', signer, '--public-key', f'ed25519:{public}', '--recovery', recovery, '-o', p2]

        for earlier in (False, True):
            if earlier:
                p = start(pack(0))
                said = p.communicate(timeout=60)
                assert p.returncode == 0 and whole(p2), said
                assert {'p2.panpak', 'p2.panpak.patches'} <= set(listing(out)), (listing(out), said)
            before = listing(out)
            for sig in (*ASKED, signal.SIGKILL):
                p = start(pack(20))
                wait_for(asked.exists, 'the question for a signature')
                os.kill(p.pid, sig)
                p.wait(timeout=30)
                os.killpg(p.pid, signal.SIGKILL)   # the signer, still asleep
                p.communicate(timeout=30)
                assert p.returncode == -sig and listing(out) == before, f'pack, {sig.name}: {p.returncode} {listing(out)}'
        print('  pack: a stop before the signature leaves neither the package nor its patches, and the earlier ones have the same bytes')
        print('a conversion that is stopped PASS')


if __name__ == '__main__':
    main()
