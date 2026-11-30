#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The compiled Python files of a tree (PANPAK-FORMAT.md §7.6), through the real launcher, stub and view.

Usage: python3 tests/pyc_cache.py [work-directory]
Build first: `cargo build --release --target x86_64-unknown-linux-musl`. Everything runs in an isolated HOME inside the work directory (tests/isolation.py).
Needs the isolated view (bubblewrap); prints SKIP and exits 0 without it.

The tree of each app has its own Python (a copy of the host's interpreter, which finds the host's standard library) as its entry, a program
`usr/share/app/main.py` (with a Python shebang) that imports `helper.py`, and other modules that nothing imports (the rest, compiled at the lowest
priority). The program reports what it sees and, when asked, waits for the mark `.complete` of the folder. Checked:
- the first start makes `<store>/pyc/<root>/`, gives the app `PYTHONPYCACHEPREFIX` and the folder read-only (a write of the app fails), compiles the
  imported module and the rest, and writes `.complete`; the program's import of `helper` used the compiled file;
- a start with the mark there starts no compile;
- an app closed halfway (the program ends at once, a tree of many files): no mark, some files; the next start goes on and writes the mark;
- two starts together start one compile;
- a damaged `.pyc` (its header says another source) is not used: the program runs the source, with the right result;
- a stop before the mark (`PANPAK_TEST_PYC_NO_MARK`): the files are there and no mark; the next start writes the mark and compiles nothing again;
- an app without Python (its signed index has none) gets no variable, no folder and no mark;
- `doctor --fix` takes the folders away and the next start makes them again; `gc` removes the folder of a version that is gone.
"""
import json
import os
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
    for b in (REL / 'panpak', REL / 'panpak-stub'):
        need(b.exists(), f'{b} is missing: build first (see the top of this file)')
    py = Path(os.path.realpath(shutil.which('python3') or '/usr/bin/python3'))
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/pyc-cache-test'
    isolation.safe_rmtree(work, work.parent)
    home = work / 'home'
    isolation.require_isolated_home(home, work)
    home.mkdir(parents=True)
    runtime = Path(isolation.owned_mkdtemp('pyccache-rt-'))
    env = {'PATH': os.environ['PATH'], 'HOME': str(home), 'XDG_RUNTIME_DIR': str(runtime), 'PANPAK_NO_BACKGROUND': '1', 'PANPAK_DEBUG': '1'}

    def run(binary, *args, e=None, timeout=180):
        return subprocess.run([str(binary), *map(str, args)], env={**env, **(e or {})}, capture_output=True, text=True, timeout=timeout)

    p = run(REL / 'panpak', 'doctor')
    if not any('isolated view' in l and 'works' in l for l in p.stdout.splitlines()):
        isolation.skip('the isolated view is not usable here')
    key = work / 'secret.key'
    out = run(REL / 'panpak', 'keygen', '-o', key).stdout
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
        p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
        if p.returncode != 0 and 'PANPAK-E0009' in p.stderr:
            # the links of the library path that `pack` names for the folders with programs (PANPAK-FORMAT.md §7.1)
            for line in p.stderr.splitlines():
                parts = line.split()
                if parts[:2] == ['ln', '-s'] and len(parts) == 4:
                    os.symlink(parts[2], tree / parts[3])
            p = run(REL / 'panpak', 'pack', tree, '--stub', REL / 'panpak-stub', '--secret-file', key, '-o', pkg)
        need(p.returncode == 0, p.stdout + p.stderr)
        p = run(REL / 'panpak', 'install', '--yes', '--trust-first-key', '--runtime', REL / 'panpak-stub', pkg)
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

    # 1. The first start: the folder, the variable, read-only, compiled, the mark.
    app, root = make('a')
    folder = store / 'pyc' / root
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

    # 5. A stop before the mark: the files and no mark; the next start writes the mark and compiles nothing again.
    app, root = make('d', value='four')
    folder = store / 'pyc' / root
    p, res = start(app, PYCTEST_SLEEP='8', PANPAK_TEST_PYC_NO_MARK='1')
    files = {f: f.stat().st_mtime_ns for f in folder.rglob('*.pyc')}
    need(files and not (folder / '.complete').exists(), f'the stop before the mark: {len(files)} files, mark {(folder / ".complete").exists()}')
    p, res = start(app, PYCTEST_WAIT='1')
    need(started(p) == 1 and res.get('complete') is True, f'the next start did not write the mark: {res}')
    need(all(f.stat().st_mtime_ns == t for f, t in files.items()), 'files that were right were compiled again')
    print(f'a stop before the mark: {len(files)} files, no mark; the next start wrote the mark and left the files that were right')

    # 6. No Python: no variable, no folder, the mark of none.
    app, root = make('e', python=False, value='five')
    p = run(home / '.local/bin' / app)
    need(p.returncode == 0 and not (store / 'pyc' / root).exists() and not (store / 'pyc' / f'{root}.none').exists() and started(p) == 0, f'an app without Python: {p.stderr[-300:]}')
    print('an app without Python (the signed index has none): no folder, no mark, nothing started')

    # 7. doctor --fix takes the folders away; the next start makes them again. gc removes the folder of a version that is gone.
    a_root = next(r for r in made if (store / 'trees' / r / 'usr/share/app/helper.py').read_text() == "VALUE = 'one'\n")
    fixed = run(REL / 'panpak', 'doctor', '--fix').stdout
    need('compiled Python files of' in fixed and not (store / 'pyc' / a_root).exists(), f'doctor --fix: {fixed[-600:]}')
    p, res = start('org.example.pyca', PYCTEST_WAIT='1')
    need(started(p) == 1 and res.get('complete') is True and res.get('value') == 'one', f'the next start after doctor --fix: {res}')
    print('doctor --fix takes the folders away; the next start makes them again')
    d_root = next(r for r in made if (store / 'trees' / r / 'usr/share/app/helper.py').read_text() == "VALUE = 'four'\n")
    need(run(REL / 'panpak', 'remove', 'org.example.pycd').returncode == 0, 'remove')
    run(REL / 'panpak', 'gc')
    need(not (store / 'pyc' / d_root).exists() and not (store / 'pyc' / f'{d_root}.lock').exists(), 'gc left the compiled files of a removed version')
    print('gc removes the compiled files of a version that is gone')

    isolation.remove_owned(runtime, work)
    isolation.safe_rmtree(work, work.parent)
    print('all compiled Python files tests passed')


if __name__ == '__main__':
    main()
