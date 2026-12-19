#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`panpak convert` rewrites an interpreter relative to the working folder (`.//X`) to `/t/X`, and the view has `/t` (PANPAK-FORMAT.md §7.4).

The AppImage of the test has two copies of the host's `pwd`:
- `usr/bin/pwd` (the same name: a multi-call coreutils picks the command by name): its interpreter is `.//<L>`, a copy of the host loader at `<L>` in the tree, of the same length as the host's interpreter, so the
  program starts only from the root of the tree (the shape of GIMP 3.2: `.//usr/lib64/ld-linux-x86-64.so.2`);
- `usr/bin/other`: a relative interpreter of another form (`./...`), which is left as it is and named by `convert`;
- `usr/farm/pwd` (the name `pwd` again): a relative interpreter that leads to nothing in the tree (`nowhere/...`, the shape of Cura 5.14: `lib64/ld-linux-x86-64.so.2`),
  which becomes the entry `loader` of the farm, `/t/.farm/loader` padded with NUL bytes (PANPAK-FORMAT.md section 7.9);
- `usr/keep/a` and `usr/keep/b`: a relative interpreter that leads to a file of the AppImage, directly (`ld/mmm...`) and through a folder link
  (`lk/mmm...`, `lk -> ld`): both left as they are and named.

Checked: the bytes of the converted files (`pwd` differs from the input in the two bytes `./` -> `/t` only, `other` not at all), two conversions give the
same index, the manifest has no field for it, the app started from a folder outside the tree prints
that folder (in the isolated view), and the same app without the view is refused in the words of the person (PANPAK-E2009).
"""
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

import isolation
import appimage_head

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

ID = 'org.example.interp'
VIEW = subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'], capture_output=True).returncode == 0


def disk_dir():
    d = ROOT / 'target' / 'test-work'
    d.mkdir(parents=True, exist_ok=True)
    return d


def run(args, env, ok=True, **kw):
    p = subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL, **kw)
    if ok:
        assert p.returncode == 0, f'{args}:\n{p.stdout}{p.stderr}'
    return p


def interp_of(data):
    """(offset, size) of the PT_INTERP segment of an ELF64 little-endian file, or None."""
    if data[:4] != b'\x7fELF' or data[4] != 2 or data[5] != 1:
        return None
    phoff = struct.unpack_from('<Q', data, 0x20)[0]
    phes, phn = struct.unpack_from('<HH', data, 0x36)
    for i in range(phn):
        b = phoff + i * phes
        if struct.unpack_from('<I', data, b)[0] == 3:
            return struct.unpack_from('<Q', data, b + 8)[0], struct.unpack_from('<Q', data, b + 32)[0]
    return None


def main():
    pwd = Path(shutil.which('pwd') or '/usr/bin/pwd').resolve()
    host = pwd.read_bytes()
    at = interp_of(host)
    if at is None:
        isolation.skip(f'{pwd} has no interpreter (a static build): nothing to rewrite')
    off, size = at
    host_interp = host[off:off + size].rstrip(b'\0')
    loader = Path(host_interp.decode()).resolve()
    # The loader in the tree at a path L such that `.//L` has the length of the host's interpreter: the file keeps its size.
    n = len(host_interp) - 3
    rel_loader = ('ld/' + 'l' * (n - 3)) if n > 3 else None
    assert rel_loader and len('.//' + rel_loader) == len(host_interp), host_interp

    def with_interp(text):
        b = bytearray(host)
        assert len(text) == len(host_interp)
        b[off:off + len(text)] = text
        return bytes(b)

    with tempfile.TemporaryDirectory(prefix='panpak-convert-interp-', dir=disk_dir()) as tmp:
        runtime = isolation.owned_mkdtemp('interp-rt-')
        try:
            check(Path(tmp), runtime, host, off, host_interp, loader, rel_loader, with_interp)
        finally:
            # The installed tree is read-only: make it removable, the test owns it. The runtime folder goes on every way out (a skip, a failure).
            subprocess.run(['chmod', '-R', 'u+w', tmp], check=False)
            isolation.remove_owned(runtime, tmp)


def check(tmp, runtime, host, off, host_interp, loader, rel_loader, with_interp):
    home = tmp / 'home'
    home.mkdir()
    isolation.require_isolated_home(home, tmp)
    # No daily job after a start: a detached process that writes in the store would race with the removal of the work folder at the end.
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': runtime, 'PANPAK_TEST_REAL_HOME': str(home), 'LC_ALL': 'C', 'PANPAK_NO_BACKGROUND': '1'}
    key = tmp / 'secret.key'
    run([BIN / 'panpak', 'keygen', '-o', key], env)

    src = tmp / 'src'
    (src / 'usr/bin').mkdir(parents=True)
    (src / 'usr/farm').mkdir(parents=True)
    (src / rel_loader).parent.mkdir(parents=True)
    shutil.copyfile(loader, src / rel_loader)
    (src / rel_loader).chmod(0o755)
    where_in = with_interp(b'.//' + rel_loader.encode())
    other_in = with_interp(b'./' + b'x' * (len(host_interp) - 2))
    farm_in = with_interp(b'nowhere/' + b'n' * (len(host_interp) - 8))
    # A loader file whose relative path has the length of the host's interpreter, reached directly and through a link of the AppImage.
    m = 'm' * (len(host_interp) - 3)
    shutil.copyfile(loader, src / 'ld' / m)
    (src / 'lk').symlink_to('ld')
    keep_in = {'usr/keep/a': with_interp(b'ld/' + m.encode()), 'usr/keep/b': with_interp(b'lk/' + m.encode())}
    (src / 'usr/keep').mkdir(parents=True)
    for p, b in keep_in.items():
        (src / p).write_bytes(b)
        (src / p).chmod(0o755)
    (src / 'usr/bin/pwd').write_bytes(where_in)
    (src / 'usr/bin/other').write_bytes(other_in)
    (src / 'usr/farm/pwd').write_bytes(farm_in)
    for p in ('usr/bin/pwd', 'usr/bin/other', 'usr/farm/pwd'):
        (src / p).chmod(0o755)
    (src / 'where.desktop').write_text('[Desktop Entry]\nType=Application\nName=Where\nExec=pwd\nIcon=where\n')
    image = tmp / 'where.squashfs'
    run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], os.environ)
    appimage_head.wrap(image)

    def convert(out, entry='usr/bin/pwd', app_id=ID):
        return run([BIN / 'panpak', 'convert', image, '--version', '1.0', '--id', app_id, '--stub', BIN / 'panpak-stub', '--secret-file', key, '--entry', entry, '-o', out], env)

    pkg = tmp / 'where.panpak'
    p = convert(pkg)
    said = p.stdout + p.stderr
    assert 'the interpreter of 1 program(s) was relative to the working folder' in said, said
    assert 'NOTE: 3 program(s) name a relative interpreter of another form' in said and 'usr/bin/other -> ./xx' in said, said
    assert f'usr/keep/a -> ld/{m}' in said and f'usr/keep/b -> lk/{m}' in said, said
    assert 'the interpreter of 1 program(s) named a loader relative to the working folder that is not in the AppImage (nowhere/nn' in said and '/t/.farm/loader' in said, said
    print('  convert: one interpreter rewritten to /t, one to the loader of the farm, the other relative form left and named')

    # The same AppImage converted again: the same index (the same bytes of every file).
    pkg2 = tmp / 'where2.panpak'
    convert(pkg2)
    idx = [tmp / 'i1.raw', tmp / 'i2.raw']
    run([BIN / 'panpak', 'dump-index', pkg, idx[0]], env)
    run([BIN / 'panpak', 'dump-index', pkg2, idx[1]], env)
    assert idx[0].read_bytes() == idx[1].read_bytes(), 'two conversions of the same AppImage gave different files'
    print('  two conversions: the same index')

    # No field of the manifest says it: /t is a rule of the view (PANPAK-FORMAT.md section 7.4).
    man = tmp / 'm.toml'
    run([BIN / 'panpak', 'dump-manifest', pkg, man], env)
    assert 'tree_interpreters' not in man.read_text(), man.read_text()

    run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg], env)
    trees = [t for t in (home / '.local/share/panpak/trees').iterdir() if t.is_dir()]
    assert len(trees) == 1, trees
    tree = trees[0]
    where_out = (tree / 'usr/bin/pwd').read_bytes()
    assert len(where_out) == len(where_in)
    changed = [i for i in range(len(where_in)) if where_in[i] != where_out[i]]
    assert changed == [off, off + 1] and where_out[off:off + 3] == b'/t/', changed
    assert (tree / 'usr/bin/other').read_bytes() == other_in, 'the other relative form was changed'
    for p, b in keep_in.items():
        assert (tree / p).read_bytes() == b, f'{p}: a relative interpreter that leads to a file was changed'
    farm_out = (tree / 'usr/farm/pwd').read_bytes()
    want = bytearray(farm_in)
    want[off:off + len(host_interp)] = b'/t/.farm/loader'.ljust(len(host_interp), b'\0')
    assert farm_out == bytes(want), 'the relative interpreter that leads nowhere is not the loader of the farm, padded with NUL bytes'
    # A program that names the loader of the farm needs a runtime of level 2 (section 6.1).
    assert 'min_runtime = 2' in man.read_text(), man.read_text()
    print('  installed tree: `pwd` differs in the two bytes ./ -> /t only, `other` is the input, `farm` names /t/.farm/loader; min_runtime = 2')

    launcher = home / '.local/bin' / ID
    # A folder outside the tree that the view shows as the host has it.
    elsewhere = Path('/usr/share')
    # Without the view (the socket probe runs the app without it): refused before the app runs, with the reason. The package file is started
    # itself (the same check of the stub): a refused start of the installed app would also start the notice of a blocked start, a detached process.
    probe_env = dict(env, PANPAK_SOCKET_PROBE=str(tmp / 'probe.log'))
    p = run([pkg], probe_env if VIEW else env, ok=False, cwd=elsewhere)
    assert p.returncode != 0 and "does not start on this system: it needs Panpak's protection, which is not available here. To see why: panpak doctor" in p.stderr and 'PANPAK-E2009' in p.stderr and '/t' not in p.stderr.split('PANPAK-E2009')[-1], f'{p.returncode}\n{p.stdout}{p.stderr}'
    print('  without the view: refused, PANPAK-E2009, with the reason')
    if not VIEW:
        # The start from another folder is the point of the test: it fails in the CI (isolation.skip), it is not skipped there.
        isolation.skip('no usable bubblewrap: the start in the isolated view was not tried')
    p = run([launcher], env, ok=False, cwd=elsewhere)
    assert p.returncode == 0, f'the app did not start from {elsewhere}:\n{p.stdout}{p.stderr}'
    assert p.stdout.strip() == str(elsewhere), p.stdout
    print(f'  started from {elsewhere}, outside the tree, in the view: it printed {p.stdout.strip()}')
    # The program that names the loader of the farm starts from any folder too: the farm's loader is the system's (the tree carries no glibc).
    farm_id = ID + 'farm'
    pkg3 = tmp / 'farm.panpak'
    convert(pkg3, 'usr/farm/pwd', farm_id)
    run([BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg3], env)
    p = run([home / '.local/bin' / farm_id], env, ok=False, cwd=elsewhere)
    assert p.returncode == 0 and p.stdout.strip() == str(elsewhere), f'the program with the loader of the farm did not start:\n{p.stdout}{p.stderr}'
    print(f'  the program with /t/.farm/loader started from {elsewhere}: it printed {p.stdout.strip()}')
    print('convert interp PASS')


if __name__ == '__main__':
    main()
