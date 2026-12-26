#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""`scripts/code-epoch.sh --head-log` in a throw-away repository: the file that makes the build scripts run again after a commit.

A build script that does not see a new commit keeps the date of an older build, and a `panpak` with an older date does not take the place of the installed one. The file is there, and a commit
makes it longer, in a plain checkout and in a git worktree, where `.git` is a file; the date of the code is then the one of that commit. Without a repository nothing is printed.
"""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile

SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/code-epoch.sh'


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-epoch-') as tmp:
        tmp = Path(tmp)
        env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
        env.update(HOME=str(tmp), GIT_CONFIG_NOSYSTEM='1', LC_ALL='C')

        def git(where, *args, date=1000):
            subprocess.run(['git', '-c', 'user.name=test', '-c', 'user.email=test@example.invalid', *args], cwd=where, check=True, capture_output=True,
                           env=dict(env, GIT_COMMITTER_DATE=f'@{date} +0000', GIT_AUTHOR_DATE=f'@{date} +0000'))

        def script(where, *args):
            return subprocess.run(['sh', str(where / 'scripts/code-epoch.sh'), *args], cwd=tmp, env=env, capture_output=True, text=True, check=True).stdout.strip()

        plain = tmp / 'plain'
        for d in ('scripts', 'panpak'):
            (plain / d).mkdir(parents=True)
        shutil.copy2(SCRIPT, plain / 'scripts/code-epoch.sh')
        (plain / 'panpak/lib.rs').write_text('a\n')
        assert script(plain, '--head-log') == '' and script(plain) == '', 'no repository, and something was printed'
        git(tmp, 'init', '-q', '-b', 'main', str(plain))
        git(plain, 'add', '-A')
        git(plain, 'commit', '-q', '-m', 'base')
        side = tmp / 'side'
        git(plain, 'worktree', 'add', '-q', '-b', 'side', str(side))
        assert (side / '.git').is_file()
        for n, tree in enumerate((plain, side)):
            # As the build scripts do: from the root of the sources, or absolute.
            log = tree / script(tree, '--head-log')
            assert log.is_file(), f'{tree.name}: {log} is not there'
            before = log.stat().st_size
            (tree / 'panpak/lib.rs').write_text(f'{n} b\n')
            git(tree, 'commit', '-q', '-a', '-m', 'code', date=2000 + n)
            assert log.stat().st_size > before, f'{tree.name}: a commit does not change {log}'
            assert script(tree) == str(2000 + n), f'{tree.name}: the date of the code is not the one of the commit'
    print('code epoch PASS')


if __name__ == '__main__':
    main()
