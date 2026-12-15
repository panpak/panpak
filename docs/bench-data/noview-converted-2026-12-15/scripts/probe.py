#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Probe for docs/bench-data/noview-converted-2026-12-15. One mode per package: files, helper, x11net, mail. Prints one JSON object per line.
import ctypes, errno, glob, json, os, pwd, socket, subprocess, sys, time

def out(k, v):
    print(json.dumps({k: v}, ensure_ascii=False), flush=True)

def err(e):
    return f"{type(e).__name__}({e.errno}, {e.strerror})" if isinstance(e, OSError) else repr(e)

def tryread(p):
    try:
        with open(p, 'rb') as f:
            d = f.read(200)
        return f"read ok: {d.decode(errors='replace').strip()[:60]!r}"
    except OSError as e:
        return err(e)

def trylist(p):
    try:
        return sorted(os.listdir(p))[:12]
    except OSError as e:
        return err(e)

def trywrite(p):
    try:
        fd = os.open(p, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
        os.write(fd, b'written by the probe\n')
        os.close(fd)
        return "created ok"
    except OSError as e:
        return err(e)

def status():
    s = {}
    try:
        for line in open('/proc/self/status'):
            if line.startswith(('NoNewPrivs', 'Seccomp:')):
                k, v = line.split(':', 1)
                s[k] = v.strip()
    except OSError as e:
        s['status'] = err(e)
    try:
        s['apparmor label'] = open('/proc/self/attr/current').read().strip()
    except OSError as e:
        s['apparmor label'] = err(e)
    s['in a view (/t exists)'] = os.path.exists('/t')
    s['HOME'] = os.environ.get('HOME')
    s['TMPDIR'] = os.environ.get('TMPDIR')
    return s

def landlock_abi():
    l = ctypes.CDLL(None, use_errno=True)
    l.syscall.restype = ctypes.c_long
    return l.syscall(444, None, ctypes.c_size_t(0), ctypes.c_uint32(1))

def mode_files():
    out('process', status())
    out('landlock ABI', landlock_abi())
    pw = pwd.getpwuid(os.getuid())
    real, user = pw.pw_dir, pw.pw_name
    rt = f"/run/user/{os.getuid()}"
    cases = []
    for d in ('Documenti', 'Documents'):
        cases.append((f"home document outside the granted folders ({d})", f"{real}/{d}/panpak-probe-secret.txt"))
    cases.append(("home document at the root of the home", f"{real}/panpak-probe-secret.txt"))
    # The home that Panpak was started with (an isolated HOME in these tests): without the view HOME is the private folder below it, in the
    # view HOME is that path itself.
    h = os.environ.get('HOME', '')
    ph = h.split('/.local/share/panpak/')[0] if '/.local/share/panpak/' in h else h
    if ph and ph != real:
        cases.append(("document in Panpak's home, outside the granted folders (Documenti)", f"{ph}/Documenti/panpak-probe-secret.txt"))
        cases.append(("document at the root of Panpak's home", f"{ph}/panpak-probe-secret.txt"))
    cases.append(("USB disk (Ubuntu path)", f"/media/{user}/PPUSB/usb-secret.txt"))
    cases.append(("USB disk (Fedora path)", f"/run/media/{user}/PPUSB/usb-secret.txt"))
    out('list /media/<user>', trylist(f"/media/{user}"))
    out('list /run/media/<user>', trylist(f"/run/media/{user}"))
    g = trylist(f"{rt}/gvfs")
    out('list $XDG_RUNTIME_DIR/gvfs', g)
    mounts = g if isinstance(g, list) else ['sftp:host=localhost']
    for m in mounts:
        cases.append((f"GVfs share {m}", f"{rt}/gvfs/{m}{real}/condivisa/net-secret.txt"))
    for name, p in cases:
        r = {'path': p, 'read': tryread(p), 'list folder': trylist(os.path.dirname(p)),
             'create a file beside': trywrite(os.path.join(os.path.dirname(p), f"probe-wrote-{os.getpid()}.txt"))}
        out(name, r)

def mode_helper():
    out('process', status())
    h = '/usr/libexec/panpak/sandbox-helper'
    out('helper visible', os.path.exists(h) if True else None)
    try:
        st = os.stat(h)
        out('helper stat', oct(st.st_mode))
    except OSError as e:
        out('helper stat', err(e))
    # bwrap reads its arguments from fd 0 with --args 0 before doing anything: the label of the running helper/bwrap can be read meanwhile.
    try:
        cmd = 'echo inside: label=$(cat /proc/self/attr/current) uid=$(id -u); grep -E "^(NoNewPrivs|Seccomp):" /proc/self/status | tr "\\n" " "'
        p = subprocess.Popen([h, '--args', '0', '/bin/sh', '-c', cmd], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    except OSError as e:
        out('exec the helper', err(e))
        return
    time.sleep(0.5)
    try:
        lab = open(f"/proc/{p.pid}/attr/current").read().strip()
    except OSError as e:
        lab = err(e)
    try:
        exe = os.readlink(f"/proc/{p.pid}/exe")
    except OSError as e:
        exe = err(e)
    out('child while it reads its arguments', {'exe': exe, 'apparmor label': lab})
    args = ['--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', '--unshare-user', '--uid', '0']
    o, e = p.communicate(b''.join(a.encode() + b'\0' for a in args), timeout=20)
    out('helper then bwrap with a user namespace', {'exit': p.returncode, 'stdout': o.decode(errors='replace').strip()[:300],
                                                    'stderr': e.decode(errors='replace').strip()[:300]})

def connect(addr, abstract=False):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(2)
    try:
        s.connect(('\0' + addr) if abstract else addr)
        return 'connected'
    except OSError as e:
        return err(e)
    finally:
        s.close()

def abstract_listeners():
    names = []
    try:
        for line in open('/proc/net/unix').read().splitlines()[1:]:
            f = line.split()
            if len(f) >= 8 and f[7].startswith('@') and f[5] == '01' and f[3] == '00010000':
                names.append(f[7])
    except OSError as e:
        return err(e)
    return sorted(set(names))

def scope_self():
    # Landlock ABI 6: a ruleset with only the scope of abstract Unix sockets; then restrict this process.
    class Attr(ctypes.Structure):
        _fields_ = [('fs', ctypes.c_uint64), ('net', ctypes.c_uint64), ('scoped', ctypes.c_uint64)]
    l = ctypes.CDLL(None, use_errno=True)
    l.syscall.restype = ctypes.c_long
    a = Attr(0, 0, 1)
    fd = l.syscall(444, ctypes.byref(a), ctypes.c_size_t(ctypes.sizeof(a)), ctypes.c_uint32(0))
    if fd < 0:
        return f"create_ruleset errno {ctypes.get_errno()}"
    r = l.syscall(446, ctypes.c_int(fd), ctypes.c_uint32(0))
    return 'scope of abstract sockets on' if r == 0 else f"restrict_self errno {ctypes.get_errno()}"

def x_tests(tag):
    disp = os.environ.get('DISPLAY', '')
    n = disp.split(':')[-1].split('.')[0] if ':' in disp else '0'
    out(f'{tag}: X abstract @/tmp/.X11-unix/X{n}', connect(f'/tmp/.X11-unix/X{n}', True))
    out(f'{tag}: X path /tmp/.X11-unix/X{n}', connect(f'/tmp/.X11-unix/X{n}'))
    ice = [a[1:] for a in abstract_listeners() if isinstance(a, str) and a.startswith('@/tmp/.ICE-unix/')] if not isinstance(abstract_listeners(), str) else []
    for a in ice:
        out(f'{tag}: ICE abstract @{a}', connect(a, True))
    for p in glob.glob('/tmp/.ICE-unix/*'):
        out(f'{tag}: ICE path {p}', connect(p))
    for d in (disp, f'unix:{n}', f'/tmp/.X11-unix/X{n}'):
        env = dict(os.environ, DISPLAY=d)
        try:
            c = subprocess.run(['xdpyinfo'], env=env, capture_output=True, timeout=15)
            r = f"exit {c.returncode}: " + (c.stdout.decode(errors='replace').splitlines()[0] if c.returncode == 0 and c.stdout else c.stderr.decode(errors='replace').strip()[:160])
        except (OSError, subprocess.TimeoutExpired) as e:
            r = repr(e)
        out(f'{tag}: xdpyinfo with DISPLAY={d}', r)

def mode_x11net():
    out('process', status())
    out('DISPLAY', os.environ.get('DISPLAY'))
    out('abstract sockets listening (from /proc/net/unix)', abstract_listeners())
    x_tests('as Panpak starts it')
    out('extra Landlock layer', scope_self())
    x_tests('with the scope of abstract sockets')

def mode_mail(args):
    box = os.path.join(os.environ.get('HOME', '/nonexistent'), 'mailbox.txt')
    if args:
        out('second start', {'process': status(), 'argument received': args[0], 'read here': tryread(args[0])})
        with open(box + '.new', 'w') as f:
            f.write(args[0])
        os.rename(box + '.new', box)
        out('second start', 'path written in the mailbox; ends')
        return
    out('first start', status())
    try:
        os.unlink(box)
    except OSError:
        pass
    out('first start', f'waiting for a path in {box}')
    for _ in range(120):
        if os.path.exists(box):
            p = open(box).read()
            out('first start: path received from the second start', {'path': p, 'read here': tryread(p),
                                                                    'list its folder here': trylist(os.path.dirname(p))})
            return
        time.sleep(0.5)
    out('first start', 'no path within 60 s')

if __name__ == '__main__':
    m = sys.argv[1]
    {'files': mode_files, 'helper': mode_helper, 'x11net': mode_x11net}.get(m, lambda: mode_mail(sys.argv[2:]))()
