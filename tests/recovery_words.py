#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The 24 words of the recovery key, asked at the terminal (`panpak pack --recover`), with the real program on a pty of this test.

- The words are typed one at a time, with a wrong one and a line of many: the package is signed by the recovery key, as with `--recover-with`.
- No word, right or wrong, is in what the terminal shows, in the output of the command, or in any file of the home.
- The terminal is as before when the command ends: done, stopped with Ctrl+C, ended by a signal, or given up after three phrases that do not check.
- With no terminal the command stops, also when the words are on the standard input. Words on the command line are refused, also with one mistyped, and no message repeats them.

Usage: python3 tests/recovery_words.py (build the release first)
"""
import hashlib
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import tempfile
import termios
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
from incremental import BIN  # noqa: E402

WRONG = 'xylofono'


class Terminal:
    """A command on a pty that is its controlling terminal; the test plays the keyboard."""

    def __init__(self, args, env):
        self.pid, self.fd = os.forkpty()
        if self.pid == 0:
            os.execve(str(args[0]), [str(a) for a in args], env)
        self.shown = b''
        self.read = 0

    def until(self, text, timeout=20):
        """Reads until `text` comes, after what an earlier call found."""
        end = time.monotonic() + timeout
        while (at := self.shown.find(text.encode(), self.read)) < 0:
            assert time.monotonic() < end, f'{text!r} did not come: {self.shown!r}'
            if select.select([self.fd], [], [], 0.2)[0]:
                try:
                    self.shown += os.read(self.fd, 4096)
                except OSError:
                    raise AssertionError(f'the command ended before {text!r}: {self.shown!r}')
        self.read = at + len(text)

    def type(self, text):
        assert not termios.tcgetattr(self.fd)[3] & termios.ECHO, 'the terminal shows what is typed'
        os.write(self.fd, text.encode())

    def end(self):
        while True:
            try:
                b = os.read(self.fd, 4096)
            except OSError:
                break
            if not b:
                break
            self.shown += b
        status = os.waitstatus_to_exitcode(os.waitpid(self.pid, 0)[1])
        os.close(self.fd)
        return status, self.shown.decode()


def in_text(text):
    return set(re.findall(r'[a-z]+', text.lower()))


def main():
    with tempfile.TemporaryDirectory(prefix='panpak-words-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        env = dict(os.environ, HOME=str(tmp), XDG_DATA_HOME=str(tmp / 'data'), XDG_CONFIG_HOME=str(tmp / 'config'), XDG_CACHE_HOME=str(tmp / 'cache'), LC_ALL='C', TERM='dumb')
        for k in ('PANPAK_RECOVERY', 'PANPAK_SECRET_FILE'):
            env.pop(k, None)
        panpak, stub = BIN / 'panpak', BIN / 'panpak-stub'

        def run(*args, ok=True, **kw):
            p = subprocess.run([str(panpak), *map(str, args)], env=env, capture_output=True, text=True, timeout=60, **kw)
            assert ok is None or (p.returncode == 0) == ok, p.stdout + p.stderr
            return p

        def tree(version, revision):
            t = tmp / f'tree-{version}'
            t.mkdir()
            (t / 'app').write_text('#!/bin/sh\n')
            (t / 'app').chmod(0o755)
            (t / 'panpak.toml').write_text(f'[app]\nid = "org.example.words"\nname = "Words"\nversion = "{version}"\nentry = "app"\n[release]\nrevision = {revision}\n')
            return t

        def words_of(p):
            return [w for line in p.stdout.split('RECOVERY PHRASE')[1].splitlines() if line.startswith('    ') for w in line.split()]

        # The words of the messages themselves (the source of the prompt, the usage, a normal `pack`, one with other 24 words, `stty`): a phrase with none of them is made, so that any word seen is a leak.
        (tmp / 'other.words').write_text(' '.join(words_of(run('key', 'new', '-o', tmp / 'other.key'))) + '\n')
        two = tree('2', 2)
        p = run('pack', two, '--stub', stub, '--secret-file', tmp / 'other.key', '-o', tmp / 'plain.panpak')
        usual = p.stdout + p.stderr + run('pack', two, '--nothing', ok=False).stderr
        run('key', 'new', '-o', tmp / 'next.key')
        p = run('pack', two, '--stub', stub, '--secret-file', tmp / 'next.key', '--recover-with', tmp / 'other.words', '-o', tmp / 'plain-recovered.panpak')
        usual += p.stdout + p.stderr
        usual += Terminal(['/bin/sh', '-c', 'stty -a'], env).end()[1] + (ROOT / 'panpak/src/phrase.rs').read_text() + ' status word words tree new key panpak No such file or directory'
        for n in range(200):
            key = tmp / f'old-{n}.key'
            words = words_of(run('key', 'new', '-o', key))
            if not set(words) & in_text(usual) and words[0] != words[1]:
                break
        else:
            raise AssertionError('no phrase without the words of the messages')

        def leaked(text):
            return sorted((set(words) | {WRONG, 'abandn'}) & in_text(text.replace(str(tmp), '')))

        run('key', 'new', '-o', tmp / 'new.key')
        assert len(words) == 24 and set(words) <= set((ROOT / 'panpak-core/src/bip39-english.txt').read_text().split()), len(words)

        first = tmp / 'first.panpak'
        run('pack', tree('1', 1), '--stub', stub, '--secret-file', key, '-o', first)

        def in_shell(name):
            """The command in a shell that writes the state of the terminal before and after it."""
            script = f'stty -a > {tmp}/before; "$@"; echo "status $?"; stty -a > {tmp}/after'
            return Terminal(['/bin/sh', '-c', script, 'sh', *recover(name)], env)

        def same_terminal():
            before, after = (tmp / 'before').read_text(), (tmp / 'after').read_text()
            assert before and before == after, (before, after)
            assert 'isig' in after and 'echo' in after

        def recover(name):
            return [panpak, 'pack', two, '--stub', stub, '--secret-file', tmp / 'new.key', '--recover', '-o', tmp / name]

        # 1. One at a time, a wrong one, then the rest on one line.
        t = in_shell('typed.panpak')
        t.until('Word 1 of 24: ')
        for n, w in enumerate(words[:6], 1):
            t.type(w + '\n')
            t.until(f'Word {n + 1} of 24: ')
        t.type(WRONG + '\n')
        t.until('Word 7 is not in the list')
        t.until('Word 7 of 24: ')
        t.type(' '.join(words[6:]).upper() + '\n')
        status, shown = t.end()
        assert 'status 0' in shown, shown
        assert not leaked(shown), (leaked(shown), shown)
        same_terminal()
        (tmp / 'words.txt').write_text(' '.join(words) + '\n')
        run('pack', two, '--stub', stub, '--secret-file', tmp / 'new.key', '--recover-with', tmp / 'words.txt', '-o', tmp / 'file.panpak')
        steps = [run('dump-manifest', tmp / f'{n}.panpak', tmp / f'{n}.toml') and (tmp / f'{n}.toml').read_text() for n in ('typed', 'file')]
        assert steps[0] == steps[1] and 'by = "recovery"' in steps[0], steps[0]
        run('install', '--yes', '--trust-first-key', '--runtime', stub, first)
        (tmp / 'words.txt').unlink()
        print('the words typed at the terminal sign as those of a file, and are not shown PASS')

        listed = (ROOT / 'panpak-core/src/bip39-english.txt').read_text().split()

        def checks(phrase):
            bits = ''.join(f'{listed.index(w):011b}' for w in phrase)
            return hashlib.sha256(int(bits[:256], 2).to_bytes(32, 'big')).digest()[0] == int(bits[256:], 2)

        assert checks(words)
        wrong = next(p for p in ([words[k], *words[1:k], words[0], *words[k + 1:]] for k in range(1, 24)) if not checks(p))
        # 2. Three phrases that do not check: it gives up, the terminal is as before, no word is told.
        t = in_shell('never.panpak')
        for n in range(3):
            t.until('Word 1 of 24: ')
            t.type(' '.join(wrong) + '\n')
            t.until('do not go together' if n < 2 else 'does not check')
        status, shown = t.end()
        assert 'status 1' in shown and not leaked(shown), (leaked(shown), shown)
        same_terminal()

        # 3. Ctrl+C: stopped at once, the terminal as before, nothing made.
        t = in_shell('never.panpak')
        t.until('Word 1 of 24: ')
        t.type(words[0] + '\n')
        t.until('Word 2 of 24: ')
        t.type(words[1] + '\x03')
        status, shown = t.end()
        assert 'stopped: nothing was signed' in shown and 'status 1' in shown and not leaked(shown), (leaked(shown), shown)
        same_terminal()
        assert not (tmp / 'never.panpak').exists()

        # 3b. A signal from outside in the middle of the words: the command ends by it, the terminal as before.
        for sig in (signal.SIGTERM, signal.SIGHUP):
            t = in_shell('never.panpak')
            t.until('Word 1 of 24: ')
            t.type(words[0] + '\n')
            t.until('Word 2 of 24: ')
            child = Path(f'/proc/{t.pid}/task/{t.pid}/children').read_text().split()
            assert len(child) == 1, child
            os.kill(int(child[0]), sig)
            status, shown = t.end()
            assert f'status {128 + sig}' in shown and not leaked(shown), (leaked(shown), shown)
            same_terminal()
        assert not (tmp / 'never.panpak').exists()
        print('the terminal is as before after three wrong phrases, after Ctrl+C and after a signal, and nothing is made PASS')

        # 4. No terminal: refused, also with the words on the standard input.
        p = run('pack', two, '--stub', stub, '--secret-file', tmp / 'new.key', '--recover', '-o', tmp / 'never.panpak', ok=False, input=' '.join(words) + '\n', start_new_session=True)
        assert 'there is none here' in p.stderr and not leaked(p.stdout + p.stderr), p.stderr
        # 5. On the command line: refused, whatever the option, and not repeated; also with a word mistyped.
        typo = [*words[:7], 'abandn', *words[8:]]
        for args in (['--recover', *words], ['--recover-with', ' '.join(words)], ['--recover-with', words[0], words[1]], words, ['--recover', *typo],
                     ['--recover-with', ' '.join(typo)], ['--recover=' + ' '.join(words)], ['--recover-with=' + words[0]], [' '.join(typo)]):
            p = run('pack', two, '--stub', stub, *args, ok=False)
            assert 'never given on the command line' in p.stderr and not leaked(p.stdout + p.stderr), p.stderr
        # One mistyped word alone cannot be told from a name: refused for another reason, and not repeated either.
        for args in (['--recover', 'abandn'], ['--recover-with', 'abandn'], ['abandn']):
            p = run('pack', two, '--stub', stub, '--secret-file', tmp / 'new.key', *args, ok=False)
            assert not leaked(p.stdout + p.stderr), p.stderr
        assert not (tmp / 'never.panpak').exists()
        print('no terminal, or words on the command line: refused, and no message repeats them PASS')

        # 6. Nothing that the commands left in the home has the phrase.
        for f in tmp.rglob('*'):
            if f.is_file() and not f.is_symlink():
                text = f.read_bytes().lower()
                assert ' '.join(words[:3]).encode() not in text and '\n'.join(words[:3]).encode() not in text, f
        print('no file of the home has the phrase PASS')


if __name__ == '__main__':
    main()
