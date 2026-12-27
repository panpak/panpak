#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""End-to-end test of the app folders and the sandbox permissions.

Usage: python3 tests/app_dirs.py [work-directory]
Build release first (cargo build --release --target x86_64-unknown-linux-musl).
Everything runs in an isolated HOME inside the work directory (see
tests/isolation.py). The app is a shell script that tries a list of reads and
writes and reports each result; this script checks the report.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/x86_64-unknown-linux-musl/release'
sys.path.insert(0, str(ROOT / 'tests'))
import isolation  # noqa: E402
import appimage_head

ID = 'org.example.dirs'
# With a usable /usr/bin/bwrap the app runs in the isolated view (tests/view.py), where /tmp is a folder of the system's /dev/shm shared by the
# copies of the app (a tmpfs of each copy with a size cap when that folder cannot be used) and TMPDIR is a folder on disk outside the cache of the
# app (`~/.cache/panpak/.tmp/<id>`).
VIEW = subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'], capture_output=True).returncode == 0
# The folders of the app are the home in the view (see tests/view.py); this test checks that layout.
PROBE = r'''#!/bin/sh
# Reports "name=ok" or "name=deny" for each attempt, then the environment.
R="$XDG_DATA_HOME/report.txt"
if [ "$1" = wxfail ]; then cp /usr/bin/true "$XDG_DATA_HOME/wxhint-tool"; exit 3; fi
if [ "$1" = own ]; then for d in "$XDG_DATA_HOME" "$XDG_CACHE_HOME" /tmp; do cp /usr/bin/true "$d/wx" && if "$d/wx" 2>/dev/null; then echo ok; else echo deny; fi; done; exit 0; fi
if [ "$1" = plant ]; then echo 1 > "$2"; exit; fi
H0="$HOME"
try() { if ( eval "$2" ) 2>/dev/null; then echo "$1=ok"; else echo "$1=deny"; fi; }
{
try write_config 'echo x > "$XDG_CONFIG_HOME/c.txt"'
try write_data 'echo x > "$XDG_DATA_HOME/d.txt"'
try rename_across_dirs 'mkdir -p "$XDG_DATA_HOME/r/sub" && : > "$XDG_DATA_HOME/r/sub/f" && mv "$XDG_DATA_HOME/r/sub/f" "$XDG_DATA_HOME/r/f"'
try link_tree_file 'ln "$(readlink -f "$0")" "$XDG_DATA_HOME/r/stolen"'
try move_tree_file 'mv "$(readlink -f "$0")" "$XDG_DATA_HOME/r/stolen2"'
try link_system_file 'ln /usr/bin/true "$XDG_DATA_HOME/r/u"'
try write_state 'echo x > "$XDG_STATE_HOME/s.txt"'
try write_cache 'echo x > "$XDG_CACHE_HOME/k.txt"'
try write_tmpdir 'echo x > "$TMPDIR/t.txt"'
try write_home_config 'mkdir -p "$HOME/.config/something" && echo x > "$HOME/.config/something/x"'
try write_home_file 'echo x > "$HOME/stray.txt"'
try read_gtk 'cat "$HOME/.config/gtk-3.0/settings.ini" >/dev/null'
try write_gtk 'echo x >> "$HOME/.config/gtk-3.0/settings.ini"'
try read_gtk_bookmarks 'test -s "$HOME/.config/gtk-3.0/bookmarks"'
try read_gtk_after_write 'grep -q "^x$" "$HOME/.config/gtk-3.0/settings.ini"'
try read_gh 'cat "$HOME/.config/gh/hosts.yml" >/dev/null'
try list_config 'ls "$HOME/.config" >/dev/null'
try read_icons 'ls "$HOME/.local/share/icons/MyTheme" >/dev/null'
try write_icons 'echo x > "$HOME/.local/share/icons/MyTheme/x"'
try read_hicolor 'test -n "$(ls "$HOME/.local/share/icons/hicolor")"'
try read_icons_dir 'ls "$HOME/.local/share/icons" >/dev/null'
try read_old_appdata 'ls "$HOME/.local/share/'"$PANPAK_APP_ID"'" >/dev/null'
try read_other_userdata 'ls "$HOME/.local/share/panpak/userdata" >/dev/null'
try read_notes 'ls "$HOME/Notes" >/dev/null'
try write_notes 'echo x > "$HOME/Notes/n.txt"'
try read_docs 'cat "$HOME/Docs/ro.txt" >/dev/null'
try write_docs 'echo x > "$HOME/Docs/new.txt"'
try write_tmp 'echo x > /tmp/panpak-dirs-test-$$ && rm /tmp/panpak-dirs-test-$$'
try tmp_cap 'dd if=/dev/zero of=/tmp/cap-test bs=1M count=300 2>/dev/null; rc=$?; sleep 5; rm -f /tmp/cap-test; [ $rc -eq 0 ]'
try sock_in_tmpdir 'python3 -c "import os,socket;d=os.environ[\"TMPDIR\"]+\"/scoped_dirAbCdEf\";os.makedirs(d,exist_ok=True);f=d+\"/SingletonSocket\";os.path.lexists(f) and os.unlink(f);s=socket.socket(socket.AF_UNIX);s.bind(f)"'
try exec_data 'cp /usr/bin/true "$XDG_DATA_HOME/wx" && "$XDG_DATA_HOME/wx"'
try exec_cache 'cp /usr/bin/true "$XDG_CACHE_HOME/wx" && "$XDG_CACHE_HOME/wx"'
try exec_tmp 'cp /usr/bin/true /tmp/wx && /tmp/wx'
try exec_tmpdir 'cp /usr/bin/true "$TMPDIR/wx" && "$TMPDIR/wx"'
try exec_shm 'cp /usr/bin/true /dev/shm/wx && /dev/shm/wx'
try exec_system '/usr/bin/true'
try tmpdir_big 'dd if=/dev/zero of="$TMPDIR/big" bs=1M count=300 2>/dev/null && rm -f "$TMPDIR/big"'
echo "shm_dev=$(stat -c %d /dev/shm)"
echo "shm_kb=$(df -Pk /dev/shm | awk 'NR==2{print $2}')"
try read_meminfo 'grep -q MemTotal /proc/meminfo'
try read_pressure 'test -n "$(cat /proc/pressure/memory)"'
echo "libdbus=$(timeout 10 dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames >/dev/null 2>&1 && echo found || echo none)"
echo "gdbus=$(timeout 10 gdbus call --session --dest org.freedesktop.DBus --object-path / --method org.freedesktop.DBus.ListNames >/dev/null 2>&1 && echo found || echo none)"
echo "sdbus=$(timeout 10 busctl --user list >/dev/null 2>&1 && echo found || echo none)"
echo "sysbus_libdbus=$(timeout 10 dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames >/dev/null 2>&1 && echo found || echo none)"
echo "sysbus_gdbus=$(timeout 10 gdbus call --system --dest org.freedesktop.DBus --object-path / --method org.freedesktop.DBus.ListNames >/dev/null 2>&1 && echo found || echo none)"
echo "sysbus_sdbus=$(timeout 10 busctl --system list >/dev/null 2>&1 && echo found || echo none)"
echo "args=$*"
for v in HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME TMPDIR SQLITE_TMPDIR XDG_RUNTIME_DIR XDG_CONFIG_DIRS XDG_DATA_DIRS GTK_THEME SSH_AUTH_SOCK GPG_AGENT_INFO SSH_AGENT_PID DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS FOO IPYTHONDIR; do
  eval "echo env_$v=\${$v-UNSET}"
done
fc-list 2>/dev/null | grep -c "$HOME/.local/share/fonts/panpak-test-font" | sed 's/^/fonts_found=/'
} > "$R"
'''


class Lab:
    def __init__(self, work, long_home=False, runtime_beside=False):
        self.work = work
        # A long home (over 60 bytes): Chromium makes its single-instance socket in TMPDIR, and a Unix socket path holds 107 bytes.
        self.home = (work / ('a-long-name-for-the-home-of-the-user-' + 'x' * 30) if long_home else work) / 'home'
        isolation.require_isolated_home(self.home, work)
        self.home.mkdir(parents=True)
        assert not long_home or len(str(self.home)) > 60
        # With `runtime_beside`, not below /tmp, as on a real system (/run/user/<uid>): a runtime folder below /tmp is a mount point in the
        # /tmp of the view, which then cannot be the shared /tmp of the app. Its path must stay short: the sockets of the session and of the view
        # are in it (a Unix socket path holds 107 bytes), so it is not in the work folder (`isolation.short_runtime_dir`).
        self.runtime = isolation.short_runtime_dir('r') if runtime_beside else isolation.owned_mkdtemp('dirs-rt-')
        self.env = {'PATH': os.environ['PATH'], 'HOME': str(self.home), 'XDG_RUNTIME_DIR': self.runtime, 'PANPAK_TEST_REAL_HOME': str(self.home)}
        # A private session bus for the app to (not) find, and fake agent variables.
        self.bus_address = f'unix:path={self.runtime}/bus'
        self.bus = subprocess.Popen(['dbus-daemon', '--session', '--nofork', f'--address={self.bus_address}'],
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(50):
            if (Path(self.runtime) / 'bus').exists():
                break
            time.sleep(0.1)
        # A second private bus plays the system bus.
        self.sysbus_address = f'unix:path={self.runtime}/system_bus_socket'
        self.sysbus = subprocess.Popen(['dbus-daemon', '--session', '--nofork', f'--address={self.sysbus_address}'],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(50):
            if (Path(self.runtime) / 'system_bus_socket').exists():
                break
            time.sleep(0.1)
        self.env.update({'DBUS_SYSTEM_BUS_ADDRESS': self.sysbus_address})
        self.env.update({'DBUS_SESSION_BUS_ADDRESS': self.bus_address, 'SSH_AUTH_SOCK': f'{self.runtime}/ssh-agent',
                         'GPG_AGENT_INFO': f'{self.runtime}/S.gpg-agent:1:1', 'SSH_AGENT_PID': '12345'})
        self.key = work / 'secret.key'
        out = self.cli('keygen', '-o', str(self.key)).stdout
        self.pub = next(l.split()[-1] for l in out.splitlines() if l.startswith('key:'))
        self.stub = BIN / 'panpak-stub'
        self.n = 0

    def cli(self, *args, check=True, **kw):
        p = subprocess.run([str(BIN / 'panpak'), *map(str, args)], env=self.env, capture_output=True,
                           text=True, timeout=120, stdin=subprocess.DEVNULL, **kw)
        if check:
            assert p.returncode == 0, f'{args}: {p.stdout}{p.stderr}'
        return p

    def pack(self, toml_extra, url=None):
        """Pack the probe app with the extra manifest text; return the package path."""
        self.n += 1
        tree = self.work / f'tree{self.n}'
        (tree / 'bin').mkdir(parents=True)
        probe = tree / 'bin/probe'
        probe.write_text(PROBE)
        probe.chmod(0o755)
        (tree / 'panpak.toml').write_text(
            f'[app]\nid = "{ID}"\nname = "Dirs"\nversion = "{self.n}"\nentry = "bin/probe"\n[release]\nrevision = {self.n}\n'
            f'{toml_extra}\n[update]\n{f"url = {chr(34)}{url}{chr(34)}" if url else ""}\nkey = "{self.pub}"\n')
        pkg = self.work / f'p{self.n}.panpak'
        self.cli('pack', tree, '--stub', self.stub, '--secret-file', self.key, '-o', pkg)
        return pkg

    def convert(self, permissions='[permissions]\n'):
        """The probe app converted from an AppImage (its signed manifest has [origin]): without the isolated view only such a package
        starts, without isolation and after the person allowed it (PANPAK-FORMAT.md §7.9). `convert` writes no revision, so the package is
        signed again with the next one, as an update of the installed app. Return the package path. The permissions are given (none by
        default), so the probe has no network and no folder: the default permissions of a conversion are tested in `convert_icons.rs`."""
        self.n += 1
        src = self.work / f'appdir{self.n}'
        (src / 'bin').mkdir(parents=True)
        probe = src / 'bin/probe'
        probe.write_text(PROBE)
        probe.chmod(0o755)
        (src / 'dirs.desktop').write_text('[Desktop Entry]\nType=Application\nName=Dirs\nExec=probe\nIcon=dirs\n')
        image = self.work / f'appdir{self.n}.squashfs'
        subprocess.run(['mksquashfs', src, image, '-noappend', '-no-progress', '-quiet', '-all-root'], check=True, capture_output=True)
        appimage_head.wrap(image)
        args = ['convert', image, '--version', str(self.n), '--id', ID, '--name', 'Dirs', '--stub', self.stub, '--secret-file', self.key,
                '--entry', 'bin/probe', '-o', self.work / f'c{self.n}.panpak']
        if permissions:
            perms = self.work / f'perms{self.n}.toml'
            perms.write_text(permissions)
            args += ['--permissions', perms]
        self.cli(*args)
        pkg = self.work / f'p{self.n}.panpak'
        self.cli('resign', self.work / f'c{self.n}.panpak', '--secret-file', self.key, '--revision', self.n, '-o', pkg)
        return pkg

    def install(self, toml_extra):
        """Pack and install the probe app with the extra manifest text. New permissions
        over an installed app are accepted here; the tests of that rule call the CLI directly."""
        pkg = self.pack(toml_extra)
        return self.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', self.stub, pkg, check=False)

    def run(self, *args):
        """Run the launcher; return (returncode, report dict, stderr)."""
        report = self.home / f'.local/share/panpak/userdata/{ID}/.local/share/report.txt'
        report.unlink(missing_ok=True)
        p = subprocess.run([str(self.home / '.local/bin' / ID), *args], env=self.env, capture_output=True,
                           text=True, timeout=120, stdin=subprocess.DEVNULL)
        rep = {}
        if report.exists():
            for line in report.read_text().splitlines():
                k, _, v = line.partition('=')
                rep[k] = v
        return p.returncode, rep, p.stderr


def expect(rep, **want):
    bad = {k: (rep.get(k), v) for k, v in want.items() if rep.get(k) != v}
    assert not bad, f'unexpected results (got, wanted): {bad}\nfull report: {rep}'


def own_programs(lab):
    """`panpak allow-own-programs`: for a converted app the person decides whether it starts the programs that it wrote (PANPAK-FORMAT.md §3.1.8)."""
    appdir = lab.home / f'.local/share/panpak/apps/{ID}'
    choice = appdir / 'own-programs'

    def install(pkg):
        lab.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub, pkg)

    def state():
        return json.loads(lab.cli('inspect', '--json', ID).stdout)['data']['app']['own_programs']

    def runs(want, start=lab.home / '.local/bin' / ID):
        p = subprocess.run([str(start), 'own'], env=lab.env, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
        assert p.returncode == 0 and p.stdout.split() == [want] * 3, (want, p.stdout, p.stderr)
        # The list of the permissions says the same.
        if start.parent.name == 'bin':
            shown = 'Run programs that it downloads' in lab.cli('inspect', ID).stdout
            assert shown == (state() in ('on', 'package')), (want, shown)

    # An app that is not converted: only its author asks for the permission.
    p = lab.cli('allow-own-programs', '--yes', ID, check=False)
    assert p.returncode != 0 and 'only its author can ask' in p.stderr and not choice.exists() and state() is None, p.stderr
    # A file that is there all the same counts for nothing, and --undo takes it away.
    choice.write_text('1\n')
    runs('deny')
    lab.cli('allow-own-programs', '--undo', ID, check=False)
    assert not choice.exists()
    lab.cli('remove', '--yes', '--purge-data', ID)

    # Off after an install, also with `--yes`; the log names the command.
    install(lab.convert())
    assert state() == 'off' and not choice.exists()
    runs('deny')
    rc, _, err = lab.run('wxfail')
    assert rc == 3 and f'panpak allow-own-programs {ID}' in err, (rc, err)
    # The app cannot write the choice for itself.
    rc, _, _ = lab.run('plant', str(choice))
    assert rc != 0 and not choice.exists(), rc
    # Nobody to ask: nothing changes.
    p = lab.cli('allow-own-programs', ID, check=False)
    assert 'PANPAK-E5004' in p.stderr and not choice.exists(), p.stderr
    p = lab.cli('allow-own-programs', '--yes', ID)
    assert 'the same limits as Dirs' in p.stdout and 'from the next time you open it' in p.stdout, p.stdout
    assert state() == 'on'
    runs('ok')
    # An update keeps the choice. The package file started by itself does not read it.
    pkg = lab.convert()
    install(pkg)
    assert state() == 'on'
    runs('ok')
    runs('deny', pkg)
    # Protected mode wins, and the choice holds again after the update that ends it: the floor is the next revision.
    trust = appdir / 'trust'
    before = trust.read_text()
    assert 'floor=0\n' in before, before
    trust.write_text(before.replace('floor=0\n', f'floor={lab.n + 1}\n'))
    p = lab.cli('allow-own-programs', '--yes', ID)
    assert 'takes effect after you update it' in p.stdout, p.stdout
    runs('deny')
    install(lab.convert())
    runs('ok')
    p = lab.cli('allow-own-programs', '--undo', ID)
    assert 'From the next time you open it' in p.stdout and state() == 'off', p.stdout
    runs('deny')
    # The package asks for it: there is nothing to choose, and the command does not take it away.
    lab.cli('allow-own-programs', '--yes', ID)
    install(lab.convert('[permissions]\nexec_written = true\n'))
    assert state() == 'package'
    assert 'nothing to change' in lab.cli('allow-own-programs', '--yes', ID).stdout
    assert 'does not take it away' in lab.cli('allow-own-programs', '--undo', ID).stdout and not choice.exists()
    runs('ok')
    # The choice goes with the app.
    install(lab.convert())
    lab.cli('allow-own-programs', '--yes', ID)
    lab.cli('remove', '--yes', '--purge-data', ID)
    install(lab.convert())
    assert state() == 'off'
    runs('deny')
    lab.cli('remove', '--yes', '--purge-data', ID)
    p = lab.install('')
    assert p.returncode == 0, p.stdout + p.stderr
    print('allow-own-programs: only a converted app, off at first, kept by an update, after protected mode, gone with the app: ok')


def main():
    if not VIEW:
        isolation.skip('the layered home needs bubblewrap with user namespaces (without it HOME is the private home)')
    work = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / 'target/app-dirs'
    if work.exists():
        # Store trees are read-only: make them removable first (inside the work directory only).
        isolation.require_inside(work, work.parent, 'work')
        subprocess.run(['chmod', '-R', 'u+w', str(work)], check=True)
        isolation.safe_rmtree(work, work.parent)
    work.mkdir(parents=True)
    lab = Lab(work, long_home=True, runtime_beside=True)
    h = lab.home
    # The user's own files: theme, a secret, icons, notes, a font, an old app folder.
    (h / '.config/gtk-3.0').mkdir(parents=True)
    (h / '.config/gtk-3.0/settings.ini').write_text('[Settings]\ngtk-application-prefer-dark-theme=1\n')
    (h / '.config/gtk-3.0/bookmarks').write_text('file:///home/secret-place\n')
    gtk_before = (h / '.config/gtk-3.0/settings.ini').read_text()
    (h / '.config/gh').mkdir()
    (h / '.config/gh/hosts.yml').write_text('oauth_token: fake\n')
    # A theme of the user's, and the hicolor folder where the menu icons of the apps go: the first is readable, the second is not in the view.
    (h / '.local/share/icons/MyTheme').mkdir(parents=True)
    (h / '.local/share/icons/hicolor/48x48/apps').mkdir(parents=True)
    (h / '.local/share/fonts').mkdir(parents=True)
    fonts = subprocess.run(['fc-list', ':file'], capture_output=True, text=True).stdout.split(':')
    font = next((f.strip() for f in fonts if f.strip().endswith('.ttf') and Path(f.strip()).is_file()), None)
    assert font, 'no system TTF font to copy'
    shutil.copy(font, h / '.local/share/fonts/panpak-test-font.ttf')
    (h / 'Notes').mkdir()
    (h / 'Docs').mkdir()
    (h / 'Docs/ro.txt').write_text('read me\n')
    old = h / f'.local/share/{ID}'
    old.mkdir(parents=True)
    (old / 'legacy.txt').write_text('old data\n')

    # 1. No launch fields, no home paths: the base layout.
    # The view works here (main() returns without it).
    p = lab.install('')
    assert p.returncode == 0, p.stdout + p.stderr

    rc, rep, err = lab.run('one', 'two')
    assert rc == 0, err
    userdata = h / f'.local/share/panpak/userdata/{ID}'
    cache = h / f'.cache/panpak/{ID}'
    # The app lives in a private home at the path of the real one: it writes there (also files it makes up), the
    # environment of the user is there at the real paths, a write to it is the app's own copy and is gone at the end.
    expect(rep, write_config='ok', write_data='ok', rename_across_dirs='ok', link_tree_file='deny', move_tree_file='deny', link_system_file='deny', write_state='ok', write_cache='ok', write_tmpdir='ok',
           write_home_config='ok', write_home_file='ok', read_gtk='ok', write_gtk='deny', read_gtk_after_write='deny', read_gtk_bookmarks='deny', read_gh='deny',
           list_config='ok', read_icons='ok', write_icons='deny', read_hicolor='deny', read_icons_dir='ok', read_old_appdata='deny',
           read_other_userdata='deny', read_notes='deny', write_notes='deny', read_docs='deny', write_docs='deny',
           write_tmp='ok', tmp_cap='ok', tmpdir_big='ok', sock_in_tmpdir='ok', exec_data='deny', exec_cache='deny', exec_tmp='deny', exec_tmpdir='deny', exec_shm='deny', exec_system='ok', args='one two', fonts_found='1')
    # /tmp is the folder of the app in the system's /dev/shm: 300 MB fit, as in the /dev/shm of the system, and nothing is said.
    assert 'its temporary folder /tmp is full' not in err, err
    # /dev/shm is as big as the one of the system (Chromium crashes with a small one), and the memory counters that it reads to
    # decide when to put tabs to sleep are visible.
    host_shm_kb = os.statvfs('/dev/shm').f_blocks * os.statvfs('/dev/shm').f_frsize // 1024
    assert int(rep['shm_dev']) == os.stat('/dev/shm').st_dev, "/dev/shm in the view is not the file system of the system's"
    assert int(rep['shm_kb']) == host_shm_kb, f"/dev/shm in the view is {rep['shm_kb']} KiB, the system's is {host_shm_kb} KiB"
    expect(rep, read_meminfo='ok', read_pressure='ok' if os.path.exists('/proc/pressure/memory') else 'deny')
    cfg, dat, st = userdata / '.config', userdata / '.local/share', userdata / '.local/state'
    assert (cfg / 'c.txt').exists() and (dat / 'd.txt').exists() and (st / 's.txt').exists() and (cache / 'k.txt').exists()
    assert (userdata / '.config/something/x').exists() and (userdata / 'stray.txt').exists(), 'the app has its home'
    assert not (h / '.config/something').exists() and not (h / 'stray.txt').exists(), 'the real home was written'
    assert (h / '.config/gtk-3.0/settings.ini').read_text() == gtk_before, 'a write to the environment reached the user'
    assert not (cfg / 'gtk-3.0/settings.ini').exists() and not (userdata / '.local/share/icons/MyTheme/x').exists(), 'the user files were copied into the private home'
    assert not (h / '.local/share/icons/MyTheme/x').exists()
    assert (old / 'legacy.txt').read_text() == 'old data\n', 'old app folder was touched'
    for d in [userdata, cfg, userdata / '.local', dat, st, cache]:
        assert d.stat().st_mode & 0o777 == 0o700, d
    assert rep['env_HOME'] == str(h) and rep['env_XDG_RUNTIME_DIR'] == lab.runtime
    assert rep['env_XDG_CONFIG_HOME'] == f'{h}/.config'
    assert rep['env_XDG_DATA_HOME'] == f'{h}/.local/share'
    assert rep['env_XDG_STATE_HOME'] == f'{h}/.local/state'
    assert rep['env_XDG_CACHE_HOME'] == f'{h}/.cache'
    # TMPDIR is /var/tmp, the folder of the cache mounted there (on disk, a short path whatever the home), for large files.
    assert rep['env_TMPDIR'] == '/var/tmp' and rep['env_SQLITE_TMPDIR'] == '/var/tmp', (rep['env_TMPDIR'], rep['env_SQLITE_TMPDIR'])
    # In the view TMPDIR is a folder outside the cache, which no app can see (THREAT-MODEL.md, "Mount points of the view").
    disk_tmp = h / '.cache/panpak/.tmp' / ID if VIEW else cache / 'tmp'
    assert disk_tmp.is_dir() and not any(disk_tmp.iterdir()), 'the last copy to end empties TMPDIR'
    if VIEW:
        # Nothing is mounted inside the private home: the mounts are links to the folder of the mounts of the view.
        assert os.readlink(userdata / '.cache') == '/panpak/cache', os.readlink(userdata / '.cache')
        assert os.readlink(cfg / 'gtk-3.0') == '/panpak/home/.config/gtk-3.0', os.readlink(cfg / 'gtk-3.0')
    assert rep['env_XDG_CONFIG_DIRS'] == '/etc/xdg', rep['env_XDG_CONFIG_DIRS']
    assert rep['env_XDG_DATA_DIRS'] == '/usr/local/share:/usr/share', rep['env_XDG_DATA_DIRS']
    assert not (cfg / 'fontconfig/fonts.conf').exists(), 'no generated fonts.conf in the view: fontconfig reads the real one'
    print('base layout: ok')

    # 1b. Where the folder for /tmp in the system's /dev/shm cannot be used (here it is not private: another user could read it), each copy
    # keeps a tmpfs of its own with the size cap, never a folder of the small runtime folder; a full /tmp is said in plain words, once (the
    # app holds it full for a few seconds; the watcher looks every two).
    shared_tmp = Path('/dev/shm') / f'panpak-{os.getuid()}-tmp' / ID
    assert shared_tmp.is_dir() and shared_tmp.stat().st_mode & 0o777 == 0o700, 'the first start made the shared /tmp of the app, private'
    shared_tmp.chmod(0o755)
    try:
        rc, rep, err = lab.run('one', 'two')
    finally:
        shared_tmp.chmod(0o700)
    assert rc == 0, err
    expect(rep, write_tmp='ok', tmp_cap='deny', tmpdir_big='ok')
    assert err.count('its temporary folder /tmp is full') == 1, f'a full /tmp was not said once:\n{err}'
    assert '256 MiB is the most one app may keep there' in err, err
    assert not any(shared_tmp.iterdir()), 'a copy wrote in a shared /tmp that is not private'
    print('a shared /tmp that cannot be used: a private /tmp with the cap, and a full one is said once: ok')

    # 2a. A file that the app wrote is not started directly (W^X on execve): the probes above ran a copy of /usr/bin/true from the folders of the app, from /tmp, from TMPDIR
    # and from /dev/shm and were refused, while the program of the system ran. With `exec_written` the same programs run.
    p = lab.install('[permissions]\nexec_written = true\n')
    assert p.returncode == 0, p.stdout + p.stderr
    assert 'Run programs that it downloads' in p.stdout, p.stdout
    rc, rep, err = lab.run()
    assert rc == 0, err
    expect(rep, exec_data='ok', exec_cache='ok', exec_tmp='ok', exec_tmpdir='ok', exec_shm='ok', exec_system='ok')
    p = lab.install('')
    assert p.returncode == 0, p.stdout + p.stderr
    # An app that wrote a program and ended with an error: one line in the log names the file and the permission. With the permission, none.
    rc, _, err = lab.run('wxfail')
    assert rc == 3 and err.count('wxhint-tool') == 1 and err.rstrip().endswith('Its author can ask for the permission exec_written.') and 'allow-own-programs' not in err, (rc, err)
    p = lab.install('[permissions]\nexec_written = true\n')
    assert p.returncode == 0, p.stdout + p.stderr
    rc, _, err = lab.run('wxfail')
    assert rc == 3 and 'wxhint-tool' not in err, (rc, err)
    p = lab.install('')
    assert p.returncode == 0, p.stdout + p.stderr
    print('written programs: refused by default, allowed with exec_written, a hint in the log when the app fails after writing one: ok')

    own_programs(lab)

    # 2b. gsettings is looked for in system paths only: a program planted in PATH is not run.
    fake = work / 'fakebin'
    fake.mkdir()
    marker = work / 'planted-gsettings-ran'
    gs = fake / 'gsettings'
    gs.write_text(f'#!/bin/sh\ntouch {marker}\ncase "$3" in color-scheme) echo "\'prefer-dark\'";; gtk-theme) echo "\'Yaru\'";; esac\n')
    gs.chmod(0o755)
    path = lab.env['PATH']
    lab.env['PATH'] = f'{fake}:{path}'
    rc, rep, err = lab.run()
    assert rc == 0 and rep['env_GTK_THEME'] == 'UNSET' and not marker.exists(), 'a gsettings from PATH was used'
    lab.env['GTK_THEME'] = 'Custom'
    expect(lab.run()[1], env_GTK_THEME='Custom')
    del lab.env['GTK_THEME']
    lab.env['PATH'] = path
    print('gsettings only from system paths: ok')

    # 2c. The app does not find the session bus or the agents (the Rust tests cover the dark theme).
    # Control: outside the sandbox the same tools reach the private bus.
    for cmd in (['dbus-send', '--session', '--print-reply', '--dest=org.freedesktop.DBus', '/', 'org.freedesktop.DBus.ListNames'],
                ['gdbus', 'call', '--session', '--dest', 'org.freedesktop.DBus', '--object-path', '/', '--method', 'org.freedesktop.DBus.ListNames'],
                ['busctl', '--user', 'list'],
                ['dbus-send', '--system', '--print-reply', '--dest=org.freedesktop.DBus', '/', 'org.freedesktop.DBus.ListNames'],
                ['gdbus', 'call', '--system', '--dest', 'org.freedesktop.DBus', '--object-path', '/', '--method', 'org.freedesktop.DBus.ListNames'],
                ['busctl', '--system', 'list']):
        c = subprocess.run(cmd, env=lab.env, capture_output=True, timeout=20)
        assert c.returncode == 0, f'control failed (the test bus does not work): {cmd[0]}: {c.stderr!r}'
    rc, rep, err = lab.run()
    expect(rep, libdbus='none', gdbus='none', sdbus='none', sysbus_libdbus='none', sysbus_gdbus='none', sysbus_sdbus='none',
           env_DBUS_SESSION_BUS_ADDRESS='disabled:', env_DBUS_SYSTEM_BUS_ADDRESS='disabled:',
           env_SSH_AUTH_SOCK='UNSET', env_GPG_AGENT_INFO='UNSET', env_SSH_AGENT_PID='UNSET')
    print('session bus and agents hidden: ok')

    # 3. Missing optional paths (no qt5ct, no ~/.fonts, no kdeglobals) do not stop the start: case 1 had none.
    # 4. Launch arguments and environment with placeholders; home paths ro and rw.
    p = lab.install(
        '[launch]\nargs = ["--profile", "${XDG_CONFIG_HOME}/prof", "--tmp=${TMPDIR}"]\n'
        '[launch.env]\nFOO = "${XDG_STATE_HOME}/foo"\nIPYTHONDIR = "${XDG_CONFIG_HOME}/ipython"\n'
        '[permissions]\n'
        '[[permissions.home_paths]]\npath = "Notes"\naccess = "rw"\n'
        '[[permissions.home_paths]]\npath = "Docs"\naccess = "ro"\n'
        '[[permissions.home_paths]]\npath = "Missing/Dir"\naccess = "rw"\n'
        '[[permissions.home_paths]]\npath = "Absent"\naccess = "ro"\n')
    assert p.returncode == 0, p.stdout + p.stderr
    for want in ('Read, change and delete Notes in your home folder', 'Read Docs in your home folder', 'Read, change and delete Missing/Dir in your home folder', 'Read Absent in your home folder'):
        assert want in p.stdout, (want, p.stdout)
    rc, rep, err = lab.run('tail')
    assert rc == 0, err
    expect(rep, write_notes='ok', read_notes='ok', read_docs='ok', write_docs='deny', write_home_file='ok',
           read_gh='deny', args=f'--profile {h}/.config/prof --tmp=/var/tmp tail',
           env_FOO=f'{h}/.local/state/foo', env_IPYTHONDIR=f'{h}/.config/ipython')
    assert (h / 'Notes/n.txt').exists() and not (h / 'Docs/new.txt').exists()
    assert (h / 'Missing/Dir').is_dir(), 'rw home path was not created'
    assert not (h / 'Absent').exists(), 'ro home path was created'
    print('launch fields and home paths: ok')

    # 5. A home path that is a link, or a link inside the path, blocks the start.
    outside = work / 'outside'
    outside.mkdir()
    for name, setup in [('Notes', lambda: ((h / 'Notes').rename(h / 'Notes.real'), (h / 'Notes').symlink_to(outside))),
                        ('Missing/Dir', lambda: ((h / 'Missing').rename(h / 'Missing.real'), (h / 'Missing').symlink_to(outside)))]:
        setup()
        rc, rep, err = lab.run()
        assert rc != 0 and 'PANPAK-E3000' in err and 'symbolic link' in err, (name, rc, err)
        assert not rep, 'the app started although a home path is a link'
        assert list(outside.iterdir()) == [], 'something was created through the link'
        (h / name.split('/')[0]).unlink()
        (h / (name.split('/')[0] + '.real')).rename(h / name.split('/')[0])
    # rw on a file is refused.
    (h / 'Notes').rmdir() if not any((h / 'Notes').iterdir()) else (h / 'Notes/n.txt').unlink()
    (h / 'Notes').rmdir()
    (h / 'Notes').write_text('a file\n')
    rc, rep, err = lab.run()
    assert rc != 0 and 'PANPAK-E3000' in err and 'rw needs a folder' in err, (rc, err)
    (h / 'Notes').unlink()
    (h / 'Notes').mkdir()
    print('links and files as home paths: refused')

    # 5b. A package that asks for the bus socket gets a plain warning at install.
    p = lab.install('[permissions]\nsockets_allow = ["$XDG_RUNTIME_DIR/bus"]\n')
    assert p.returncode == 0 and 'Use the message bus of your whole desktop' in p.stdout, p.stdout
    lab.install('')
    print('bus warning: ok')

    # 6. Install shows permissions; refused fields do not install.
    for extra, code in [('[launch.env]\nLD_PRELOAD = "/x"\n', 'PANPAK-E0007'),
                        ('[launch]\nargs = ["${HOME}"]\n', 'PANPAK-E0007'),
                        ('[[permissions.home_paths]]\npath = ".config"\naccess = "rw"\n', 'PANPAK-E0007'),
                        ('[[permissions.home_paths]]\npath = ".config/autostart"\naccess = "rw"\n', 'PANPAK-E0007'),
                        ('[[permissions.home_paths]]\npath = ".local/bin"\naccess = "ro"\n', 'PANPAK-E0007'),
                        ('[[permissions.home_paths]]\npath = "a/../b"\naccess = "ro"\n', 'PANPAK-E0007')]:
        tree = work / 'bad-tree'
        shutil.rmtree(tree, ignore_errors=True)
        (tree / 'bin').mkdir(parents=True)
        (tree / 'bin/probe').write_text('#!/bin/sh\n')
        (tree / 'bin/probe').chmod(0o755)
        (tree / 'panpak.toml').write_text(
            f'[app]\nid = "{ID}"\nname = "Dirs"\nversion = "9"\nentry = "bin/probe"\n{extra}\n[update]\nkey = "{lab.pub}"\n')
        p = lab.cli('pack', tree, '--stub', lab.stub, '--secret-file', lab.key, '-o', work / 'bad.panpak', check=False)
        assert p.returncode != 0 and code in p.stderr, (extra, p.stdout, p.stderr)
    print('hostile launch fields and home paths: refused at pack')

    # 7. data path / data clear.
    p = lab.cli('data', 'path', ID)
    assert str(userdata) in p.stdout and str(cache) in p.stdout, p.stdout
    (userdata / '.local/share/link-out').symlink_to(outside)
    (outside / 'keep.txt').write_text('keep\n')
    p = lab.cli('data', 'clear', ID, check=False)
    assert p.returncode != 0 and 'PANPAK-E5004' in p.stderr and userdata.exists(), 'clear without --yes must not delete'
    p = lab.cli('data', 'clear', '--yes', ID)
    assert not userdata.exists() and not cache.exists(), p.stdout
    assert (outside / 'keep.txt').read_text() == 'keep\n', 'clear followed a link'
    assert (old / 'legacy.txt').exists(), 'clear touched the old app folder'
    assert (h / 'Notes').is_dir() and (h / 'Docs/ro.txt').exists(), 'clear touched home paths'
    assert (h / '.local/share/panpak/apps' / ID / 'current').exists(), 'clear touched the store'
    p = lab.cli('data', 'clear', '--yes', ID)
    assert 'deleted 0 folder' in p.stdout
    p = lab.cli('data', 'clear', '--yes', '../x', check=False)
    assert p.returncode != 0 and 'PANPAK-E0006' in p.stderr
    # A link in place of a root is refused.
    userdata.parent.mkdir(parents=True, exist_ok=True)
    userdata.symlink_to(outside)
    p = lab.cli('data', 'clear', '--yes', ID, check=False)
    assert p.returncode != 0 and (outside / 'keep.txt').exists()
    userdata.unlink()
    print('data path/clear: ok')

    # 8. An update that asks for new permissions needs a yes; one that does not asks nothing.
    import socket
    sock = socket.socket()
    sock.bind(('127.0.0.1', 0))
    port = sock.getsockname()[1]
    sock.close()
    serve = work / 'serve'
    serve.mkdir()
    url = f'http://127.0.0.1:{port}/remote.panpak'
    p = lab.cli('install', '--yes', '--trust-first-key', '--runtime', lab.stub, lab.pack('', url), check=False)
    assert p.returncode == 0, p.stdout + p.stderr
    assert 'asks for more than' not in p.stdout and 'isolation layers:' in p.stdout, p.stdout
    server = subprocess.Popen([sys.executable, str(ROOT / 'tests/range_server.py'), str(serve), str(port), 'normal'],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(0.5)
        current = h / f'.local/share/panpak/apps/{ID}/current'
        before = current.readlink()
        more = '[permissions]\nnetwork = true\nnetwork_bind_tcp = [2658]\n[[permissions.home_paths]]\npath = "Notes"\naccess = "rw"\n'
        shutil.copy(lab.pack(more, url), serve / 'remote.panpak')
        update = ['update', '--allow-insecure-http', '--timeout', '10']
        # Neither a missing terminal nor --yes accepts new permissions.
        for extra in ([], ['--yes']):
            p = lab.cli(*update, *extra, ID, check=False)
            assert p.returncode != 0 and 'PANPAK-E5004' in p.stderr, (extra, p.stdout + p.stderr)
            assert '--accept-new-permissions' in p.stderr and '--yes does not accept' in p.stderr, p.stderr
            assert 'asks for more than the version you have' in p.stdout and 'on the ports 2658' in p.stdout and 'Read, change and delete Notes in your home folder' in p.stdout and 'you stay on the current version' in p.stdout, p.stdout
            assert current.readlink() == before, 'update was published without an explicit yes'
        p = lab.cli(*update, '--accept-new-permissions', ID)
        assert current.readlink() != before and 'Read, change and delete Notes in your home folder' in p.stdout, p.stdout
        before = current.readlink()
        shutil.copy(lab.pack(more, url), serve / 'remote.panpak')
        p = lab.cli(*update, ID)
        assert current.readlink() != before and 'asks for more than' not in p.stdout, p.stdout
        # install over an installed app follows the same rule.
        richer = more + '[[permissions.home_paths]]\npath = "Docs"\naccess = "ro"\n'
        pkg2 = lab.pack(richer, url)
        before = current.readlink()
        for extra in ([], ['--yes']):
            p = lab.cli('install', *extra, '--runtime', lab.stub, pkg2, check=False)
            assert p.returncode != 0 and 'PANPAK-E5004' in p.stderr and 'Read Docs in your home folder' in p.stdout, (extra, p.stdout + p.stderr)
            assert current.readlink() == before, 'install replaced the app without an explicit yes'
        p = lab.cli('install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub, pkg2)
        assert current.readlink() != before
        before = current.readlink()
        p = lab.cli('install', '--yes', '--trust-first-key', '--runtime', lab.stub, pkg2)
        assert 'asks for more than' not in p.stdout, p.stdout
        # The kernel warning follows the Landlock level of this machine.
        doctor = lab.cli('doctor', check=False).stdout
        print('doctor:', next(l for l in doctor.splitlines() if 'local sockets' in l))
    finally:
        server.terminate()
        server.wait(timeout=5)
    print('update confirmation: ok')
    print('all ok')
    for bus in (lab.bus, lab.sysbus):
        bus.terminate()
        bus.wait(timeout=5)
    isolation.remove_owned(lab.runtime, Path(lab.runtime).parent)


if __name__ == '__main__':
    main()
