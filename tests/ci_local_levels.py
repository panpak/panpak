#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The levels of `scripts/ci-local.sh`: a documents-only change gets the `docs` level, a change of code the `full` one, the flags win, and a round that touches the build is refused.

Usage: python3 tests/ci_local_levels.py
It makes a throwaway git repository in a temporary folder with copies of `scripts/ci-local.sh` and `scripts/ci-changes.sh`, and runs `ci-local.sh --print-level` there: nothing is built.
"""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import isolation  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]


def need(cond, msg):
    if not cond:
        sys.exit('FAIL: ' + msg)


def git(repo, *args):
    env = dict(os.environ, GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='t', GIT_AUTHOR_EMAIL='t@example.org', GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@example.org')
    return subprocess.run(['git', '-C', str(repo), *args], env=env, check=True, capture_output=True, text=True).stdout


def level(repo, *flags):
    p = subprocess.run([str(repo / 'scripts/ci-local.sh'), '--print-level', *flags], capture_output=True, text=True, cwd=repo)
    return p.returncode, (p.stdout + p.stderr)


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-ci-levels-') as tmp:
        repo = Path(tmp)
        git(repo, 'init', '-q', '-b', 'main')
        (repo / 'scripts').mkdir()
        for f in ('ci-local.sh', 'ci-changes.sh'):
            shutil.copy(ROOT / 'scripts' / f, repo / 'scripts' / f)
        (repo / 'README.md').write_text('x\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'base')
        git(repo, 'checkout', '-q', '-b', 'docs-only')
        (repo / 'docs').mkdir()
        (repo / 'docs/a.md').write_text('a\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'docs')
        rc, out = level(repo)
        need(rc == 0 and 'level docs' in out, f'a documents-only change is not level docs: {out}')
        rc, out = level(repo, '--full')
        need(rc == 0 and 'level full (--full)' in out, f'--full does not win: {out}')
        rc, out = level(repo, '--quick')
        need(rc == 0 and 'level quick' in out and 'no compiled code changed in main...HEAD: it is the check before the push' in out, out)
        # A hashes file alone is documentation for the classification, and the double build is then asked for (repro=true): the level stays docs.
        (repo / 'REPRODUCIBLE-HASHES.md').write_text('h\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'hashes')
        rc, out = level(repo)
        need(rc == 0 and 'level docs' in out, out)
        # Code makes it full.
        git(repo, 'checkout', '-q', '-b', 'code', 'main')
        (repo / 'panpak-core').mkdir()
        (repo / 'panpak-core/lib.rs').write_text('fn main() {}\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'code')
        rc, out = level(repo)
        need(rc == 0 and 'level full' in out and 'code, tests or scripts changed' in out, out)
        # --quick is not the check before the push when compiled code changed: it says so and names the file.
        rc, out = level(repo, '--quick')
        need(rc == 0 and 'compiled code changed in main...HEAD (panpak-core/lib.rs): the check before the push is --full' in out, out)
        # Scripts, tests, the workflow, a bench script or a list of the harness are not compiled code; the files that change the binaries or the
        # reproducible hashes are, wherever they are, and so are ci-local.sh and ci-changes.sh: the script that decides does not decide on itself.
        for path, is_compiled in (('tests/x.py', False), ('bench/x.py', False), ('.github/workflows/x.yml', False), ('tests/apps/apps.example.toml', False),
                                  ('scripts/other2.sh', False), ('fuzz/src/x.rs', True), ('other/build.rs', True), ('po/it.po', True), ('data/mime/x.xml', True),
                                  ('Cargo.lock', True), ('scripts/repro-build.sh', True), ('tools/requirements-zig.txt', True), ('NOTICE', True),
                                  ('scripts/ci-local.sh', True), ('scripts/ci-changes.sh', True), ('REPRODUCIBLE-HASHES.md', True), ('README.md', True),
                                  ('docs/ERRORS.md', True), ('docs/other.md', False)):
            git(repo, 'checkout', '-q', '-B', 'q-case', 'main')
            f = repo / path
            f.parent.mkdir(parents=True, exist_ok=True)
            if f.exists():
                f.write_text(f.read_text() + '# a change\n')  # the scripts that classify must still run
            else:
                f.write_text('x\n')
            git(repo, 'add', '--', path)
            git(repo, 'commit', '-q', '-m', path)
            rc, out = level(repo, '--quick')
            want = f'compiled code changed in main...HEAD ({path})' if is_compiled else 'no compiled code changed'
            need(rc == 0 and want in out, f'{path}: {out}')
        git(repo, 'checkout', '-q', 'code')
        # A round: the level is round; and it is refused when the last commit touches the build or the CI itself.
        rc, out = level(repo, '--round')
        need(rc == 0 and 'level round (--round=HEAD~1)' in out, out)
        (repo / 'scripts/other.sh').write_text('#!/bin/sh\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'script')
        rc, out = level(repo, '--round')
        need(rc == 2 and 'Use --full' in out, f'a round that touches scripts/ must be refused (exit 2, with the advice), got {rc}: {out}')
        # A crate's own Cargo.toml and a build.rs are refused too, and a REF that looks like an option is not a commit.
        git(repo, 'reset', '-q', '--hard', 'HEAD~1')
        (repo / 'panpak-core/Cargo.toml').write_text('[package]\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'crate manifest')
        rc, out = level(repo, '--round')
        need(rc == 2 and 'Use --full' in out, f'a round that touches a crate Cargo.toml must be refused: {rc} {out}')
        rc, out = level(repo, '--round=--output=x')
        need(rc == 2 and 'not a commit' in out and not (repo / 'x').exists(), f'an option as REF: {rc} {out}')
        # The other roots of the build or of the CI are refused too.
        for bad in ('deny.toml', 'panpak/build.rs', '.github/x.yml', '.cargo/config.toml'):
            git(repo, 'checkout', '-q', '-b', 'r-' + bad.replace('/', '-'), 'code')
            (repo / bad).parent.mkdir(parents=True, exist_ok=True)
            (repo / bad).write_text('x\n')
            git(repo, 'add', bad)
            git(repo, 'commit', '-q', '-m', bad)
            rc, out = level(repo, '--round')
            need(rc == 2 and 'Use --full' in out, f'a round that touches {bad} must be refused: {rc} {out}')
        # A name with a newline under scripts/ is refused (the list is read with -z).
        git(repo, 'checkout', '-q', '-b', 'r-newline', 'code')
        (repo / 'scripts/a\nb.sh').write_text('x\n')
        git(repo, 'add', '--', 'scripts/a\nb.sh')
        git(repo, 'commit', '-q', '-m', 'newline')
        rc, out = level(repo, '--round')
        need(rc == 2 and 'Use --full' in out, f'a name with a newline under scripts/: {rc} {out}')
        git(repo, 'checkout', '-q', 'code')
        # README.md is read by a cargo test: the level is full.
        git(repo, 'checkout', '-q', '-b', 'readme', 'main')
        (repo / 'README.md').write_text('y\n')
        git(repo, 'add', '-A')
        git(repo, 'commit', '-q', '-m', 'readme')
        rc, out = level(repo)
        need(rc == 0 and 'level full' in out and 'README.md' in out, out)
        # An unknown base is not a reason to skip anything: the level is full.
        rc, out = level(repo, 'no-such-branch')
        need(rc == 0 and 'level full' in out, out)
        # Several files at once: the compiled one is found wherever it is in the list (not only first or last), also this script among documents.
        for files, want in ((('a.md', 'panpak-core/x.rs', 'z.md'), 'panpak-core/x.rs'), (('CHANGELOG.md', 'CONTRIBUTING.md', 'scripts/ci-local.sh', 'tests/x2.py'), 'scripts/ci-local.sh'),
                            (('a.md', 'docs/b.md', 'tests/y.py'), None)):
            git(repo, 'checkout', '-q', '-B', 'q-many', 'main')
            for path in files:
                f = repo / path
                f.parent.mkdir(parents=True, exist_ok=True)
                f.write_text((f.read_text() if f.exists() else '') + '# a change\n')
                git(repo, 'add', '--', path)
            git(repo, 'commit', '-q', '-m', 'many')
            rc, out = level(repo, '--quick')
            expect = f'compiled code changed in main...HEAD ({want})' if want else 'no compiled code changed'
            need(rc == 0 and expect in out, f'{files}: {out}')
        git(repo, 'checkout', '-q', 'readme')
        # Nor with --quick: a base that is not a commit, or that has no merge base with HEAD, is a doubt, and the check before the push is --full.
        rc, out = level(repo, '--quick', 'no-such-branch')
        need(rc == 0 and 'the changed files of no-such-branch...HEAD could not be read: the check before the push is --full' in out, out)
        git(repo, 'checkout', '-q', '--orphan', 'unrelated')
        git(repo, 'commit', '-q', '-m', 'unrelated')
        rc, out = level(repo, '--quick', 'readme')
        need(rc == 0 and 'could not be read: the check before the push is --full' in out, f'no merge base: {out}')
        git(repo, 'checkout', '-q', 'readme')
        # 8 jobs and 8 test threads unless the caller sets them.
        env = {k: v for k, v in os.environ.items() if k not in ('CARGO_BUILD_JOBS', 'RUST_TEST_THREADS')}
        p = subprocess.run([str(repo / 'scripts/ci-local.sh'), '--print-level'], capture_output=True, text=True, cwd=repo, env=env)
        need('8 jobs of cargo (CARGO_BUILD_JOBS), 8 threads of the tests' in p.stdout, p.stdout + p.stderr)
        p = subprocess.run([str(repo / 'scripts/ci-local.sh'), '--print-level'], capture_output=True, text=True, cwd=repo, env=dict(env, CARGO_BUILD_JOBS='3'))
        need('3 jobs of cargo' in p.stdout, p.stdout + p.stderr)
        # The version of Zig is checked before the first step, also when the script is started from another folder (zig-env.sh finds the root
        # from $0): a Zig of another version stops the run with the pinned one.
        (repo / 'tools').mkdir()
        shutil.copy(ROOT / 'scripts/zig-env.sh', repo / 'scripts/zig-env.sh')
        shutil.copy(ROOT / 'tools/requirements-zig.txt', repo / 'tools/requirements-zig.txt')
        fake = repo / 'fake-zig'
        fake.write_text('#!/bin/sh\necho 0.0.1\n')
        fake.chmod(0o755)
        pinned = subprocess.run(['sed', '-n', r's/^ziglang==\([0-9.]*[0-9]\).*/\1/p', str(repo / 'tools/requirements-zig.txt')], capture_output=True, text=True).stdout.split('.post')[0].strip()
        # Every level: --quick and the docs level run clippy, which builds C with scripts/zig-cc.
        for cwd, cmd, flags in ((repo, './scripts/ci-local.sh', ['--full']), (repo / 'scripts', './ci-local.sh', ['--full']), (repo, './scripts/ci-local.sh', ['--quick']),
                                (repo, './scripts/ci-local.sh', [])):
            p = subprocess.run([cmd, *flags], capture_output=True, text=True, cwd=cwd, env=dict(env, PANPAK_ZIG=str(fake)), timeout=60)
            need(p.returncode == 2 and f"Zig {pinned} is required" in p.stderr and "found '0.0.1'" in p.stderr, f'{cwd} {flags}: {p.returncode} {p.stderr}')
        # A Zig that cannot be found at all stops --quick too, with the advice, not clippy with an error of the C compiler.
        bare = {k: v for k, v in env.items() if k not in ('PANPAK_ZIG', 'PANPAK_ZIG_VENV')}
        bare['PATH'] = '/usr/bin:/bin'
        p = subprocess.run(['./scripts/ci-local.sh', '--quick'], capture_output=True, text=True, cwd=repo, env=bare, timeout=60)
        if subprocess.run(['python3', '-c', 'import ziglang'], env=bare, capture_output=True).returncode != 0 and not shutil.which('zig', path=bare['PATH']):
            need(p.returncode == 2 and 'Zig was not found' in p.stderr and 'Every level needs it' in p.stderr, f'{p.returncode} {p.stderr}')
        # A venv named for Zig that has no ziglang stops the run at once, with its name (no build starts).
        p = subprocess.run([str(repo / 'scripts/ci-local.sh'), '--full'], capture_output=True, text=True, cwd=repo,
                           env=dict(env, PANPAK_ZIG_VENV=str(repo / 'no-venv')), timeout=60)
        need(p.returncode == 2 and f'PANPAK_ZIG_VENV={repo / "no-venv"}: no Python venv with the ziglang wheel' in p.stderr, f'{p.returncode} {p.stderr}')
        # scripts/zig-env.sh is the one place that finds Zig: the venv that build.sh makes (target/zig-venv) is found with no variable set, a
        # Zig of another version earlier in the order is passed over, and with none of the pinned version it says what it saw and how to make it.
        def venv(path, zig):
            (path / 'bin').mkdir(parents=True, exist_ok=True)
            py = path / 'bin/python'
            py.write_text(f'#!/bin/sh\necho {zig}\n')
            py.chmod(0o755)
        def zig(path, version):
            path.write_text(f'#!/bin/sh\necho {version}\n')
            path.chmod(0o755)
        def find(extra=None):
            return subprocess.run(['bash', '-c', '. scripts/zig-env.sh && zig_check && printf %s "$PANPAK_ZIG"', str(repo / 'scripts/x')],
                                  capture_output=True, text=True, cwd=repo, env=dict(bare, **(extra or {})), timeout=60)
        if subprocess.run(['python3', '-c', 'import ziglang'], env=bare, capture_output=True).returncode == 0 or shutil.which('zig', path=bare['PATH']):
            isolation.skip_part('ci_local_levels: the finder of Zig with fake venvs', 'this machine has a Zig on PATH or the ziglang wheel of python3, which come first')
        else:
            good, old = repo / 'zig-good', repo / 'zig-old'
            zig(good, pinned)
            zig(old, '0.0.1')
            venv(repo / 'target/zig-venv', good)
            p = find()
            need(p.returncode == 0 and p.stdout == str(good), f'target/zig-venv: {p.returncode} {p.stdout} {p.stderr}')
            venv(repo / 'other-venv', old)
            p = find({'PANPAK_ZIG_VENV': str(repo / 'other-venv')})
            need(p.returncode == 0 and p.stdout == str(good), f'a Zig of another version first: {p.returncode} {p.stdout} {p.stderr}')
            venv(repo / 'target/zig-venv', old)
            p = find()
            need(p.returncode == 1 and f'Zig {pinned} is required' in p.stderr and f'{old}: version 0.0.1' in p.stderr
                 and 'Make it with: python3 -m venv .venv-zig' in p.stderr, f'only another version: {p.returncode} {p.stderr}')
    # The output of the double build is written after it, through the descriptor of the run: `tee /dev/stderr` opened the file again from its
    # start and cut a log given with `2>log`.
    text = (ROOT / 'scripts/ci-local.sh').read_text()
    # tests/domain_confirm.py, tests/panpak_app.py, tests/window_channel.py and tests/window_question.py need the build with the test points, which ci-local does not make: skipped at both levels, as failpoints.py.
    need(text.count('tests/failpoints.py | tests/domain_confirm.py | tests/panpak_app.py | tests/window_channel.py | tests/window_question.py | tests/apps/*) skip "$script" "needs the build with test points, run by the CI" ;;') == 2,
         'ci-local must skip tests/domain_confirm.py, tests/panpak_app.py, tests/window_channel.py and tests/window_question.py at the round and the full level')
    # tests/remove_race.py needs target/debug/panpak, which the workflow builds in the step before it.
    need(text.count('lowrun cargo build --locked -p panpak\n') == 2, 'ci-local must build the debug panpak for tests/remove_race.py')
    need('/dev/stderr' not in text and text.count('out=$(./scripts/repro-build.sh --update); printf "%s\\n" "$out" >&2;') == 2,
         'the double build must not reopen /dev/stderr')
    print('the levels of ci-local.sh: ok')


if __name__ == '__main__':
    main()
