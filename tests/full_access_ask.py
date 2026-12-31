#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The question at the first start of an app that asks for full access to the computer (PANPAK-FORMAT.md 3.1.14, docs/DIALOGS.md).

Usage: python3 tests/full_access_ask.py [work-directory]
Build the release for the tests first, with the feature that reads fake programs (`fake_programs.RELEASE_BUILD`): the window is a fake `zenity` that chooses what this script
says. Everything runs in an isolated HOME inside the work directory; the lab and the test app are the ones of tests/full_access.py.

  1. in a window: it opens on the no; closed, it is no answer, the app opens protected and the question comes back; the no is kept, and a notification says how to change it; the
     yes counts for that very start;
  2. where nobody can be asked: protected, and a notification says the command;
  3. in a terminal: Enter is the no, the end of the input is no answer, what was typed before the question is no answer, a yes is a yes;
  4. who signed the app is said as it is known; `list` says who has full access;
  5. nothing is asked in protected mode, nor of a package that cannot have it, and `--yes` of `install` answers nothing;
  6. while the question is open: a second start opens protected and asks nothing; after another file was installed, or a warning of the author put the app in protected mode, a yes
     is not kept and the app does not start outside.
"""
import fcntl
import os
from pathlib import Path
import select
import subprocess
import sys
import termios
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402
import fake_programs  # noqa: E402
import full_access  # noqa: E402
from full_access import ID, need  # noqa: E402

full_access.REL = fake_programs.require(fake_programs.RELEASE)


class Lab(full_access.Lab):
    def __init__(self, work, runtime):
        super().__init__(work, runtime)
        tools = fake_programs.folder(work / 'tools')
        self.asked, self.told, self.choice, self.during = work / 'zenity.log', work / 'notify.log', work / 'choice', work / 'during.sh'
        # The choice is the number of the button, or `close`.
        fake_programs.program(tools / 'zenity', f'''#!/bin/sh
printf '%s\\n' "$@" >> {self.asked}; if [ -f {self.during} ]; then mv {self.during} {self.during}.now; sh {self.during}.now > {self.during}.log 2>&1; fi; c=$(cat {self.choice}); n=0
for a in "$@"; do case "$a" in --extra-button=*) n=$((n+1)); [ "$n" = "$c" ] && echo "${{a#*=}}";; esac; done; exit 1
''')
        fake_programs.program(tools / 'notify-send', f'#!/bin/sh\nprintf "%s|" "$@" >> {self.told}\n')
        self.env.update({'PANPAK_TEST_TOOLS_DIR': str(tools), 'DISPLAY': 'away:0'})
        self.file = self.appdir / 'full-access'

    def ask(self, choice, **start):
        """A start with the window answered so: the report of the app, what the window was given, what was notified."""
        for f in (self.asked, self.told):
            f.write_text('')
        self.choice.write_text(choice)
        r = self.start(**start)
        return r, self.asked.read_text(), self.told.read_text()

    def forget(self):
        self.file.unlink(missing_ok=True)

    def terminal(self, keys, early=b'', shell=None):
        """A start from a terminal: `early` is typed before the question, `keys` after it. The report and what the terminal showed."""
        for r in self.reports():
            r.unlink(missing_ok=True)
        master, slave = os.openpty()
        os.write(master, early)
        p = subprocess.Popen(shell or [str(self.home / '.local/bin' / ID)], env=self.env, stdin=slave, stdout=slave, stderr=slave, cwd=self.home, start_new_session=True,
                             preexec_fn=lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0))
        os.close(slave)
        seen, sent, end = b'', False, time.time() + 40
        while time.time() < end:
            if select.select([master], [], [], 0.1)[0]:
                try:
                    seen += os.read(master, 4096)
                except OSError:
                    break
            if b'[y/N]' in seen and not sent:
                time.sleep(0.2)
                os.write(master, keys)
                sent = True
            if p.poll() is not None and not select.select([master], [], [], 0.2)[0]:
                break
        p.wait(20)
        os.close(master)
        there = [r for r in self.reports() if r.exists()]
        need(there, f'no report: {seen}')
        return full_access.json.loads(there[0].read_text())['secret'], seen.decode().replace('\r\n', '\n')


def in_a_window(lab):
    said = lab.install(lab.pack(1))
    need('Panpak will ask you at the first start.' in said and 'panpak allow' not in said and not lab.file.exists(), said)
    need('will ask you' not in said.split('installed: ')[0], f'said before the files are there: {said}')
    need('will ask you' not in lab.cli('inspect', lab.pack(1)), 'inspect of a package that is not installed')
    r, window, told = lab.ask('close')
    need(not r['outside'] and not lab.file.exists() and not told, (r, told))
    for line in ('--title=Give Full full access to the computer?', '--extra-button=No, open it protected\n--extra-button=Give full access\n',
                 'It will be able to do everything that you can do: read, change and delete your files, start programs, ask for your administrator password.',
                 'Nobody confirms who signed this package.', 'With No it opens protected: it does not see all your files, and commands such as sudo do not work.'):
        need(line in window, f'{line!r} is not in the window: {window}')
    r, window, told = lab.ask('1')
    need(window and not r['outside'] and lab.file.read_text() == 'no\n', (r, window))
    need(f'Full opens protected. To change it: panpak allow {ID}' in told, told)
    need(f'To give it: panpak allow {ID}' in lab.cli('inspect', ID), 'inspect after a no')
    r, window, told = lab.ask('2')
    need(not window and not told and not r['outside'], 'a no is remembered')
    lab.forget()
    r, window, told = lab.ask('2')
    need(window and r['outside'] and not told and lab.file.read_text().startswith('yes '), (r, told))
    r, window, _ = lab.ask('1')
    need(not window and r['outside'], 'a yes is remembered')
    need('(full access)' in lab.cli('list'), lab.cli('list'))
    lab.cli('deny', ID)
    need('(full access)' not in lab.cli('list'), 'list after deny')
    print('ok: in a window, the no first, a closed window is no answer')


def nobody_there(lab):
    lab.forget()
    display = lab.env.pop('DISPLAY')
    r, window, told = lab.ask('2')
    need(not r['outside'] and not window and not lab.file.exists(), (r, window))
    need('Full opened protected|' in told and f'It does not have full access.\nTo give it, in a terminal: panpak allow {ID}' in told, told)
    lab.env['DISPLAY'] = display
    print('ok: nobody to ask, and a notification says how')


def in_a_terminal(lab):
    lab.forget()
    outside, seen = lab.terminal(b'\x04')
    need(not outside and not lab.file.exists() and 'Give Full full access to the computer?\nIt will be' in seen, seen)
    outside, seen = lab.terminal(b'\n', early=b'y\n')
    need(not outside and lab.file.read_text() == 'no\n' and 'Full opens protected. To change it' in seen, seen)
    lab.forget()
    outside, seen = lab.terminal(b'maybe\n')
    need(not outside and lab.file.read_text() == 'no\n', seen)
    lab.forget()
    outside, seen = lab.terminal(b'y\x04\x04')
    need(not outside and not lab.file.exists(), f'the end of the input after a key: {seen}')
    # From the background of a shell the terminal is not read: the window asks, and the start does not stop.
    lab.asked.write_text('')
    lab.choice.write_text('close')
    outside, seen = lab.terminal(b'', shell=['bash', '-c', f'set -m; {lab.home}/.local/bin/{ID} & wait'])
    need(not outside and '[y/N]' not in seen and lab.asked.read_text(), seen)
    outside, seen = lab.terminal(b'y\n')
    need(outside and 'Full has full access to the computer. To take it back' in seen, seen)
    print('ok: in a terminal, Enter is the no')


def who_signed(lab):
    """The domain that confirmed the key is named, only when the installed package names it. No server confirms here (`.test` has none): the line of the record is written by hand."""
    app = 'test.example.signed'
    trust = lab.store / 'apps' / app / 'trust'
    for named, line in (('', 'Nobody confirms who signed this package.'), ('[trust]\ndomain = "example.test"\n', 'Signed by example.test, which confirms it.'),
                        ('[trust]\ndomain = "signed.example.test"\n', 'Nobody confirms who signed this package.')):
        lab.cli('remove', '--yes', app, ok=None)
        lab.install(lab.pack(2, id=app, more=named))
        need('confirmed=' not in trust.read_text(), 'nobody confirmed the key at the install')
        trust.write_text(trust.read_text() + 'confirmed=example.test\n')
        _, window, _ = lab.ask('close', id=app)
        need(line in window and window.count('igned') == 1, (named, window))
    print('ok: who signed it')


def while_it_is_open(lab):
    lab.forget()
    panpak = full_access.REL / 'panpak'
    launcher, second = lab.home / '.local/bin' / ID, lab.work / 'second.txt'
    lab.during.write_text(f'{launcher} < /dev/null\necho $? > {second}\n')
    r, window, _ = lab.ask('2')
    need(second.read_text() == '0\n' and window.count('--title=') == 1 and lab.file.read_text().startswith('yes '), (second.read_text(), window))
    # Another file, installed while the person reads.
    lab.forget()
    other = lab.pack(3)
    lab.during.write_text(f'{panpak} install --yes --trust-first-key {other}\n')
    r, window, told = lab.ask('2')
    need(window and not r['outside'] and not lab.file.exists(), f'a yes for another file: {r}')
    need('Full opened protected|' in told, f'a yes that is not kept is said: {told}')
    need((lab.appdir / 'pending').is_symlink(), Path(f'{lab.during}.log').read_text())
    r, window, _ = lab.ask('close')
    need(window and not r['outside'], 'the other file asks again')
    # A warning of the author arrives: the version below the floor is in protected mode, whatever is pressed.
    trust = lab.appdir / 'trust'
    before = trust.read_text()
    warned = ''.join(('floor=9' if l.startswith('floor=') else l) + '\n' for l in before.splitlines())
    need(warned != before, before)
    (lab.work / 'warned').write_text(warned)
    lab.during.write_text(f'cat {lab.work}/warned > {trust}\n')
    r, window, _ = lab.ask('2')
    need(window and not r['outside'] and not lab.file.exists(), f'a yes in protected mode: {r}')
    trust.write_text(before)
    print('ok: what comes while the question is open')


def nothing_is_asked(lab):
    for id, permissions, more in [('org.example.pages', 'host = "always"\ninner_sandbox = "chromium"\n', ''), ('org.example.files', 'host = "always"\n', '[desktop]\nmime_types = ["text/plain"]\n'),
                                  ('org.example.plain', 'notifications = true\n', '')]:
        said = lab.install(lab.pack(1, id=id, permissions=permissions, more=more))
        need('will ask you' not in said, said)
        if id != 'org.example.pages':
            r, window, told = lab.ask('2', id=id)
            need(not r['outside'] and not window and not told, (id, window, told))
    # A program that looks for its loader under /t: the view only, in silence.
    (lab.work / 'loader.c').write_text('int main(void) { return 0; }\n')
    keeper = lab.keeper
    lab.keeper = lab.work / 'loader'
    subprocess.run(['gcc', '-Wl,--dynamic-linker=/t/lib/ld-linux-x86-64.so.2', '-o', lab.keeper, lab.work / 'loader.c'], check=True)
    package = lab.pack(1, id='org.example.loader')
    said = lab.install(package)
    need('Asks to run with full access' in said and 'will ask you' not in said and 'To give it' not in said, said)
    r, window, told = lab.ask('2', id='org.example.loader')
    said = (lab.work / 'stderr.txt').read_text()
    need(not r['outside'] and not window and not told and 'full access' not in said, (window, told, said))
    need('will ask you' not in lab.cli('inspect', 'org.example.loader'), 'inspect of an app that cannot have it')
    lab.keeper = keeper
    lab.forget()
    lab.install(lab.pack(9, release='floor = 9\nchannel = "beta"\n'), ok=False)
    r, window, _ = lab.ask('2')
    need(not r['outside'] and 'full access' not in window and not lab.file.exists(), window)
    print('ok: nothing is asked where it cannot be given, nor in protected mode')


def main():
    work = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/full-access-ask-test'
    isolation.safe_rmtree(work, work.parent)
    runtime = isolation.short_runtime_dir('q')
    try:
        lab = Lab(work, runtime)
        in_a_window(lab)
        nobody_there(lab)
        in_a_terminal(lab)
        who_signed(lab)
        while_it_is_open(lab)
        nothing_is_asked(lab)
    finally:
        isolation.remove_owned(runtime, Path(runtime).parent)
    print('the question of full access: all checks passed')


if __name__ == '__main__':
    main()
