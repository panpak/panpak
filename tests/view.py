#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""End-to-end test of the isolated view (bubblewrap) and of the start without it.

Usage: python3 tests/view.py [work-directory]
Build release first. Everything runs in an isolated HOME inside the work directory. The app is a
Python script that reports what it sees: the sockets of a fake session (bus, systemd, gpg-agent,
ssh-agent, Wayland, PipeWire, PulseAudio, the system bus), /tmp, name resolution, the namespaces
and the Landlock rules. Every check is made twice: in the view and, in a copy of the machine where
/usr/bin/bwrap is not usable, as before the view existed.
"""
import atexit
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import app_dirs  # noqa: E402
import fake_programs  # noqa: E402
import isolation  # noqa: E402

PROBE = r'''#!/usr/bin/python3
import glob, os, socket, sys
out = {}
rt = os.environ.get('XDG_RUNTIME_DIR', '')

def conn(path, kind=socket.SOCK_STREAM):
    s = socket.socket(socket.AF_UNIX, kind)
    s.settimeout(2)
    try:
        s.connect(path)
        return 'ok'
    except FileNotFoundError:
        return 'absent'
    except PermissionError:
        return 'deny'
    except OSError as e:
        return f'err{e.errno}'
    finally:
        s.close()

for name, path in {
    'bus': rt + '/bus', 'systemd_private': rt + '/systemd/private', 'gpg_agent': rt + '/gnupg/S.gpg-agent',
    'gpg_agent_ssh': rt + '/gnupg/S.gpg-agent.ssh', 'ssh_agent': rt + '/ssh-agent',
    'wayland': rt + '/wayland-0', 'pipewire': rt + '/pipewire-0', 'pulse': rt + '/pulse/native',
    'system_bus_fake': rt + '/system_bus_socket', 'system_bus': '/run/dbus/system_bus_socket',
}.items():
    out['sock_' + name] = conn(path)
def load_module():
    """The command that loads a module (51), with nothing after it, to the sound server: the number that a server which sends it back got."""
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(2)
    try:
        s.connect(rt + '/pulse/native')
        s.sendall(bytes([0, 0, 0, 10, 255, 255, 255, 255]) + bytes(12) + b'L\0\0\0\x33L\0\0\0\x07')
        return str(int.from_bytes(s.recv(30)[21:25], 'big'))
    except OSError:
        return 'no answer'

out['pulse_load_module'] = load_module()
out['panpak_sound_dir'] = 'present' if os.path.exists(rt + '/panpak-sound') else 'absent'
if '--sound-ends' in sys.argv:
    # The test ends the filter of this copy: the socket stops answering, and no other one takes its place.
    import time
    for _ in range(200):
        if conn(rt + '/pulse/native') != 'ok':
            break
        time.sleep(0.1)
    # Open and without sound until the test has read what Panpak says of it.
    for _ in range(300):
        if os.path.exists(os.environ['XDG_DATA_HOME'] + '/seen'):
            break
        time.sleep(0.1)
    out['pulse_after_the_end'] = conn(rt + '/pulse/native')
    out['pulse_folder'] = ' '.join(sorted(os.listdir(rt + '/pulse')))
out['sock_journal'] = conn('/run/systemd/journal/socket', socket.SOCK_DGRAM)
out['sock_journal_devlog'] = conn('/run/systemd/journal/dev-log', socket.SOCK_DGRAM)
try:
    _d = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
    _d.sendto(b'<14>panpak view probe', '/run/systemd/journal/dev-log')
    out['sock_journal_sendto'] = 'ok'
except FileNotFoundError:
    out['sock_journal_sendto'] = 'absent'
except OSError as e:
    out['sock_journal_sendto'] = 'deny' if e.errno == 13 else f'err{e.errno}'
# Sockets of container managers and of snap: /run is a new tmpfs in the view, so those below it are gone. The LXD
# paths below /var are not under /run: they are reported, whether or not the machine has LXD (it may not).
for name, path in {
    'docker': '/run/docker.sock', 'docker_var': '/var/run/docker.sock', 'containerd': '/run/containerd/containerd.sock',
    'podman': '/run/podman/podman.sock', 'snapd': '/run/snapd.socket', 'libvirt': '/run/libvirt/libvirt-sock',
    'lxd_snap': '/var/snap/lxd/common/lxd/unix.socket', 'lxd_lib': '/var/lib/lxd/unix.socket',
}.items():
    out['sock_' + name] = conn(path)
# A socket the harness made outside /run, /tmp and the home folder, standing for any such system socket.
fake = [a for a in sys.argv[1:] if a.startswith('/var/tmp/')]
if fake:
    out['sock_outside_run'] = conn(fake[0])
disp = os.environ.get('DISPLAY', '')
# DISPLAY is :N, or the path of the socket when the system's libxcb reads that form (PANPAK-FORMAT.md §9).
out['sock_x11'] = conn('/tmp/.X11-unix/X' + disp[1:].split('.')[0]) if disp.startswith(':') else conn(disp) if disp.startswith('/tmp/.X11-unix/') else 'nodisplay'
out['env_DISPLAY'] = disp
# The real home of the user: in the view it is HOME; without the view HOME is the private home of the app.
home = os.environ.get('PANPAK_TEST_REAL_HOME') or os.path.expanduser('~')
out['sock_ssh_cm'] = conn(home + '/.ssh/cm-test')
out['sock_gpg_home'] = conn(home + '/.gnupg/S.gpg-agent')
out['home_ssh_dir'] = 'present' if os.path.exists(home + '/.ssh') else 'absent'
out['home_gnupg_dir'] = 'present' if os.path.exists(home + '/.gnupg') else 'absent'
store = home + '/.local/share/panpak'
for name in ('packages', 'blobs', 'apps', 'abi-cache', 'userdata/org.other.app'):
    out['store_' + name.replace('/', '_').replace('-', '_').replace('.', '_')] = 'present' if os.path.exists(store + '/' + name) else 'absent'
out['store_trees'] = 'present' if os.path.isdir(store + '/trees') else 'absent'
out['store_farms'] = 'present' if os.path.isdir(store + '/farms') else 'absent'
out['store_runtime'] = 'present' if glob.glob(store + '/runtimes/*/panpak-stub') else 'absent'
out['home_secret'] = 'present' if os.path.exists(home + '/.config/gh/hosts.yml') else 'absent'
out['home_xauthority'] = 'present' if os.path.exists(home + '/.Xauthority') else 'absent'
for name, path in {'gtk': home + '/.config/gtk-3.0/settings.ini', 'font': home + '/.local/share/fonts/f.txt',
                   'icon': home + '/.local/share/icons/MyTheme/i.txt', 'hicolor': home + '/.local/share/icons/hicolor/h.txt', 'mimeapps': home + '/.config/mimeapps.list',
                   'notes': home + '/Notes/n.txt', 'docs_ro': home + '/Docs/ro.txt', 'xauthority': home + '/.Xauthority'}.items():
    try:
        open(path).read()
        out['read_' + name] = 'ok'
    except OSError as e:
        out['read_' + name] = f'err{e.errno}'
for name, path in {'gtk': home + '/.config/gtk-3.0/settings.ini', 'notes': home + '/Notes/n.txt', 'docs_ro': home + '/Docs/ro.txt',
                   'stray': home + '/stray.txt'}.items():
    try:
        open(path, 'a').write('x')
        out['write_' + name] = 'ok'
    except OSError as e:
        out['write_' + name] = f'err{e.errno}'
# The home folder as the app sees it, and the user folders of the manifest.
try:
    out['home_entries'] = ','.join(sorted(os.listdir(home)))
except OSError as e:
    out['home_entries'] = f'err{e.errno}'
for name, rel in (('music', 'Music'), ('docs', 'Documents'), ('pics', 'Pictures')):
    try:
        out['list_' + name] = str(len(os.listdir(home + '/' + rel)))
    except OSError as e:
        out['list_' + name] = f'err{e.errno}'
    try:
        open(home + '/' + rel + '/w.txt', 'w').write('x')
        out['write_' + name] = 'ok'
    except OSError as e:
        out['write_' + name] = f'err{e.errno}'
try:
    out['user_dirs_file'] = open(os.environ['XDG_CONFIG_HOME'] + '/user-dirs.dirs').read().replace('\n', '|')
except OSError as e:
    out['user_dirs_file'] = f'err{e.errno}'

# Opening addresses: xdg-open in the view, by name and by full path.
import shutil, subprocess, time
def op(*a, exe='xdg-open'):
    time.sleep(0.5)
    try:
        r = subprocess.run([exe, *a], capture_output=True, timeout=10, text=True)
        return str(r.returncode)
    except Exception as e:
        return 'exc'
out['open_which'] = shutil.which('xdg-open') or 'none'
out['open_https'] = op('https://example.org/a')
out['open_file'] = op('file:///etc/passwd')
out['open_mailto'] = op('mailto:a@b.org?subject=hi')
out['open_attach'] = op('mailto:a@b.org?attach=/etc/passwd')
out['open_fullpath'] = op('https://example.org/full', exe='/usr/bin/xdg-open') if os.path.exists('/usr/bin/xdg-open') else 'nofile'
out['open_option'] = op('--version')
if '--many' in sys.argv:
    out['many'] = ''.join(op(f'https://example.org/many{i}') for i in range(14))
    out['count_seen'] = str(any('opened' in f for _, _, f in os.walk(os.environ['XDG_RUNTIME_DIR'])))
out['open_two'] = op('https://example.org/x', 'https://example.org/y')
try:
    from gi.repository import Gio
    out['gio_https'] = Gio.AppInfo.get_default_for_uri_scheme('https').get_id()
    out['gio_mailto'] = Gio.AppInfo.get_default_for_uri_scheme('mailto').get_id()
    out['gio_launch'] = str(Gio.AppInfo.launch_default_for_uri('https://example.org/gio', None))
except Exception as e:
    out['gio_https'] = 'nogi'
out['args'] = ' '.join(sys.argv[1:])
out['x11_dir'] = ('present' if os.listdir('/tmp/.X11-unix') else 'empty') if os.path.isdir('/tmp/.X11-unix') else 'absent'
# In the view the X11 folder of the shared /tmp is a mount point of this copy: the app can neither remove it nor move it away (so it cannot
# put a link at that name for a later start). Only tried where it is a mount point (the view): without the view the folder is the machine's.
def refused(fn):
    try:
        fn()
        return 'ok'
    except OSError as e:
        return f'refused{e.errno}'
if os.path.isdir('/tmp/.X11-unix') and os.path.ismount('/tmp/.X11-unix'):
    out['x11_dir_rmdir'] = refused(lambda: os.rmdir('/tmp/.X11-unix'))
    out['x11_dir_rename'] = refused(lambda: os.rename('/tmp/.X11-unix', '/tmp/.X11-unix-moved'))
out['run_entries'] = ','.join(sorted(os.listdir('/run')))
# Without the view Landlock lets the app list the runtime folder only when it is below a folder that the app may read (it used to be in /tmp).
try:
    out['rt_entries'] = ','.join(sorted(os.listdir(rt))) if os.path.isdir(rt) else 'none'
except OSError as e:
    out['rt_entries'] = f'err{e.errno}'

# /tmp: a file the harness made in the real /tmp (its name is the first argument).
marker = [a for a in sys.argv[1:] if a.startswith('/tmp/')]
if marker:
    out['tmp_marker'] = 'visible' if os.path.exists(marker[0]) else 'hidden'
if '--hold' in sys.argv:
    # A first copy of the app: leave marks in TMPDIR (on disk, shared by the copies) and /dev/shm and wait for the harness to let go.
    import time as _t
    open(os.environ['TMPDIR'] + '/copy-held', 'w').write('x')
    open('/dev/shm/copy-shm', 'w').write('x')
    open('/tmp/copy-tmp', 'w').write('x')
    for _ in range(300):
        if os.path.exists(os.environ['TMPDIR'] + '/copy-release'):
            break
        _t.sleep(0.1)
out['tmp_copy'] = ','.join(sorted(n for n in os.listdir(os.environ['TMPDIR']) if n.startswith('copy-')))
out['shm_copy'] = ','.join(sorted(n for n in os.listdir('/dev/shm') if n.startswith('copy-')))
out['tmp_shared'] = ','.join(sorted(n for n in os.listdir('/tmp') if n.startswith('copy-')))
out['tmp_entries'] = len(os.listdir('/tmp'))
out['env_TMPDIR'] = os.environ.get('TMPDIR', 'UNSET')
out['env_PULSE_SERVER'] = os.environ.get('PULSE_SERVER', 'UNSET')
out['env_SQLITE_TMPDIR'] = os.environ.get('SQLITE_TMPDIR', 'UNSET')
try:
    open(os.environ['TMPDIR'] + '/w', 'w').write('x')
    out['write_tmpdir'] = 'ok'
except OSError as e:
    out['write_tmpdir'] = f'err{e.errno}'
try:
    open(os.environ['XDG_DATA_HOME'] + '/w', 'w').write('x')
    out['write_data'] = 'ok'
except OSError as e:
    out['write_data'] = f'err{e.errno}'
try:
    open(os.environ['XDG_RUNTIME_DIR'] + '/app-socket-test', 'w').write('x')
    out['write_runtime'] = 'ok'
except OSError as e:
    out['write_runtime'] = f'err{e.errno}'

# Landlock: the file is visible in the view, and only Landlock refuses to read it.
try:
    open(os.path.expanduser('~/.config/gh/hosts.yml')).read()
    out['read_secret'] = 'ok'
except OSError as e:
    out['read_secret'] = f'err{e.errno}'
out['no_new_privs'] = [l.split()[1] for l in open('/proc/self/status') if l.startswith('NoNewPrivs')][0]

# A server on the loopback that the app starts and uses itself, on a port it picks (OpenShot does this).
try:
    _l = socket.socket()
    _l.bind(('127.0.0.1', 0))
    _l.listen(1)
    socket.create_connection(_l.getsockname(), 2).close()
    out['tcp_self'] = 'ok'
except OSError as e:
    out['tcp_self'] = f'err{e.errno}'

# Name resolution.
try:
    out['resolv_conf'] = 'ok' if open('/etc/resolv.conf').read().strip() else 'empty'
except OSError as e:
    out['resolv_conf'] = f'err{e.errno}'
try:
    socket.getaddrinfo('example.com', 443)
    out['dns'] = 'ok'
except OSError as e:
    out['dns'] = 'fail'
# The socket of systemd-resolved, which looks names up for whoever connects: only its presence is looked at.
out['resolver_socket'] = 'present' if os.path.lexists('/run/systemd/resolve/io.systemd.Resolve') else 'absent'

# The FUSE tree of GVfs: is `$XDG_RUNTIME_DIR/gvfs` a mount of its own (another device than the runtime folder), and can the app list it (Landlock lets it)?
try:
    _g, _r = os.lstat(rt + '/gvfs'), os.lstat(rt)
    out['gvfs_fuse'] = 'mount' if _g.st_dev != _r.st_dev else 'folder'
    try:
        out['gvfs_fuse_list'] = 'ok' if os.listdir(rt + '/gvfs') == [] else 'full'
    except OSError as e:
        out['gvfs_fuse_list'] = f'err{e.errno}'
except FileNotFoundError:
    out['gvfs_fuse'] = 'absent'
except OSError as e:
    out['gvfs_fuse'] = f'err{e.errno}'

# Network: a datagram and a connection to the listeners the harness keeps on the loopback of the host.
net_port = [a.split('=')[1] for a in sys.argv[1:] if a.startswith('--net-port=')]
if net_port:
    try:
        u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        u.sendto(b'udp-from-the-app', ('127.0.0.1', int(net_port[0])))
        out['udp_loopback'] = 'sent'
    except OSError as e:
        out['udp_loopback'] = f'err{e.errno}'
    try:
        t = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        t.settimeout(2)
        t.connect(('127.0.0.1', int(net_port[0])))
        out['tcp_loopback'] = 'ok'
    except OSError as e:
        out['tcp_loopback'] = f'err{e.errno}'
    # /proc/net/dev lists the interfaces of the network namespace of the process.
    out['net_ifaces'] = ','.join(sorted(l.split(':')[0].strip() for l in open('/proc/net/dev').read().splitlines()[2:]))

# Namespaces and processes.
for ns in ('pid', 'ipc', 'mnt', 'user', 'net'):
    out['ns_' + ns] = os.readlink(f'/proc/self/ns/{ns}')
out['procs'] = len([d for d in os.listdir('/proc') if d.isdigit()])
out['own_pid'] = os.getpid()
out['sid'] = os.getsid(0)
out['uid_map'] = ' '.join(open('/proc/self/uid_map').read().split())

# `/proc/sys` is a read-only mount of its own in every view: the sysctl files cannot be written, and the mount cannot be changed by the app.
out['proc_sys_mount'] = 'absent'
for _l in open('/proc/self/mountinfo'):
    _f = _l.split()
    if _f[4] == '/proc/sys':
        out['proc_sys_mount'] = 'ro' if 'ro' in _f[5].split(',') else 'rw'
try:
    open('/proc/sys/net/ipv4/ip_forward', 'w').close()
    out['proc_sys_write'] = 'ok'
except OSError as e:
    out['proc_sys_write'] = f'err{e.errno}'
out['uid'] = os.getuid()

# A file given with `panpak open`: the argument is the path.
if len(sys.argv) > 1 and sys.argv[1].endswith('.doc'):
    try:
        open(sys.argv[1], 'a').write('more\n')
        out['open_write'] = 'ok'
    except OSError as e:
        out['open_write'] = f'err{e.errno}'
    out['open_read'] = 'ok' if os.path.exists(sys.argv[1]) else 'err'

with open(os.environ['XDG_DATA_HOME'] + '/report.txt', 'w') as f:
    for k, v in out.items():
        f.write(f'{k}={v}\n')
'''


class Fake:
    """Listening sockets that play the sockets of a desktop session."""

    def __init__(self, rt, home):
        self.socks = []
        paths = [Path(rt) / rel for rel in ['wayland-0', 'pipewire-0', 'pulse/native', 'systemd/private', 'gnupg/S.gpg-agent',
                                            'gnupg/S.gpg-agent.ssh', 'ssh-agent']]
        # Sockets in the home folder: SSH ControlMaster and a gpg-agent outside /run.
        paths += [Path(home) / '.ssh/cm-test', Path(home) / '.gnupg/S.gpg-agent']
        self.by_path = {}
        for p in paths:
            p.parent.mkdir(parents=True, exist_ok=True)
            self.listen(p)

    def listen(self, p):
        s = socket.socket(socket.AF_UNIX)
        s.bind(str(p))
        s.listen(16)
        self.socks.append(s)
        self.by_path[str(p)] = s
        threading.Thread(target=self.accept, args=(s,), daemon=True).start()

    @contextlib.contextmanager
    def without(self, p):
        """The socket `p` taken away for a while, then listening again."""
        s = self.by_path.pop(str(p))
        s.close()
        os.unlink(p)
        try:
            yield
        finally:
            self.listen(p)

    @staticmethod
    def accept(s):
        while True:
            try:
                c, _ = s.accept()
                c.close()
            except OSError:
                return


def xvfb():
    """(binary, environment) for a private X server, or None."""
    binary = os.environ.get('PANPAK_XVFB') or shutil.which('Xvfb')
    if not binary:
        return None
    env = dict(os.environ)
    libs = Path(binary).resolve().parents[1] / 'lib/x86_64-linux-gnu'
    if libs.is_dir():
        env['LD_LIBRARY_PATH'] = str(libs)
    return binary, env


def start_xvfb(display):
    x = xvfb()
    if not x:
        return None
    binary, env = x
    proc = subprocess.Popen([binary, f':{display}', '-screen', '0', '640x480x24', '-nolisten', 'tcp'], env=env,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(50):
        if Path(f'/tmp/.X11-unix/X{display}').exists():
            return proc
        time.sleep(0.1)
    proc.kill()
    return None


def masked(lab, *cmd):
    """Run `cmd` in a copy of the machine where /usr/bin/bwrap cannot be used. Only the test does this:
    a user namespace with the real tree writable and an empty character device over the program."""
    prefix = ['/usr/bin/bwrap', '--unshare-user', '--bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc',
              '--ro-bind', '/dev/null', '/usr/bin/bwrap', '--']
    return subprocess.run(prefix + [str(c) for c in cmd], env=lab.env, capture_output=True, text=True,
                          timeout=120, stdin=subprocess.DEVNULL)


def start_on_terminal(lab, answer, program=None):
    """Start the app (its launcher, or `program`) on a pseudo terminal where /usr/bin/bwrap cannot be used, and type `answer` when the question of
    the consent ends with its choices. Returns the status and what was written on the terminal."""
    import select
    master, slave = os.openpty()
    prefix = ['/usr/bin/bwrap', '--unshare-user', '--bind', '/', '/', '--dev-bind', '/dev', '/dev', '--proc', '/proc',
              '--ro-bind', '/dev/null', '/usr/bin/bwrap', '--']
    p = subprocess.Popen(prefix + [str(program or lab.home / '.local/bin' / app_dirs.ID)], env=lab.env, stdin=slave,
                         stdout=subprocess.DEVNULL, stderr=slave)
    os.close(slave)
    buf, sent, end = b'', False, time.time() + 90
    while time.time() < end and p.poll() is None:
        r, _, _ = select.select([master], [], [], 0.3)
        if not r:
            continue
        try:
            buf += os.read(master, 4096)
        except OSError:
            break
        if not sent and buf.rstrip().endswith(b']'):
            os.write(master, answer.encode())
            sent = True
    p.wait(timeout=90)
    while select.select([master], [], [], 0.2)[0]:
        try:
            data = os.read(master, 4096)
        except OSError:
            break
        if not data:
            break
        buf += data
    os.close(master)
    return p.returncode, buf.decode(errors='replace')


def run_report(lab, launcher_args, mask):
    report = lab.home / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/report.txt'
    report.unlink(missing_ok=True)
    launcher = str(lab.home / '.local/bin' / app_dirs.ID)
    if mask:
        p = masked(lab, launcher, *launcher_args)
    else:
        p = subprocess.run([launcher, *launcher_args], env=lab.env, capture_output=True, text=True,
                           timeout=120, stdin=subprocess.DEVNULL)
    rep = dict(l.partition('=')[::2] for l in report.read_text().splitlines()) if report.exists() else {}
    return p, rep


def cmdline(pid):
    """The command line of a process, or '' when it has ended: a process can end between the listing of /proc and the read."""
    try:
        return Path(f'/proc/{pid}/cmdline').read_text(errors='ignore')
    except OSError:
        return ''


def descendants(pid):
    """The processes below this one that are there now."""
    found, stack = [], [pid]
    while stack:
        with contextlib.suppress(OSError):
            p = stack.pop()
            stack += [int(c) for t in Path(f'/proc/{p}/task').iterdir() for c in (t / 'children').read_text().split()]
            found.append(p)
    return found


def stub_memory(launcher_pid):
    """Memory of the outer stub (the resident process of a start in the view) below the launcher."""
    pids, stack = [], [launcher_pid]
    while stack:
        pid = stack.pop()
        pids.append(pid)
        try:
            stack += [int(c) for c in Path(f'/proc/{pid}/task/{pid}/children').read_text().split()]
        except OSError:
            pass
    for pid in pids:
        try:
            cmd = Path(f'/proc/{pid}/cmdline').read_bytes().split(b'\0')
            if Path(f'/proc/{pid}/exe').resolve().name == 'panpak-stub' and b'--panpak-inner' not in cmd:
                status = dict(l.split(':', 1) for l in Path(f'/proc/{pid}/status').read_text().splitlines())
                return {k: int(status[k].split()[0]) for k in ('VmRSS', 'VmHWM', 'Threads')}
        except OSError:
            continue
    raise AssertionError('the outer stub is not running')


def teardown(lab):
    """Stop the two buses and remove the runtime folder. Safe to call twice."""
    for bus in (lab.bus, lab.sysbus):
        if bus.poll() is None:
            bus.terminate()
            try:
                bus.wait(timeout=10)
            except subprocess.TimeoutExpired:
                bus.kill()
                bus.wait()
    # Helpers that the private bus started (dconf-service, for one) write into the runtime folder when the
    # bus goes away: stop what still has this folder in its environment, then remove the folder.
    wanted = f'XDG_RUNTIME_DIR={lab.runtime}'.encode()
    for _ in range(30):
        mine = []
        for d in os.listdir('/proc'):
            if d.isdigit() and int(d) != os.getpid():
                try:
                    if wanted in Path(f'/proc/{d}/environ').read_bytes().split(b'\0'):
                        mine.append(int(d))
                except OSError:
                    pass
        if not mine:
            break
        for pid in mine:
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
        time.sleep(0.1)
    isolation.remove_owned(lab.runtime, Path(lab.runtime).parent)


def check(rep, **want):
    app_dirs.expect(rep, **want)


def libxcb_reads_path():
    """The sign of panpak_core::xcbpath: the string unix: alone in the file of the system's libxcb.so.1 (from ldconfig -p)."""
    out = subprocess.run(['ldconfig', '-p'], capture_output=True, text=True, env={'LC_ALL': 'C', 'PATH': '/usr/sbin:/sbin:/usr/bin:/bin'}).stdout
    paths = [line.split(' => ')[-1].strip() for line in out.splitlines() if line.strip().startswith('libxcb.so.1 ') and 'x86-64' in line]
    if not paths:
        return False
    try:
        data = Path(paths[0]).read_bytes()
    except OSError:
        return False
    return len(data) <= 16 << 20 and b'\0unix:\0' in data


def front_end_says(lab, allowed):
    """Without the view a front end is told, before every other permission, that the converted app is not isolated, and whether the person allowed it."""
    d = json.loads(masked(lab, BIN_PANPAK(), 'inspect', '--json', app_dirs.ID).stdout)['data']
    perms = d['permissions']
    assert perms['can'][0]['id'] == 'no-view' and perms['can'][0]['level']['key'] == 'very-high', perms
    assert perms['protection']['key'] == ('off' if allowed else 'asks') and perms['cannot'] == [] and perms['note'] == '', perms


def main():
    work = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / 'target/view-test'
    if work.exists():
        isolation.require_inside(work, work.parent, 'work')
        subprocess.run(['chmod', '-R', 'u+w', str(work)], check=True)
        isolation.safe_rmtree(work, work.parent)
    work.mkdir(parents=True)
    app_dirs.PROBE = PROBE
    # The release build that reads a folder of fake programs: the opener of addresses gets a fake xdg-open (6c, 6f).
    app_dirs.BIN = fake_programs.require(fake_programs.RELEASE)
    lab = app_dirs.Lab(work, runtime_beside=True)
    # The socket of the opener of addresses is made in the runtime folder (its name has the process number); a path too long for a Unix socket
    # turns the opener off, and the app then has no `mimeapps.list` of its own, which this test checks. Said here, not as a later unexpected
    # result.
    opener = f'{isolation.app_runtime_dir(lab.runtime, app_dirs.ID)}/open.{2 ** 22}.sock'
    assert len(opener.encode()) < 108, f'the runtime folder {lab.runtime} is too long for the sockets made in it'
    # The runtime folder goes away on every way out: normal end, a failed check, an error before the try below.
    atexit.register(teardown, lab)
    h = lab.home
    (h / '.config/gh').mkdir(parents=True)
    (h / '.config/gh/hosts.yml').write_text('oauth_token: fake\n')
    # The user's own files: settings, fonts, icons, notes and secrets, and the folder of another app.
    for rel, text in {'.config/gtk-3.0/settings.ini': '[Settings]\n', '.config/mimeapps.list': '[Default Applications]\n',
                      '.local/share/fonts/f.txt': 'f', '.local/share/icons/MyTheme/i.txt': 'i', '.local/share/icons/hicolor/h.txt': 'h', 'Notes/n.txt': 'n', 'Docs/ro.txt': 'r',
                      '.local/share/panpak/userdata/org.other.app/secret': 's', '.Xauthority': ''}.items():
        (h / rel).parent.mkdir(parents=True, exist_ok=True)
        (h / rel).write_text(text)
    fake = Fake(lab.runtime, h)
    lab.env['WAYLAND_DISPLAY'] = 'wayland-0'
    # The marker has to be in /tmp itself (the test is that the view hides it). It has its own name: `marker` is used again below for another file, and the
    # `finally` that removes this one used to remove that one instead, so the marker was left in /tmp at every run.
    tmp_marker = Path('/tmp') / f'panpak-view-marker-{os.getpid()}'
    tmp_marker.write_text('host tmp\n')
    atexit.register(lambda m=tmp_marker: m.unlink(missing_ok=True))
    # A listening socket in /var/tmp: outside the folders the view replaces (home, /tmp, /run).
    outside = Path('/var/tmp') / f'panpak-view-outside-{os.getpid()}.sock'
    outside.unlink(missing_ok=True)
    outside_srv = socket.socket(socket.AF_UNIX)
    outside_srv.bind(str(outside))
    outside_srv.listen(4)
    threading.Thread(target=Fake.accept, args=(outside_srv,), daemon=True).start()
    host_ns = {ns: os.readlink(f'/proc/self/ns/{ns}') for ns in ('pid', 'ipc', 'mnt', 'user', 'net')}
    # Listeners on the loopback of the host (UDP and TCP, same port): what the app can reach on the network.
    net_got = []
    net_udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    net_udp.bind(('127.0.0.1', 0))
    net_port = net_udp.getsockname()[1]
    net_tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    net_tcp.bind(('127.0.0.1', net_port))
    net_tcp.listen(4)

    def net_listen():
        while True:
            try:
                data, _ = net_udp.recvfrom(100)
                net_got.append('udp')
            except OSError:
                return

    def net_accept():
        while True:
            try:
                c, _ = net_tcp.accept()
                net_got.append('tcp')
                c.close()
            except OSError:
                return

    threading.Thread(target=net_listen, daemon=True).start()
    threading.Thread(target=net_accept, daemon=True).start()
    net_arg = f'--net-port={net_port}'
    x = None
    try:
        status = subprocess.run(['/usr/bin/bwrap', '--unshare-user', '--ro-bind', '/', '/', '/usr/bin/true'],
                                capture_output=True)
        view_here = status.returncode == 0
        if not view_here:
            isolation.skip_part('view: the isolated view', 'bubblewrap is not usable here: only the start without the view is tested')

        # 1. A plain app: the base case.
        p = lab.install('')
        assert p.returncode == 0, p.stdout + p.stderr
        layers = next(l for l in p.stdout.splitlines() if l.startswith('isolation layers:'))
        print(p.stdout.strip().splitlines()[-3:])
        if view_here:
            assert 'isolated view (bubblewrap)' in layers, layers
        p, rep = run_report(lab, ['--marker', str(tmp_marker), str(outside), net_arg], mask=False)
        if view_here:
            assert p.returncode == 0, p.stderr
        else:
            # Without the view a package made here does not start (PANPAK-FORMAT.md §9.2); part 2 tests the start without it.
            assert p.returncode != 0 and 'PANPAK-E2009' in p.stderr, p.stderr
        gone = dict(sock_ssh_cm='absent', sock_gpg_home='absent', home_ssh_dir='absent', home_gnupg_dir='absent', home_secret='absent',
                    home_xauthority='absent', store_packages='absent', store_blobs='absent', store_apps='absent',
                    store_abi_cache='absent', store_userdata_org_other_app='absent', store_trees='present',
                    store_farms='present', store_runtime='present', read_gtk='ok', read_font='ok', read_icon='ok', read_hicolor='err2',
                    read_mimeapps='ok', read_notes='err2', read_docs_ro='err2', write_gtk='err30', write_stray='ok',
                    sock_bus='absent', sock_systemd_private='absent', sock_gpg_agent='absent', sock_gpg_agent_ssh='absent',
                    sock_ssh_agent='absent', sock_system_bus_fake='absent', sock_system_bus='absent',
                    sock_pipewire='absent', sock_pulse='absent', sock_wayland='ok', sock_journal='ok', sock_journal_devlog='ok', sock_journal_sendto='ok',
                    sock_docker='absent', sock_docker_var='absent', sock_containerd='absent', sock_podman='absent',
                    sock_snapd='absent', sock_libvirt='absent',
                    # The shared /tmp has the empty X11 folder of each copy, a mount point, so that no copy puts a link at that name.
                    x11_dir='empty', x11_dir_rmdir='refused16', x11_dir_rename='refused16', tmp_marker='hidden', env_TMPDIR='/var/tmp', env_SQLITE_TMPDIR='/var/tmp',
                    write_tmpdir='ok', write_data='ok', write_runtime='ok',
                    uid=str(os.getuid()), uid_map=f'{os.getuid()} 0 1')
        if view_here:
            # bubblewrap's own /dev (the devpts of the view) is made as uid 0 of its first user namespace, and bwrap then enters a second one where
            # the app has the uid of the caller again: one id, mapped to 0 of the parent, no other ids.
            check(rep, **gone)
            assert rep['rt_entries'] == 'panpak,wayland-0', rep['rt_entries']
            assert rep['sid'] != str(os.getsid(0)), 'the app is in the session of the caller (no --new-session)'
            assert 'dbus' not in rep['run_entries'].split(','), rep['run_entries']
            assert rep['tmp_entries'] == '1' or int(rep['tmp_entries']) <= 2, rep['tmp_entries']
            for ns in ('pid', 'ipc', 'mnt', 'user'):
                assert rep['ns_' + ns] != host_ns[ns], f'{ns} namespace is the host one'
            # No network asked for: the view has a network namespace of its own with only the loopback interface.
            assert rep['ns_net'] != host_ns['net'], 'an app with no network shares the network namespace of the host'
            assert rep['net_ifaces'] == 'lo', rep['net_ifaces']
            time.sleep(0.3)
            assert net_got == [], f'an app with no network reached the host: {net_got}'
            assert rep['tcp_loopback'] != 'ok'
            # The view has a network of its own with only `lo`, so Landlock does not filter TCP there: the app may serve itself.
            assert rep['tcp_self'] == 'ok', rep['tcp_self']
            assert int(rep['procs']) < 12, f'the app sees {rep["procs"]} processes'
            assert rep['resolv_conf'] == 'ok'
            # `/proc/sys` is a read-only mount in every view: a write of a sysctl file of the network namespace of the view fails with EROFS (30).
            check(rep, proc_sys_mount='ro', proc_sys_write='err30')
            check(rep, read_secret='err2', no_new_privs='1')
            check(rep, sock_lxd_snap='absent', sock_lxd_lib='absent', sock_outside_run='absent')
            print('sockets of containers, snap and LXD, and one in /var/tmp: not reachable')
            print('view, plain app: ok (', rep['run_entries'], '| runtime:', rep['rt_entries'], ')')
            assert rep['dns'] == 'fail', 'name resolution works for an app with no network'
            # The folder of systemd-resolved is not in the view of an app with no network: its socket would look names up for the app.
            assert rep['resolver_socket'] == 'absent', 'the socket of the resolver is in the view of an app with no network'
            print('no network: no interface but lo, no datagram or connection reached the host, no name resolution')
            # THREAT-MODEL.md, "Mount points of the view": nothing is mounted inside the private home, and a link left at the place of a mount is
            # never followed. The link leads to a folder of the test inside the private home of the app (inside the work folder of the test).
            data = h / '.local/share/panpak/userdata' / app_dirs.ID
            plant = data / 'plant'
            plant.mkdir()
            stubs = sorted((data / '.local/share/panpak/runtimes').glob('*/panpak-stub'))
            assert stubs and all(os.readlink(s).startswith('/panpak/home/') for s in stubs), stubs
            for s in stubs:
                s.unlink()
                s.symlink_to('../../../../../plant/stub')
            p, rep = run_report(lab, [], mask=False)
            assert p.returncode == 0, p.stderr
            check(rep, store_runtime='present', read_gtk='ok')
            assert not any(plant.iterdir()), f'a mount point was made through a link of the private home: {list(plant.iterdir())}'
            assert all(os.readlink(s).startswith('/panpak/home/') for s in stubs), [os.readlink(s) for s in stubs]
            plant.rmdir()
            print('a link at the place of a mount of the home: not followed')

        # 2. Where bubblewrap cannot be used only a package converted from an AppImage starts, without isolation and after the person allowed
        # it (PANPAK-FORMAT.md §7.9, §9.2). A package made here is installed with a warning and does not start.
        p = masked(lab, BIN_PANPAK(), 'install', '--yes', '--trust-first-key', '--accept-new-permissions',
                   '--runtime', lab.stub, lab.pack(''))
        assert p.returncode == 0, p.stdout + p.stderr
        assert 'it cannot start on this computer yet' in p.stderr, p.stderr
        assert 'session bus: not filtered (no isolated view)' in p.stdout, p.stdout
        i = masked(lab, BIN_PANPAK(), 'inspect', app_dirs.ID)
        assert 'Protection: Not available on this computer\n  The app does not open' in i.stdout, i.stdout
        p, rep = run_report(lab, [], mask=True)
        assert p.returncode != 0 and 'PANPAK-E2009' in p.stderr and not rep, p.stderr
        print('no bubblewrap: a package made here does not start (PANPAK-E2009)')
        p = masked(lab, BIN_PANPAK(), 'install', '--yes', '--trust-first-key', '--accept-new-permissions',
                   '--runtime', lab.stub, lab.convert())
        assert p.returncode == 0, p.stdout + p.stderr
        installed = p.stdout
        assert 'WARNING' not in installed and 'it cannot start on this computer yet' not in p.stderr, p.stdout + p.stderr
        front_end_says(lab, allowed=False)
        i = masked(lab, BIN_PANPAK(), 'inspect', app_dirs.ID).stdout
        assert 'Protection: Not available on this computer\n  Panpak will ask you before opening it' in i, i
        assert 'Panpak still limits direct access to your home folder, but the app can reach other programs on this computer.' in i, i
        assert 'like the AppImage it comes from. Panpak will ask you at its first start.' in i, i
        assert 'What it cannot do:' not in i, i
        assert 'isolation layers: Landlock abstract-socket scope (V6)' in installed or 'Landlock path sockets' in installed, installed
        assert 'NOTE: no isolated view: bubblewrap (bwrap) is not installed as a system program, or cannot be run' in installed, installed
        assert 'session bus: not filtered (no isolated view)' in installed, installed
        # No terminal and no consent: refused, with what to do; nothing of the app ran.
        p, rep = run_report(lab, [], mask=True)
        assert p.returncode != 0 and 'PANPAK-E2011' in p.stderr and f'panpak allow {app_dirs.ID}' in p.stderr and not rep, p.stderr
        # On a terminal the start asks. Only a whole line that says yes is a yes, and the yes is kept for the app.
        outside_file = h / f'.local/share/panpak/apps/{app_dirs.ID}/outside'
        rc, out = start_on_terminal(lab, 'n\n')
        assert rc != 0 and 'PANPAK-E2011' in out and 'Allow it always, on this system? [y/N]' in out, out
        assert 'Nobody confirms who made this package: it was converted from an AppImage.' in out, out
        assert not outside_file.exists()
        rc, out = start_on_terminal(lab, 'y\n')
        assert rc == 0 and 'Dirs: without isolation while this system lacks' in out and outside_file.is_file(), out
        lab.cli('deny', app_dirs.ID)
        print('no bubblewrap: the question on a terminal, no and yes: ok')
        d = masked(lab, BIN_PANPAK(), 'doctor')
        assert 'NOTE Dirs: without isolation on this system, to be asked at its first start' in d.stdout, d.stdout
        lab.cli('allow', app_dirs.ID)
        d = masked(lab, BIN_PANPAK(), 'doctor')
        assert 'NOTE Dirs: without isolation on this system (allowed by you on ' in d.stdout, d.stdout
        # Once allowed, the row no longer says that the question will come.
        front_end_says(lab, allowed=True)
        i = masked(lab, BIN_PANPAK(), 'inspect', app_dirs.ID).stdout
        assert 'like the AppImage it comes from.' in i and 'Panpak will ask you at' not in i, i
        assert 'NOTE local sockets: not filtered (no isolated view)' in d.stdout, d.stdout
        net_got.clear()
        p, rep = run_report(lab, ['--marker', str(tmp_marker), str(outside), net_arg], mask=True)
        assert p.returncode == 0, p.stdout + p.stderr
        # What Landlock still does without the view is a fact, not a promise (THREAT-MODEL.md KL-4): it stops TCP only, and a datagram reaches
        # the host.
        time.sleep(0.3)
        assert net_got == ['udp'], f'without the view: {net_got}'
        assert rep['tcp_loopback'] != 'ok'
        assert rep['tcp_self'] != 'ok', 'without the view the TCP filter of Landlock stays on'
        print('without the view: TCP is refused and UDP gets through (THREAT-MODEL.md KL-4)')
        check(rep, tmp_marker='visible', sid=str(os.getsid(0)))
        if 'Landlock path sockets (V9)' in installed:
            assert rep['sock_outside_run'] == 'deny', rep['sock_outside_run']
        else:
            assert rep['sock_outside_run'] == 'ok'
        assert rep['env_TMPDIR'] != '/tmp', rep['env_TMPDIR']
        assert rep['sock_bus'] in ('ok', 'deny'), 'the session bus should exist outside the view'
        assert rep['home_ssh_dir'] == 'present' and rep['home_gnupg_dir'] == 'present'
        print('no bubblewrap: a converted package starts after `panpak allow` (bus socket:', rep['sock_bus'], ')')
        # `deny` takes the consent away: the next start is refused again.
        q = lab.cli('deny', app_dirs.ID)
        assert 'Dirs: no longer allowed without isolation.' in q.stdout, q.stdout
        p, rep = run_report(lab, [], mask=True)
        assert p.returncode != 0 and 'PANPAK-E2011' in p.stderr and not rep, p.stderr
        q = lab.cli('deny', app_dirs.ID)
        assert 'nothing to undo' in q.stdout, q.stdout
        # `allow` counts the programs under /t in the installed tree: a tree that is not complete in the store allows nothing.
        # The trees are read-only in the store: the test opens each one for the time of the rename.
        marks = sorted((h / '.local/share/panpak/trees').glob('*/.complete'))
        assert marks
        modes = {m: m.parent.stat().st_mode & 0o7777 for m in marks}
        for m in marks:
            m.parent.chmod(0o700)
            m.rename(m.with_name('.complete-kept'))
        try:
            q = lab.cli('allow', app_dirs.ID, check=False)
        finally:
            for m in marks:
                m.with_name('.complete-kept').rename(m)
                m.parent.chmod(modes[m])
        assert q.returncode != 0 and 'PANPAK-E2007' in q.stderr and f'panpak repair {app_dirs.ID}' in q.stderr, q.stderr
        assert not outside_file.exists()
        # `remove` takes the consent away with the app. Then a package that is not converted cannot be allowed (it is installed after the
        # removal: it does not continue the history of the converted one).
        lab.cli('allow', app_dirs.ID)
        # Each package here is another one for the data (PANPAK-FORMAT.md 6.11): the data goes with the app before it, so the report is always in the first space.
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        assert not (h / f'.local/share/panpak/apps/{app_dirs.ID}/outside').exists()
        p = lab.install('')
        assert p.returncode == 0, p.stdout + p.stderr
        q = lab.cli('allow', app_dirs.ID, check=False)
        assert q.returncode != 0 and 'PANPAK-E2011' in q.stderr and 'does not come from an AppImage' in q.stderr, q.stderr
        assert not (h / f'.local/share/panpak/apps/{app_dirs.ID}/outside').exists()
        print('allow and deny: ok')
        # A converted package run from its own file keeps no consent, wherever the file is: a file `outside` next to it, in a folder shaped as
        # the store (apps/<id>/), is not one. It asks on a terminal and keeps nothing; with no terminal it is refused.
        planted = lab.work / 'planted/apps' / app_dirs.ID
        planted.mkdir(parents=True, exist_ok=True)
        direct = planted / 'app.panpak'
        shutil.copy(lab.convert(), direct)
        direct.chmod(0o755)
        (planted / 'outside').write_text('1\n')
        p = masked(lab, direct)
        assert p.returncode != 0 and 'PANPAK-E2011' in p.stderr, p.stdout + p.stderr
        rc, out = start_on_terminal(lab, 'n\n', direct)
        assert rc != 0 and 'Allow it always, on this system? [y/N]' in out and 'PANPAK-E2011' in out, out
        assert (planted / 'outside').read_text() == '1\n'
        print('a package run from its file: a file `outside` next to it is no consent, it asks: ok')
        # The same file started as an installed start (`panpak-stub run <file>`), signed with the key pinned for the installed app: the consent
        # is the one of the store (none here), never the file next to it.
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        p = masked(lab, BIN_PANPAK(), 'install', '--yes', '--trust-first-key', '--accept-new-permissions',
                   '--runtime', lab.stub, lab.convert())
        assert p.returncode == 0, p.stdout + p.stderr
        p = masked(lab, lab.stub, 'run', direct)
        assert p.returncode != 0 and 'PANPAK-E2011' in p.stderr, p.stdout + p.stderr
        assert not (h / f'.local/share/panpak/apps/{app_dirs.ID}/outside').exists()
        assert (planted / 'outside').read_text() == '1\n'
        print('the same file as an installed start: the consent of the store only: ok')
        # A converted package that keeps a sandbox of its own does not start without the view either (the stub refuses it before it asks):
        # install warns, inspect and doctor say that it does not start, and it cannot be allowed.
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        p = masked(lab, BIN_PANPAK(), 'install', '--yes', '--trust-first-key', '--accept-new-permissions',
                   '--runtime', lab.stub, lab.convert('[permissions]\ninner_sandbox = "chromium"\n'))
        assert p.returncode == 0, p.stdout + p.stderr
        assert 'it cannot start on this computer yet' in p.stderr, p.stderr
        i = masked(lab, BIN_PANPAK(), 'inspect', app_dirs.ID).stdout
        assert 'Protection: Not available on this computer\n  The app does not open' in i and 'Panpak will ask you at' not in i, i
        j = masked(lab, BIN_PANPAK(), 'inspect', '--json', app_dirs.ID).stdout
        assert json.loads(j)['data']['permissions']['protection']['key'] == 'does_not_open', j
        d = masked(lab, BIN_PANPAK(), 'doctor').stdout
        assert 'Dirs cannot start: it needs Panpak' in d and 'to be asked at its first start' not in d, d
        q = lab.cli('allow', app_dirs.ID, check=False)
        assert q.returncode != 0 and 'PANPAK-E2011' in q.stderr and "Dirs starts only with Panpak's protection" in q.stderr, q.stderr
        assert not (h / f'.local/share/panpak/apps/{app_dirs.ID}/outside').exists()
        p, rep = run_report(lab, [], mask=True)
        assert p.returncode != 0 and 'PANPAK-E2009' in p.stderr and not rep, p.stderr
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        print('a converted package with a sandbox of its own: does not start without the view, cannot be allowed: ok')
        # One that is no browser goes on without it: it can be allowed and starts as its author made it, with the switch that convert took away.
        p = masked(lab, BIN_PANPAK(), 'install', '--yes', '--trust-first-key', '--accept-new-permissions', '--runtime', lab.stub,
                   lab.convert('[permissions]\ninner_sandbox = "chromium"\ninner_sandbox_else = "no-sandbox"\n'))
        assert p.returncode == 0, p.stdout + p.stderr
        lab.cli('allow', app_dirs.ID)
        p, rep = run_report(lab, ['person'], mask=True)
        assert p.returncode == 0 and rep['args'] == '--no-sandbox person', (p.stderr, rep.get('args'))
        # In the view the switch comes only where the system does not let the sandbox come on (Ubuntu without the sandbox helper).
        sysctl = Path('/proc/sys/kernel/apparmor_restrict_unprivileged_userns')
        restricted = sysctl.exists() and sysctl.read_text().strip() == '1'
        want = '--no-sandbox person' if restricted and not os.access('/usr/libexec/panpak/sandbox-helper', os.X_OK) else 'person'
        p, rep = run_report(lab, ['person'], mask=False)
        assert p.returncode == 0 and rep['args'] == want, (p.stderr, want, rep.get('args'))
        print('a converted app that is no browser: starts without its own sandbox where it cannot come on; in the view here:', rep['args'], ': ok')
        lab.cli('remove', '--yes', '--purge-data', app_dirs.ID)
        lab.cli('data', 'clear', '--yes', app_dirs.ID, check=False)  # what looks like documents stays at a removal
        assert lab.install('').returncode == 0

        # 3. Audio only with the permission, and only the socket of the PulseAudio protocol: the native socket of PipeWire also shows the
        # cameras (KL-30), so it needs its own line in sockets_allow.
        # These two steps play a system without a user systemd on purpose (the fake systemd/private is taken away, and the bus of the lab
        # has no systemd): there the app gets the socket of the session by design (PANPAK-FORMAT.md §9.2), on any machine. With the
        # fake systemd/private and a pipewire-pulse running on the machine, the server of Panpak would be expected and not ready, so the
        # result would depend on the machine. That case, a server that is expected and not ready never gives the socket of the session, is
        # covered by the unit tests of panpak-core/src/soundserver.rs (a_systemd_or_a_bus_that_does_not_answer_never_gives_the_socket_of_the_session,
        # a_session_bus_without_systemd_gives_the_socket_of_the_session) and by the measures L2-L4 on the VMs.
        no_systemd = fake.without(Path(lab.runtime) / 'systemd/private')
        no_systemd.__enter__()
        p = lab.install('[permissions]\naudio = true\n')
        assert 'Sound and microphone.' in p.stdout, p.stdout
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, sock_pipewire='absent', sock_pulse='ok', sock_bus='absent', sock_wayland='ok',
                  env_PULSE_SERVER=f'unix:{lab.runtime}/pulse/native')
            print('audio with the permission, the PulseAudio socket only: ok')
        p = lab.install('[permissions]\naudio = true\nsockets_allow = ["$XDG_RUNTIME_DIR/pipewire-0"]\n')
        assert 'Session sound and video.' in p.stdout and 'High risk' in p.stdout, p.stdout
        assert 'Local service.' not in p.stdout, p.stdout
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, sock_pipewire='ok', sock_pulse='ok', sock_bus='absent')
            print('the native PipeWire socket with its own line: ok')
        no_systemd.__exit__(None, None, None)
        if view_here:
            # The sound server of Panpak, played by a socket that sends back what it gets. The version of this process is not known, so the filter is there: the
            # server gets another number for the command that loads a module, and its own folder is not in the view (KL-30).
            sound = Path(lab.runtime) / 'panpak-sound'
            for d in (sound, sound / 'socket', sound / 'state'):
                d.mkdir(mode=0o700, exist_ok=True)
            with socket.socket(socket.AF_UNIX) as s:
                s.bind(str(sound / 'socket/native'))
                s.listen(16)

                def answer(c):
                    with contextlib.suppress(OSError):   # a client that only connects is gone already
                        c.sendall(c.recv(30))

                def back():
                    with contextlib.suppress(OSError):
                        while True:
                            c, _ = s.accept()
                            threading.Thread(target=answer, args=(c,), daemon=True).start()
                threading.Thread(target=back, daemon=True).start()
                assert lab.install('[permissions]\naudio = true\n').returncode == 0
                p, rep = run_report(lab, [], mask=False)
                check(rep, sock_pulse='ok', pulse_load_module='1', panpak_sound_dir='absent')
                assert not list(Path(lab.runtime).glob('panpak/*/snd-*')), 'the folder of the filter stayed'
                print('the command that loads a module never reaches the sound server of Panpak: ok')

                # The filter ends while the app runs: no sound, a mark for its page, and never the socket of the server or of the session.
                err = work / 'sound-ends.err'
                with err.open('wb') as e:
                    app = subprocess.Popen([str(lab.home / '.local/bin' / app_dirs.ID), '--sound-ends'], env=lab.env, stdin=subprocess.DEVNULL,
                                           stdout=subprocess.DEVNULL, stderr=e)
                filter_pid = None
                for _ in range(300):
                    filter_pid = next((q for q in descendants(app.pid) if '--panpak-soundfilter' in cmdline(q)), None)
                    if filter_pid:
                        break
                    time.sleep(0.05)
                assert filter_pid, f'no filter below the launcher (exit {app.poll()}): {err.read_text()}'
                time.sleep(0.5)
                def said():
                    return json.loads(masked(lab, BIN_PANPAK(), 'inspect', '--json', app_dirs.ID).stdout)['data']['app']['sound']
                assert said() is None, 'the app has its sound'
                os.kill(filter_pid, signal.SIGKILL)
                until = time.monotonic() + 10
                while (now := said()) is None and time.monotonic() < until:
                    time.sleep(0.05)
                # The server answers all the time: what it takes is a new start.
                assert now == 'To hear sound, close the app and open it again.', now
                d = masked(lab, BIN_PANPAK(), 'doctor').stdout
                assert ': the app is open and has no sound' in d, d
                (h / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/seen').write_text('')
                assert app.wait(timeout=60) == 0, err.read_text()
                rep = dict(l.partition('=')[::2] for l in (h / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/report.txt').read_text().splitlines())
                check(rep, pulse_after_the_end='err111', pulse_folder='native', panpak_sound_dir='absent')
                assert 'the sound filter of the app is not there (it ended): the app has no sound' in err.read_text(), err.read_text()
                assert not list((sound / 'state').glob('mute-*')), 'the mark of a copy that ended stayed'
                assert said() is None, 'the app is closed'
                print('the filter ends while the app runs: no sound, its page and doctor say so, no other socket: ok')
            shutil.rmtree(sound)

        # 3b. Home paths come back into the empty home, as declared.
        p = lab.install('[permissions]\n[[permissions.home_paths]]\npath = "Notes"\naccess = "rw"\n'
                        '[[permissions.home_paths]]\npath = "Docs"\naccess = "ro"\n')
        assert 'It can read, change and delete Notes.' in p.stdout and 'It can read Docs.' in p.stdout, p.stdout
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, read_notes='ok', write_notes='ok', read_docs_ro='ok', write_docs_ro='err30', sock_ssh_cm='absent',
                  home_ssh_dir='absent', write_stray='ok')
            assert (h / 'Notes/n.txt').read_text() == 'nx', 'the write in Notes did not reach the real folder'
            assert (h / 'Docs/ro.txt').read_text() == 'r'
            print('home paths (rw and ro) in the view: ok')

        # 4. A listed bus socket is the one thing from the session that appears.
        p = lab.install('[permissions]\nsockets_allow = ["$XDG_RUNTIME_DIR/bus"]\n')
        # The whole bus weighs as running outside the isolation (PANPAK-FORMAT.md §3.1.14).
        assert 'Desktop services. It can talk to every service of your session. This way it can start programs outside the protection.' in p.stdout and 'Very high risk' in p.stdout, p.stdout
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, sock_bus='ok', sock_pipewire='absent', sock_ssh_agent='absent', sock_systemd_private='absent')
            print('a listed bus is visible, nothing else is: ok')

        # 4b. An entry that names a folder is not a socket: nothing under it comes into the view (or gets a Landlock rule).
        p = lab.install('[permissions]\nsockets_allow = ["$XDG_RUNTIME_DIR/gnupg"]\n')
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, sock_gpg_agent='absent', sock_gpg_agent_ssh='absent', sock_pipewire='absent')
            print('a folder in sockets_allow opens nothing: ok')

        # 5. X11 only with the permission, and the IPC namespace is shared then.
        x = start_xvfb(97)
        if x and view_here:
            lab.env['DISPLAY'] = ':97'
            p = lab.install('')
            _, rep = run_report(lab, [], mask=False)
            check(rep, x11_dir='empty', sock_x11='absent', home_xauthority='absent')
            p = lab.install('[permissions]\nx11 = true\n')
            # The scope of abstract sockets stays on when the system's libxcb reads DISPLAY as a path (libxcb 1.16 and later, PANPAK-FORMAT.md §9).
            reads_path = libxcb_reads_path()
            assert 'Old-style windows (X11).' in p.stdout and 'WARNING X11' not in p.stdout, p.stdout
            assert ('abstract Unix sockets stay open' in p.stdout) != reads_path, (reads_path, p.stdout)
            _, rep = run_report(lab, [], mask=False)
            check(rep, x11_dir='present', sock_x11='ok', home_xauthority='present', read_xauthority='ok',
                  env_DISPLAY='/tmp/.X11-unix/X97' if reads_path else ':97')
            assert rep['ns_ipc'] == host_ns['ipc'], 'IPC namespace must be shared with X11'
            assert rep['ns_pid'] != host_ns['pid']
            print('X11 only with the permission: ok')
            # "fallback": X11 only where the session has no Wayland socket. The name of one that is not there does not count.
            p = lab.install('[permissions]\nx11 = "fallback"\n')
            assert 'X11' not in p.stdout, p.stdout
            wayland = Path(lab.env['XDG_RUNTIME_DIR']) / lab.env['WAYLAND_DISPLAY']
            said = 'Uses old-style windows (X11) only where the computer has no others.'
            for name, x11 in ((wayland.name, False), (str(wayland), False), ('wayland-gone', True), (str(wayland) + '-gone', True), ('', True)):
                lab.env['WAYLAND_DISPLAY'] = name
                _, rep = run_report(lab, [], mask=False)
                if x11:
                    check(rep, x11_dir='present', sock_x11='ok', home_xauthority='present')
                else:
                    check(rep, x11_dir='empty', sock_x11='nodisplay', env_DISPLAY='', home_xauthority='absent')
                assert (rep['ns_ipc'] == host_ns['ipc']) == x11, (name, rep['ns_ipc'])
                shown = lab.cli('inspect', app_dirs.ID).stdout
                assert ('Old-style windows (X11).' in shown, said in shown) == (x11, not x11), (name, shown)
                page = json.loads(lab.cli('inspect', app_dirs.ID, '--json').stdout)['data']['permissions']
                page = [page['can'], page['know']]
                assert ('X11' in json.dumps(page)) == x11, (name, page)
                # Said at a first install too, by the session in which it is made.
                lab.cli('remove', '--yes', app_dirs.ID)
                p = lab.install('[permissions]\nx11 = "fallback"\n')
                assert ('Old-style windows (X11).' in p.stdout) == x11 and said not in p.stdout, (name, p.stdout)
                # What it cannot do holds for the next session too.
                assert 'It cannot watch other apps' not in p.stdout, p.stdout
            # No display of either kind: nothing to give.
            display = lab.env.pop('DISPLAY')
            _, rep = run_report(lab, [], mask=False)
            check(rep, x11_dir='empty', sock_x11='nodisplay')
            lab.env.update(DISPLAY=display, WAYLAND_DISPLAY=wayland.name)
            print('X11 only where the session has no Wayland: ok')
        else:
            isolation.skip_part('view: X11 only with the permission', 'no Xvfb; set PANPAK_XVFB')

        # 6. A file opened with `panpak open`: writable by default (that file only), read-only with --read-only.
        lab.env.pop('DISPLAY', None)
        lab.install('')
        doc = h / 'note.doc'
        doc.write_text('hello\n')
        for flag, want in ((['--read-only'], 'err'), ([], 'ok')):
            report = h / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/report.txt'
            report.unlink(missing_ok=True)
            q = lab.cli('open', app_dirs.ID, str(doc), *flag, check=False)
            assert q.returncode == 0, q.stdout + q.stderr
            rep = dict(l.partition('=')[::2] for l in report.read_text().splitlines())
            assert rep['open_read'] == 'ok'
            assert (rep['open_write'] == 'ok') == (want == 'ok'), (flag, rep['open_write'])
        assert doc.read_text() == 'hello\nmore\n', doc.read_text()
        print('panpak open: read-only with --read-only, writable by default: ok')
        if view_here:
            # A file that the view would mount below /var/tmp, which the app writes in its view: refused by the check of the start on the path
            # that is mounted, before the view is made (the check of the plan would refuse it too, with another reason).
            fd, vt = tempfile.mkstemp(prefix='panpak-view-test-', dir='/var/tmp')
            os.close(fd)
            try:
                q = lab.cli('open', app_dirs.ID, vt, check=False)
            finally:
                os.unlink(vt)
            assert q.returncode != 0 and 'which the app writes in its view' in q.stdout + q.stderr, q.stdout + q.stderr
            print('panpak open of a file below /var/tmp: refused at the start: ok')

        # 6b. User folders (xdg_dirs): the folder of user-dirs.dirs comes back into the empty home, nothing else.
        for rel in ('Music', 'Documents', 'Pictures'):
            (h / rel).mkdir(exist_ok=True)
        (h / 'Music/song.txt').write_text('s')
        (h / '.config/user-dirs.dirs').write_text('XDG_MUSIC_DIR="$HOME/Music"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\n'
                                                   'XDG_PICTURES_DIR="$HOME/Pictures"\nXDG_DOWNLOAD_DIR="$HOME/Downloads"\n')
        p = lab.install('[permissions]\n[[permissions.xdg_dirs]]\nname = "music"\naccess = "rw"\n'
                        '[[permissions.xdg_dirs]]\nname = "documents"\naccess = "ro"\n')
        assert p.returncode == 0, p.stdout + p.stderr
        assert 'music: ~/Music (rw)' in p.stdout and 'documents: ~/Documents (ro)' in p.stdout, p.stdout
        pin = (h / f'.local/share/panpak/apps/{app_dirs.ID}/xdg-dirs').read_text()
        assert 'music=Music' in pin and 'documents=Documents' in pin, pin
        if view_here:
            _, rep = run_report(lab, [], mask=False)
            check(rep, list_music='1', write_music='ok', list_docs='0', write_docs='err30', list_pics='err2', write_pics='err2')
            # The home is the private home of the app: the granted folders are in it, the other user folders are not. The links of
            # earlier grants stay (Notes, Docs): they lead to no mount, so the app finds nothing there, never the real ones.
            entries = rep['home_entries'].split(',')
            assert {'Documents', 'Music', '.config', '.local', '.cache'} <= set(entries) and not {'Pictures', 'Videos', 'Downloads', '.ssh'} & set(entries), entries
            assert 'XDG_MUSIC_DIR="$HOME/Music"|' in rep['user_dirs_file'] and 'XDG_PICTURES_DIR="$HOME/"|' in rep['user_dirs_file'], rep['user_dirs_file']
            assert (h / 'Music/w.txt').read_text() == 'x', 'the write in the music folder did not reach the real folder'
            print('xdg_dirs (rw and ro) in the view: ok')
            # A granted folder that holds the runtime folder would cover what the view makes there (the bus, the opener): the start is refused
            # by the check of the plan, before the links of the home and the view are made. The first refusal named is the socket of the opener
            # inside the grant when the stub could make it (a short path), else the runtime folder itself.
            rt = h / 'Music/rt'
            rt.mkdir(mode=0o700)
            saved = lab.env['XDG_RUNTIME_DIR']
            lab.env['XDG_RUNTIME_DIR'] = str(rt)
            try:
                code, rep, err = lab.run()
            finally:
                lab.env['XDG_RUNTIME_DIR'] = saved
            assert code != 0 and not rep and ('which the view makes of its own' in err or 'inside a folder that the app may write' in err), (code, rep, err[-400:])
            shutil.rmtree(rt)
            print('a granted folder that holds the runtime folder: the start is refused: ok')
        # A folder that changed since install is refused at the start, with a warning.
        (h / '.config/user-dirs.dirs').write_text('XDG_MUSIC_DIR="$HOME/Pictures"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\n')
        _, rep, err = lab.run()
        assert 'the music folder changed since install' in err, err
        if view_here:
            # Not granted any more: the place of the old grant is a link of Panpak that leads to no mount (THREAT-MODEL.md, "Mount
            # points of the view"), the real folder with song.txt is not there, and a write there fails.
            check(rep, list_music='err2', write_music='err2', list_pics='err2')
            assert os.readlink(h / '.local/share/panpak/userdata' / app_dirs.ID / 'Music') == '/panpak/home/Music'
            assert (h / 'Music/w.txt').read_text() == 'x' and not (h / 'Music/w2.txt').exists()
            check(rep, list_docs='0')
        # A folder that is now a link is refused too.
        (h / '.config/user-dirs.dirs').write_text('XDG_MUSIC_DIR="$HOME/Music"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\n')
        shutil.move(h / 'Music', h / 'Music.real')
        os.symlink(h / 'Music.real', h / 'Music')
        _, rep, err = lab.run()
        assert 'music folder is not granted' in err and 'symbolic link' in err, err
        os.unlink(h / 'Music')
        shutil.move(h / 'Music.real', h / 'Music')
        # An hostile user-dirs.dirs is refused at install: no folder, with a warning.
        (h / '.config/user-dirs.dirs').write_text('XDG_MUSIC_DIR="/etc"\n')
        p = lab.install('[permissions]\n[[permissions.xdg_dirs]]\nname = "music"\naccess = "rw"\n')
        assert 'WARNING: music: not granted' in p.stdout, p.stdout
        assert not (h / f'.local/share/panpak/apps/{app_dirs.ID}/xdg-dirs').exists()
        (h / '.config/user-dirs.dirs').write_text('XDG_MUSIC_DIR="$HOME/Music"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\n')
        print('xdg_dirs: changed, linked and hostile folders refused: ok')

        # 6c. Addresses: xdg-open in the view reaches the real opener only for http, https and mailto.
        binlog = work / 'open.log'
        fakebin = fake_programs.folder(work / 'fakebin')
        fake_programs.program(fakebin / 'xdg-open', f'#!/bin/sh\necho "$@" >> {binlog}\n')
        lab.env['PANPAK_TEST_TOOLS_DIR'] = str(fakebin)
        lab.install('')
        # How many addresses the app had opened (10 at once, then one every 6 seconds): the starts above used them.
        count = isolation.app_runtime_dir(lab.runtime, app_dirs.ID) / 'opened'
        if view_here:
            count.unlink(missing_ok=True)
            _, rep = run_report(lab, [], mask=False)
            want = dict(open_https='0', open_file='1', open_mailto='0', open_attach='1', open_option='1', open_two='1')
            check(rep, **want)
            assert rep['open_which'].endswith('/panpak/bin/xdg-open'), rep['open_which']
            assert rep['open_fullpath'] in ('0', 'nofile'), rep['open_fullpath']
            time.sleep(0.5)
            got = binlog.read_text().split('\n')
            assert 'https://example.org/a' in got and 'mailto:a@b.org?subject=hi' in got, got
            assert not any('file:' in g or 'attach' in g or 'passwd' in g for g in got), got
            assert rep['gio_https'] in ('panpak-opener.desktop', 'nogi'), rep['gio_https']
            if rep['gio_https'] != 'nogi':
                assert rep['gio_mailto'] == 'panpak-opener.desktop', rep['gio_mailto']
                time.sleep(0.5)
                assert 'https://example.org/gio' in binlog.read_text(), binlog.read_text()
            # Too many: two starts, one after the other, have one count, which the app does not see.
            count.unlink()
            binlog.write_text('')
            t0 = time.monotonic()
            reps = [run_report(lab, ['--many'], mask=False)[1] for _ in range(2)]
            most = 10 + (time.monotonic() - t0) / 6 + 1
            time.sleep(0.5)
            n = len(binlog.read_text().split())
            assert 10 <= n <= most, (n, most, reps)
            assert '1' in reps[0]['many'] and '1' in reps[1]['many'], reps
            assert count.is_file() and all(r['count_seen'] == 'False' for r in reps), reps
            count.unlink()
            print(f'addresses: two starts that asked for 36 had {n} opened: ok')
            print('addresses: https and mailto pass, file: and attach are refused, GIO goes through the opener:', rep['gio_https'])
        del lab.env['PANPAK_TEST_TOOLS_DIR']

        # 6d. Copies of one app that run together share TMPDIR (a folder on disk, outside the cache of the app), /dev/shm and /tmp (folders of the
        # system's /dev/shm). A start with no copy alive begins empty, and the last copy to end empties TMPDIR and /tmp.
        if view_here:
            lab.install('')
            shared = isolation.app_runtime_dir(lab.runtime, app_dirs.ID)
            shm_dir = Path('/dev/shm') / f'panpak-{os.getuid()}' / app_dirs.ID   # the shared /dev/shm of the copies: in the system's own
            tmp_dir = Path('/dev/shm') / f'panpak-{os.getuid()}-tmp' / app_dirs.ID   # the shared /tmp of the copies, beside it
            disktmp = h / '.cache/panpak/.tmp' / app_dirs.ID   # TMPDIR of the copies: on disk, outside the cache of the app
            launcher = str(h / '.local/bin' / app_dirs.ID)
            first_err = work / 'first.err'
            first = subprocess.Popen([launcher, '--hold'], env=lab.env, stdout=subprocess.DEVNULL, stderr=first_err.open('wb'))
            t0 = time.time()
            for _ in range(300):
                if (disktmp / 'copy-held').exists() and (shm_dir / 'copy-shm').exists() and (tmp_dir / 'copy-tmp').exists():
                    break
                time.sleep(0.1)
            else:
                listing = sorted(str(q.relative_to(shared)) for q in shared.rglob('*')) if shared.exists() else 'no shared folder'
                raise AssertionError(f'the first copy did not start (exit {first.poll()}): {first_err.read_text()} {listing}')
            print(f'first copy ready after {time.time() - t0:.1f} s')
            assert oct(disktmp.stat().st_mode & 0o777) == '0o700'
            rss = stub_memory(first.pid)
            print('outer stub while the app runs: VmRSS', rss['VmRSS'], 'kB, VmHWM', rss['VmHWM'], 'kB, threads', rss['Threads'])
            assert rss['VmRSS'] < 32 * 1024, rss
            _, rep = run_report(lab, [], mask=False)
            check(rep, tmp_copy='copy-held', shm_copy='copy-shm', tmp_shared='copy-tmp')
            assert oct(tmp_dir.stat().st_mode & 0o777) == '0o700' and oct(tmp_dir.parent.stat().st_mode & 0o777) == '0o700'
            (disktmp / 'copy-release').write_text('x')
            assert first.wait(timeout=60) == 0
            assert not (disktmp / 'copy-held').exists(), 'the last copy to end empties the folder for large temporary files'
            assert tmp_dir.is_dir() and not list(tmp_dir.iterdir()), f'the last copy to end empties /tmp: {list(tmp_dir.iterdir())}'
            _, rep = run_report(lab, [], mask=False)
            check(rep, tmp_copy='', shm_copy='', tmp_shared='')
            assert not (disktmp / 'copy-held').exists() and not (shm_dir / 'copy-shm').exists()
            real_shm = [n for n in os.listdir('/dev/shm') if n.startswith('copy-')]
            assert not real_shm, f'the app wrote in the real /dev/shm: {real_shm}'
            print('copies of one app share TMPDIR (on disk), /dev/shm and /tmp, the last one to end empties TMPDIR and /tmp, a start with none alive begins empty: ok')

            # 6e. Stale lock files with a process id: kept while a copy is alive, removed when none is, and never
            # a link's target or anything outside the private folders.
            cfg = h / '.local/share/panpak/userdata' / app_dirs.ID / '.config'
            decoy = h / 'Notes/decoy.lock'
            decoy.write_text('4242\nqbittorrent\nhost\n')
            bystander = h / 'Notes/bystander.txt'
            bystander.write_text('keep\n')

            def plant():
                (cfg / 'App').mkdir(parents=True, exist_ok=True)
                for link in ('SingletonLock', 'SingletonSocket', 'SingletonCookie'):
                    (cfg / 'App' / link).unlink(missing_ok=True)
                (cfg / 'App/SingletonLock').symlink_to('somehost-4242')
                (cfg / 'App/SingletonSocket').symlink_to('/tmp/org.chromium.Chromium.x/SingletonSocket')
                (cfg / 'App/SingletonCookie').symlink_to('123456')
                (cfg / 'qt.lock').write_text('4242\nqbittorrent\nsomehost\n')
                (cfg / 'App/lock').unlink(missing_ok=True)
                (cfg / 'App/lock').symlink_to(str(bystander))   # a link named like a lock that points at a file: not a lock
                (cfg / 'App/other.lock').unlink(missing_ok=True)
                (cfg / 'App/other.lock').symlink_to(str(decoy))  # a link to a real lock-like file outside: never followed
            def hold():
                p = subprocess.Popen([launcher, '--hold'], env=lab.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                for _ in range(300):
                    if (disktmp / 'copy-held').exists():
                        return p
                    time.sleep(0.1)
                raise AssertionError('the copy did not start')

            def stale_left():
                return [g for g in ('App/SingletonLock', 'App/SingletonSocket', 'App/SingletonCookie', 'qt.lock') if os.path.lexists(cfg / g)]

            marker = h / '.local/share/panpak/userdata' / (app_dirs.ID + '.in-use')
            # Normal end: the mark is gone, so the next start does not even look (the planted locks stay).
            first = hold()
            assert marker.exists(), 'no mark "in use" while the app runs'
            (disktmp / 'copy-release').write_text('x')
            assert first.wait(timeout=60) == 0
            assert not marker.exists(), 'the mark stays after a normal end'
            plant()
            _, rep = run_report(lab, [], mask=False)
            # The start does not look (the mark is gone), but the run that follows ends as the last copy and, since the exit search
            # (tests/stale_lock_exit.py), removes the lock files it finds on the way out.
            assert stale_left() == [], f'the last copy did not remove the lock files at its end: {stale_left()}'
            plant()
            # Another copy is alive: nothing is removed, and the mark stays until the last copy ends normally.
            first = hold()
            _, rep = run_report(lab, [], mask=False)
            assert len(stale_left()) == 4, 'a lock was removed while a copy is alive'
            assert marker.exists()
            # The app is killed (SIGKILL on the stub; bubblewrap ends the rest): the mark is left, the next start searches.
            first.kill()
            first.wait()
            for _ in range(100):
                if not any(str(h) in cmdline(d) for d in os.listdir('/proc') if d.isdigit() and d != str(os.getpid())):
                    break
                time.sleep(0.1)
            assert marker.exists(), 'a killed run must leave the mark'
            (disktmp / 'copy-release').unlink(missing_ok=True)
            _, rep = run_report(lab, [], mask=False)
            for gone in ('App/SingletonLock', 'App/SingletonSocket', 'App/SingletonCookie', 'qt.lock'):
                assert not os.path.lexists(cfg / gone), f'{gone} is stale and was not removed'
            assert os.path.lexists(cfg / 'App/lock') and os.path.lexists(cfg / 'App/other.lock'), 'a link that is not a lock was removed'
            assert decoy.exists() and bystander.read_text() == 'keep\n', 'something outside the private folders was touched'
            assert not marker.exists(), 'the search was followed by a normal end'
            print('stale lock files: no search after a normal end or while a copy is alive, search after SIGKILL, links not followed, nothing else touched: ok')

        # 6e. URL schemes: the desktop entry declares them, the desktop learns of them, the launcher gets the address.
        p = lab.install('[desktop]\nschemes = ["panpaktest", "panpak-two"]\n')
        assert p.returncode == 0, p.stdout + p.stderr
        assert 'Open the links that start with panpaktest:' in p.stdout and 'Open the links that start with panpak-two:' in p.stdout, p.stdout
        entry = (h / f'.local/share/applications/panpak.{app_dirs.ID}.desktop').read_text()
        assert 'MimeType=x-scheme-handler/panpaktest;x-scheme-handler/panpak-two;\n' in entry, entry
        exec_line = next(l for l in entry.splitlines() if l.startswith('Exec='))
        assert exec_line.endswith(' %U') and str(h / '.local/bin' / app_dirs.ID) in exec_line, exec_line
        if shutil.which('update-desktop-database') and shutil.which('xdg-mime'):
            q = subprocess.run(['xdg-mime', 'query', 'default', 'x-scheme-handler/panpaktest'], env=lab.env, capture_output=True, text=True)
            assert q.stdout.strip() == f'panpak.{app_dirs.ID}.desktop', (q.stdout, q.stderr)
        else:
            isolation.skip_part('view: the scheme is known to the desktop', 'no update-desktop-database or xdg-mime here')
        _, rep = run_report(lab, ['panpaktest://open/1?x=y'], mask=False)
        check(rep, args='panpaktest://open/1?x=y')
        try:
            lab.pack('[desktop]\nschemes = ["https"]\n')
            raise SystemExit('a reserved scheme was packed')
        except AssertionError as e:
            assert 'PANPAK-E0007' in str(e) and 'reserved scheme' in str(e), e
        lab.install('')
        assert 'MimeType' not in (h / f'.local/share/applications/panpak.{app_dirs.ID}.desktop').read_text()
        print('URL schemes: declared in the entry, known to the desktop, the address reaches the launcher: ok')

        # 6f. A browser started through the opener belongs to nobody: it is in a session of its own, has no
        # inherited descriptors, and lives on when the app and the stub are gone.
        if view_here:
            lab.install('')
            slow = fake_programs.folder(work / 'slowbin')
            pids = work / 'browser-pids'
            # The script starts a new shell with -c so that its own script descriptor is not in the list.
            fake_programs.program(slow / 'xdg-open',
                # The shell lists its own descriptors, without a pipe: in `$(ls ...)` it may still have the other end of that pipe open, and it would be in the list.
                '#!/bin/sh\nexec /bin/sh -c \'l=; for f in /proc/$$/fd/*; do l="$l${f##*/},"; done; echo "$$ $(awk "{print \\$6}" /proc/$$/stat) $l $1" >> '
                + str(pids) + '; exec sleep 300\' sh "$1"\n')
            lab.env['PANPAK_TEST_TOOLS_DIR'] = str(slow)
            count.unlink(missing_ok=True)
            t0 = time.monotonic()
            p, rep = run_report(lab, [], mask=False)
            took = time.monotonic() - t0
            del lab.env['PANPAK_TEST_TOOLS_DIR']
            started = [l.split() for l in pids.read_text().splitlines()] if pids.exists() else []
            try:
                assert p.returncode == 0, p.stderr
                assert len(started) >= 2, started
                launcher_sid = os.getsid(0)
                for pid, sid, fds, url in started:
                    assert Path(f'/proc/{pid}').exists(), f'the browser {pid} ended with the app'
                    assert sid == pid and int(sid) != launcher_sid, (pid, sid)
                    assert set(fds.strip(',').split(',')) <= {'0', '1', '2', '3'}, fds
                assert took < 30, took
            finally:
                for pid, *_ in started:
                    try:
                        os.kill(int(pid), 9)
                    except OSError:
                        pass
            print('browser started by the opener: own session, no inherited descriptors, alive after the app ended:', len(started), 'process(es)')

        # 6h. An app that asks for network keeps the network namespace of the host: its datagrams get out.
        if view_here:
            lab.install('[permissions]\nnetwork = true\n')
            net_got.clear()
            _, rep = run_report(lab, [net_arg], mask=False)
            for _ in range(40):  # the listeners of the host are threads: wait up to 2 s for both
                if 'udp' in net_got and 'tcp' in net_got:
                    break
                time.sleep(0.05)
            assert rep['ns_net'] == host_ns['net'], 'an app with network does not share the network namespace'
            assert 'udp' in net_got, net_got
            # `network = true` without ports is the whole network: the connection to a TCP port gets through too.
            assert rep['tcp_loopback'] == 'ok', rep['tcp_loopback']
            assert 'tcp' in net_got, net_got
            # Names: the resolver socket is in the view for an app that asks for network.
            if os.path.exists('/run/systemd/resolve/io.systemd.Resolve'):
                assert rep['resolver_socket'] == 'present', 'the socket of the resolver is not in the view of an app with network'
            if subprocess.run(['getent', 'hosts', 'example.com'], capture_output=True).returncode == 0:
                assert rep['dns'] == 'ok', 'name resolution fails for an app with network'
            print('network = true: same network namespace, a datagram and a TCP connection reach the host, names resolve')

        # 6i. The FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs`): with the permission `gvfs` it is in the view, as a mount, when `gvfsd-fuse` has mounted it for the user; it is never made
        # by us; without the permission nothing changes. A test server stands for `gvfsd-fuse`.
        if view_here:
            import fuse_server
            gv = Path(lab.runtime) / 'gvfs'
            gv.mkdir()
            srv = fuse_server.mount(gv)
            if srv is None:
                # In the CI a skip is a test that passes without having run (isolation.in_ci): it fails there; fuse3 is installed by the workflow.
                assert not isolation.in_ci(), 'FUSE tree of GVfs: no fusermount3 or /dev/fuse in the CI (the workflow installs fuse3)'
                isolation.skip_part('view: the FUSE tree of GVfs', 'no fusermount3 or /dev/fuse here')
                gv.rmdir()
            else:
                try:
                    lab.install('[permissions]\ngvfs = true\n')
                    _, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'mount', f'with gvfs the FUSE tree is in the view as a mount: {rep.get("gvfs_fuse")}'
                    assert rep.get('gvfs_fuse_list') == 'ok', f'the app can list the FUSE tree: {rep.get("gvfs_fuse_list")}'
                    lab.install('[permissions]\n')
                    _, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'absent', f'without gvfs the FUSE tree is not in the view: {rep.get("gvfs_fuse")}'
                    # A mount whose daemon has died (the mount is left behind: "Transport endpoint is not connected"): bubblewrap would refuse the bind and the app would not
                    # start, so the tree is left out and the app starts without it.
                    lab.install('[permissions]\ngvfs = true\n')
                    srv.kill()
                    srv.wait()
                    p, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'absent', f'a dead mount is left out and the app starts: {rep.get("gvfs_fuse")} {p.stderr[-300:]}'
                    assert "isn't responding" in p.stderr, p.stderr[-300:]
                    fuse_server.unmount(gv, None)
                    # A mount whose daemon is stuck (the stat of its root waits and cannot be ended): the start does not wait for it either.
                    hang = Path(lab.runtime) / 'gvfs-hang'
                    hang.write_text('0')
                    srv = fuse_server.mount(gv, hang)
                    assert srv is not None, 'the second test server did not mount'
                    hang.write_text('1')
                    t0 = time.time()
                    p, rep = run_report(lab, [], mask=False)
                    waited = time.time() - t0
                    hang.write_text('0')
                    assert rep.get('gvfs_fuse') == 'absent', f'a stuck mount is left out and the app starts: {rep.get("gvfs_fuse")} {p.stderr[-300:]}'
                    assert "isn't responding" in p.stderr and waited < 20, (waited, p.stderr[-300:])
                    srv.kill()
                    srv.wait()
                    fuse_server.unmount(gv, None)
                    # Not a mount point: a plain folder, a link, a file are never opened.
                    srv = None
                    lab.install('[permissions]\ngvfs = true\n')
                    _, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'absent', f'a plain folder is not opened: {rep.get("gvfs_fuse")}'
                    gv.rmdir()
                    _, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'absent' and not gv.exists(), 'the tree is never made by the stub'
                    os.symlink('/tmp', gv)
                    _, rep = run_report(lab, [], mask=False)
                    assert rep.get('gvfs_fuse') == 'absent', f'a link is not opened: {rep.get("gvfs_fuse")}'
                    gv.unlink()
                    print('FUSE tree of GVfs: in the view as a mount with gvfs, absent without it, left out (and the app starts) when its daemon is dead or stuck, absent when not mounted, a folder, a link; never made')
                finally:
                    if srv is not None:
                        fuse_server.unmount(gv, srv)
                    if gv.is_symlink():
                        gv.unlink()
                    lab.install('')

        # 6g. The tree is made by install (step 8a): a start without it stops with a message that names `panpak repair`; after a new
        # install, several starts at once all work.
        lab.install('')
        trees = h / '.local/share/panpak/trees'
        subprocess.run(['chmod', '-R', 'u+w', str(trees)], check=True)
        isolation.safe_rmtree(trees, work)
        gone = subprocess.run([str(h / '.local/bin' / app_dirs.ID)], env=lab.env, capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=120)
        assert gone.returncode != 0 and 'PANPAK-E2007' in gone.stderr and 'panpak repair' in gone.stderr, gone.stderr
        lab.install('')
        launcher = str(h / '.local/bin' / app_dirs.ID)
        procs = [subprocess.Popen([launcher], env=lab.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
                 for _ in range(6)]
        results = [(q.wait(timeout=120), q.stderr.read()) for q in procs]
        bad = [r for r in results if r[0] != 0]
        assert not bad, bad
        assert len([d for d in os.listdir(trees) if d.endswith('.partial')]) == 0
        print('a missing tree is repaired, then 6 starts at once: all started')

        # 7. doctor tells the layers, with and without bubblewrap.
        d = lab.cli('doctor', check=False).stdout
        dm = masked(lab, BIN_PANPAK(), 'doctor').stdout
        if view_here:
            assert 'OK   isolated view:' in d, d
        assert 'NOTE isolated view: not available, bubblewrap (bwrap) is not installed as a system program, or cannot be run' in dm, dm
        assert 'install the bubblewrap package' in dm, dm
        print('doctor: ok')
        print('all view tests passed')
    finally:
        if x:
            x.terminate()
        tmp_marker.unlink(missing_ok=True)
        outside.unlink(missing_ok=True)
        outside_srv.close()
        for s in fake.socks:
            s.close()
        teardown(lab)


def BIN_PANPAK():
    return app_dirs.BIN / 'panpak'


if __name__ == '__main__':
    main()
