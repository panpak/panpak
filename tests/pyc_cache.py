#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The compiled Python files of a tree (PANPAK-FORMAT.md §7.6), through the real launcher, stub and view.

Usage: python3 tests/pyc_cache.py [work-directory]                 the release binaries
       python3 tests/pyc_cache.py --test-modes [work-directory]    the build with test points (PANPAK_FAILPOINT_BIN names its folder)
Build first: `cargo build --release --target x86_64-unknown-linux-musl`; for --test-modes the build of tests/failpoints.py (feature `failpoints`): the
test modes of the compile (`PANPAK_TEST_PYC_MODE`, `PANPAK_TEST_PYC_NO_MARK`) exist only there, never in a release (scripts/check-no-failpoints.sh).
Everything runs in an isolated HOME inside the work directory (tests/isolation.py). Needs the isolated view (bubblewrap); prints SKIP and exits 0 without it.

The tree of each app has its own Python (a copy of the host's interpreter, which finds the host's standard library) as its entry, a program
`usr/share/app/main.py` (with a Python shebang) that imports `helper.py`, and other modules that nothing imports (the rest, compiled at the lowest
priority). The program reports what it sees and, when asked, waits for the mark `.complete` of the folder.

Checked with the release binaries:
- the install writes the list of the first files `<store>/pyc/<root>.first` (the program first, then what it imports; not the module nothing imports);
- the first start makes `<store>/pyc/<root>/`, gives the app `PYTHONPYCACHEPREFIX` and the folder read-only (a write of the app fails), compiles the
  imported module and the rest, and writes `.complete`; the program's import of `helper` used the compiled file;
- a start with the mark there starts no compile;
- a damaged `.pyc` (its header says another source) is not used: the program runs the source, with the right result;
- an app closed halfway (the program ends at once, a tree of many files): no mark, some files; the next start goes on and writes the mark;
- two starts together start one compile;
- a list that is missing is made again by the start;
- an app without Python (its signed index has none) gets no variable, no folder and no mark;
- `doctor --fix` takes the folders away and keeps the lists, and the next start makes them again; `gc` removes what belongs to a version that is gone.
Checked with the test build (--test-modes):
- a stop before the mark (`PANPAK_TEST_PYC_NO_MARK`): the files are there and no mark; a `.pyc` whose header is right but whose body is cut (a power cut)
  is made again by the next start, which writes the mark and compiles nothing else again;
- the test mode `first-only`: the listed files are compiled and nothing else, no mark, no failure counted;
- three failures in a row (test mode `fail`) give the mark `.stopped`: nothing is started any more, the app still gets the folder; `doctor --fix` gives
  it another chance;
- the sealed view of the compile (test mode `probe`): only the loopback network; the store of the apps' data, the runtime folder and the key file not
  visible; the interpreter runs with -I and -S.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REL = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402

MAIN = r'''#!/t/usr/bin/python3
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
pref = os.environ.get('PYTHONPYCACHEPREFIX')
out = {'prefix': pref, 'flags': [sys.flags.ignore_environment, sys.flags.isolated]}
if os.environ.get('PYCTEST_WAIT') and pref:
    for _ in range(600):
        if os.path.exists(os.path.join(pref, '.complete')):
            break
        time.sleep(0.1)
if os.environ.get('PYCTEST_SLEEP'):
    time.sleep(float(os.environ['PYCTEST_SLEEP']))
import helper
out['value'] = helper.VALUE
out['cached'] = getattr(helper, '__cached__', None)
out['complete'] = bool(pref) and os.path.exists(os.path.join(pref, '.complete'))
try:
    open(os.path.join(pref, 'written-by-the-app'), 'w').write('x')
    out['app_wrote'] = True
except (OSError, TypeError):
    out['app_wrote'] = False
open(os.path.join(os.environ['XDG_DATA_HOME'], 'result.json'), 'w').write(json.dumps(out))
'''


def need(cond, msg):
    if not cond:
        print('FAIL:', msg)
        sys.exit(1)


def main():
    args = sys.argv[1:]
    modes = '--test-modes' in args
    args = [a for a in args if a != '--test-modes']
    if modes:
        need(os.environ.get('PANPAK_FAILPOINT_BIN'), 'PANPAK_FAILPOINT_BIN must name the folder of the test build (see the top of this file)')
        BIN = Path(os.environ['PANPAK_FAILPOINT_BIN'])
    else:
        BIN = REL
    for b in (BIN / 'panpak', BIN / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    py = Path(os.path.realpath(shutil.which('python3') or '/usr/bin/python3'))
    work = Path(args[0]) if args else ROOT / ('target/pyc-cache-test-modes' if modes else 'target/pyc-cache-test')
    isolation.safe_rmtree(work, work.parent)
    home = work / 'home'
    isolation.require_isolated_home(home, work)
    home.mkdir(parents=True)
    runtime = Path(isolation.owned_mkdtemp('pyccache-rt-'))
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': str(runtime), 'PANPAK_NO_BACKGROUND': '1', 'PANPAK_DEBUG': '1'}

    def run(binary, *args, e=None, timeout=180):
        return subprocess.run([str(binary), *map(str, args)], env={**env, **(e or {})}, capture_output=True, text=True, timeout=timeout)

    p = run(BIN / 'panpak', 'doctor')
    if not any('isolated view' in l and 'works' in l for l in p.stdout.splitlines()):
        isolation.skip('the isolated view is not usable here')
    key = work / 'secret.key'
    out = run(BIN / 'panpak', 'keygen', '-o', key).stdout
    pub = next(line.split()[-1] for line in out.splitlines() if line.startswith('key:'))
    store = home / '.local/share/panpak'

    def make(name, extra_files=0, python=True, value='one'):
        app_id = f'org.example.pyc{name}'
        tree = work / f'tree-{name}'
        (tree / 'usr/bin').mkdir(parents=True)
        (tree / 'usr/share/app/other').mkdir(parents=True)
        if python:
            shutil.copy(py, tree / 'usr/bin/python3')
            entry, args = 'usr/bin/python3', '["/t/usr/share/app/main.py"]'
        else:
            shutil.copy('/usr/bin/true', tree / 'usr/bin/noop')
            entry, args = 'usr/bin/noop', '[]'
        (tree / 'usr/share/app/main.py').write_text(MAIN)
        (tree / 'usr/share/app/main.py').chmod(0o755)
        (tree / 'usr/share/app/helper.py').write_text(f'VALUE = {value!r}\n')
        (tree / 'usr/share/app/other/extra.py').write_text('X = 1\n')
        for i in range(extra_files):
            (tree / f'usr/share/app/other/m{i}.py').write_text('\n'.join(f'def f{j}(x):\n    return [x * {j} for _ in range(3)]' for j in range(40)) + '\n')
        (tree / 'panpak.toml').write_text(f'[app]\nid = "{app_id}"\nname = "Pyc {name}"\nversion = "1"\nentry = "{entry}"\n[launch]\nargs = {args}\n[update]\nkey = "{pub}"\n')
        pkg = work / f'{name}.panpak'
        p = run(BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', pkg)
        if p.returncode != 0 and 'PANPAK-E0009' in p.stderr:
            # the links of the library path that `pack` names for the folders with programs (PANPAK-FORMAT.md §7.1)
            for line in p.stderr.splitlines():
                parts = line.split()
                if parts[:2] == ['ln', '-s'] and len(parts) == 4:
                    os.symlink(parts[2], tree / parts[3])
            p = run(BIN / 'panpak', 'pack', tree, '--stub', BIN / 'panpak-stub', '--secret-file', key, '-o', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        p = run(BIN / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        root = next(t.name for t in (store / 'trees').iterdir() if t.is_dir() and (t / 'usr/share/app/helper.py').exists() and (t / 'usr/share/app/helper.py').read_text() == f'VALUE = {value!r}\n' and t.name not in made)
        made.add(root)
        return app_id, root

    made = set()

    def start(app_id, **e):
        p = run(home / '.local/bin' / app_id, e=e)
        res_file = store / f'userdata/{app_id}/.local/share/result.json'
        res = json.loads(res_file.read_text()) if res_file.exists() else {}
        return p, res

    def started(p):
        return p.stderr.count('the compile was started')

    if not modes:
        # 1. The list written at install; the first start: the folder, the variable, read-only, compiled, the mark.
        app, root = make('a')
        folder = store / 'pyc' / root
        first = (store / 'pyc' / f'{root}.first').read_text().split() if (store / 'pyc' / f'{root}.first').is_file() else None
        need(first and first[0] == 'usr/share/app/main.py' and 'usr/share/app/helper.py' in first and 'usr/share/app/other/extra.py' not in first, f'the list of the install: {first}')
        print(f'the install wrote the list of the first files: {first}')
        p, res = start(app, PYCTEST_WAIT='1')
        need(p.returncode == 0, f'the app failed: {p.stdout}{p.stderr}')
        need(started(p) == 1, f'the first start did not start the compile: {p.stderr}')
        need(res.get('prefix') == str(folder) and res.get('flags') == [0, 0], f'the variable: {res}')
        need(res.get('complete') is True and (folder / '.complete').is_file(), f'the mark: {res} {sorted(os.listdir(folder)) if folder.exists() else None}')
        need(res.get('app_wrote') is False, f'the app could write the folder: {res}')
        pycs = sorted(str(f.relative_to(folder)) for f in folder.rglob('*.pyc'))
        need(any(f.endswith('helper.cpython-' + f'{sys.version_info[0]}{sys.version_info[1]}.pyc') for f in pycs) and any('extra.cpython' in f for f in pycs), f'the compiled files: {pycs}')
        need(res.get('value') == 'one', res)
        print(f'first start: the folder of the store, PYTHONPYCACHEPREFIX, read-only for the app, the imported module and the rest compiled ({len(pycs)} files), the mark')
        # The program used the compiled file: a .pyc with the right hash of the source but other code is what the program runs (this also shows why the folder
        # must never be writable by the app).
        helper_pyc = next(f for f in folder.rglob('helper.*.pyc'))
        other = work / 'other-helper.py'
        other.write_text("VALUE = 'from the pyc'\n")
        import py_compile, importlib.util
        os.chmod(helper_pyc.parent, 0o700)
        data_src = (tree_file := (store / 'trees' / root / 'usr/share/app/helper.py')).read_bytes()
        tmp = work / 'other.pyc'
        py_compile.compile(str(other), cfile=str(tmp), invalidation_mode=py_compile.PycInvalidationMode.CHECKED_HASH)
        blob = bytearray(tmp.read_bytes())
        blob[8:16] = importlib.util.source_hash(data_src)
        os.chmod(helper_pyc, 0o600)
        helper_pyc.write_bytes(bytes(blob))
        p, res = start(app)
        need(res.get('value') == 'from the pyc' and started(p) == 0, f'the program did not use the compiled file, or a compile started with the mark there: {res} {p.stderr[-300:]}')
        print('a start with the mark: no compile; the program used the compiled file')
        # 2. A damaged .pyc (its header names another source): not used, the source runs.
        helper_pyc.write_bytes(b'\x00' * 16 + b'garbage')
        p, res = start(app)
        need(p.returncode == 0 and res.get('value') == 'one', f'a damaged .pyc broke the import or was used: {res} {p.stderr[-400:]}')
        print('a damaged .pyc (wrong header) is not used: the source runs, the result is right')

        # 3. Closed halfway: a tree of many files, the program ends at once; then the next start goes on.
        app, root = make('b', extra_files=1500, value='two')
        folder = store / 'pyc' / root
        p, res = start(app)
        need(p.returncode == 0 and started(p) == 1, p.stderr[-400:])
        time.sleep(1)
        n1 = len(list(folder.rglob('*.pyc')))
        need(not (folder / '.complete').exists() and n1 < 1500, f'the compile was not cut by the end of the app: {n1} files, mark {(folder / ".complete").exists()}')
        p, res = start(app, PYCTEST_WAIT='1')
        n2 = len(list(folder.rglob('*.pyc')))
        need(started(p) == 1 and res.get('complete') is True and n2 > 1500, f'the next start did not go on: {n1} -> {n2}, {res}')
        print(f'closed halfway: {n1} files and no mark; the next start went on ({n2} files) and wrote the mark')

        # 4. Two starts together: one compile.
        app, root = make('c', extra_files=300, value='three')
        procs = [subprocess.Popen([str(home / '.local/bin' / app)], env={**env, 'PYCTEST_WAIT': '1'}, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for _ in range(2)]
        outs = [pr.communicate(timeout=180) for pr in procs]
        count = sum(err.count('the compile was started') for _, err in outs)
        need(count == 1 and (store / 'pyc' / root / '.complete').is_file(), f'two starts together started {count} compiles')
        print('two starts together: one compile, the mark')

        # A list that is missing: the start makes it again, and the compile ends.
        app, root = make('g', value='seven')
        (store / 'pyc' / f'{root}.first').unlink()
        p, res = start(app, PYCTEST_WAIT='1')
        pycs = [f.name for f in (store / 'pyc' / root).rglob('*.pyc')]
        need(started(p) == 1 and res.get('complete') is True and any(n.startswith('helper.') for n in pycs), f'a missing list: {res} {pycs}')
        print('a missing list is made again by the start; the compile ends with the mark')

        # 6. No Python: no variable, no folder, the mark of none.
        app, root = make('e', python=False, value='five')
        p = run(home / '.local/bin' / app)
        need(p.returncode == 0 and not (store / 'pyc' / root).exists() and not (store / 'pyc' / f'{root}.none').exists() and started(p) == 0, f'an app without Python: {p.stderr[-300:]}')
        print('an app without Python (the signed index has none): no folder, no mark, nothing started')

        # doctor --fix takes the folders away and keeps the lists; the next start makes them again. gc removes what belongs to a version that is gone.
        a_root = next(r for r in made if (store / 'trees' / r / 'usr/share/app/helper.py').read_text() == "VALUE = 'one'\n")
        fixed = run(BIN / 'panpak', 'doctor', '--fix').stdout
        need('folders of compiled Python files taken away' in fixed and not (store / 'pyc' / a_root).exists(), f'doctor --fix: {fixed[-600:]}')
        need((store / 'pyc' / f'{a_root}.first').is_file(), 'doctor --fix took the list away')
        p, res = start('org.example.pyca', PYCTEST_WAIT='1')
        need(started(p) == 1 and res.get('complete') is True and res.get('value') == 'one', f'the next start after doctor --fix: {res}')
        print('doctor --fix takes the folders away and keeps the lists; the next start makes them again')
        c_root = next(r for r in made if (store / 'trees' / r / 'usr/share/app/helper.py').read_text() == "VALUE = 'three'\n")
        need(run(BIN / 'panpak', 'remove', 'org.example.pycc').returncode == 0, 'remove')
        run(BIN / 'panpak', 'gc')
        need(not any((store / 'pyc' / f'{c_root}{s}').exists() for s in ('', '.lock', '.first')), 'gc left the compiled files of a removed version')
        print('gc removes the compiled files, the lock and the list of a version that is gone')

    else:
        # 5. A stop before the mark: the files and no mark; the next start writes the mark and compiles nothing again.
        app, root = make('d', value='four')
        folder = store / 'pyc' / root
        p, res = start(app, PYCTEST_SLEEP='8', PANPAK_TEST_PYC_NO_MARK='1')
        files = {f: f.stat().st_mtime_ns for f in folder.rglob('*.pyc')}
        need(files and not (folder / '.complete').exists(), f'the stop before the mark: {len(files)} files, mark {(folder / ".complete").exists()}')
        # a power cut: the header of helper's .pyc is right, its body is cut
        cut = next(f for f in files if f.name.startswith('helper.'))
        os.chmod(cut.parent, 0o700)
        os.chmod(cut, 0o600)
        cut.write_bytes(cut.read_bytes()[:20])
        del files[cut]
        p, res = start(app, PYCTEST_WAIT='1')
        need(started(p) == 1 and res.get('complete') is True and res.get('value') == 'four', f'the next start did not write the mark: {res}')
        need(all(f.stat().st_mtime_ns == t for f, t in files.items()), 'files that were right were compiled again')
        import marshal
        need(type(marshal.loads(cut.read_bytes()[16:])).__name__ == 'code', 'the .pyc with a cut body was not made again')
        print(f'a stop before the mark: {len(files) + 1} files, no mark; the next start made again the .pyc with a cut body, wrote the mark and left the files that were right')

        # 6b. The test mode first-only: the listed files and nothing else.
        app, root = make('f', extra_files=50, value='six')
        folder = store / 'pyc' / root
        p, res = start(app, PANPAK_TEST_PYC_MODE='first-only', PYCTEST_SLEEP='4')
        pycs = [f.name for f in folder.rglob('*.pyc')]
        need(started(p) == 1 and any(n.startswith('helper.') for n in pycs) and not any(re.match(r'm[0-9]+\.', n) or n.startswith('extra.') for n in pycs), f'first-only compiled: {pycs}')
        need(not (folder / '.complete').exists() and not (store / 'pyc' / f'{root}.fails').exists(), 'first-only left a mark or a failure')
        print(f'the listed files first: {sorted(pycs)}, nothing else, no mark, no failure counted')
        # 6c. Three failures in a row: stopped; doctor --fix gives another chance.
        app, root = make('h', value='eight')
        folder = store / 'pyc' / root
        fails = store / 'pyc' / f'{root}.fails'
        for n in (1, 2, 3):
            p, res = start(app, PANPAK_TEST_PYC_MODE='fail', PYCTEST_SLEEP='3')
            need(started(p) == 1, f'failure {n}: no compile started')
            if n < 3:
                need(fails.read_text().strip() == str(n) and not (folder / '.stopped').exists(), f'failure {n}: count {fails.read_text() if fails.exists() else None}')
        need((folder / '.stopped').is_file() and not fails.exists(), 'three failures did not stop the folder')
        p, res = start(app)
        need(started(p) == 0 and res.get('prefix') == str(folder) and res.get('value') == 'eight', f'a stopped folder: {res} {p.stderr[-300:]}')
        print('three failures in a row: the mark .stopped; nothing is started any more, the app still gets the folder')

        fixed = run(BIN / 'panpak', 'doctor', '--fix').stdout
        need(not (store / 'pyc' / root).exists() and not fails.exists(), f'doctor --fix left the stopped folder: {fixed[-400:]}')
        p, res = start(app, PYCTEST_WAIT='1')
        need(started(p) == 1 and res.get('complete') is True, f'the stopped app after doctor --fix: {res}')
        print('doctor --fix gives a stopped folder another chance: the next start compiles and writes the mark')

        # 6d. The sealed view of the compile.
        app, root = make('i', value='nine')
        folder = store / 'pyc' / root
        hidden = [store / 'userdata', runtime, key]
        p, res = start(app, PANPAK_TEST_PYC_MODE='probe', PYCTEST_WAIT='1', PYCTEST_PROBE_PATHS=':'.join(map(str, hidden)))
        probe = json.loads((folder / 'probe.json').read_text())
        need(probe['net'] == ['lo'], f'the network of the compile: {probe["net"]}')
        need(not any(probe['seen'].values()) and len(probe['seen']) == len(hidden), f'the compile sees: {probe["seen"]}')
        need(probe['flags'] == [1, 1], f'the flags of the interpreter: {probe["flags"]}')
        print(f'the sealed view of the compile: network {probe["net"]}; the data of the apps, the runtime folder and the key not visible; -I -S')

    isolation.remove_owned(runtime, work)
    isolation.safe_rmtree(work, work.parent)
    print('all compiled Python files tests passed' + (' (test modes)' if modes else ''))


if __name__ == '__main__':
    main()
