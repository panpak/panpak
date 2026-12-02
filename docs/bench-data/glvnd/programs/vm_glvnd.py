# SPDX-License-Identifier: MIT OR Apache-2.0
"""libglvnd, on a VM: tests 6, 1, 2 and 5 (as numbered in the README of this folder), with the prototype of the rule (a local branch, commit 6c0ac32).
Every command and its raw output go to <log>; the values to <out.json>. Nothing is judged here.

6: `ldconfig -p` for the names of the "system only" list and the seven dispatchers (present or absent, with the path).
1: qBittorrent (installed before) started from its launcher in the graphical session (Wayland), with LD_DEBUG=libs; after 10 s the shared objects
   mapped by the process `qbittorrent` (/proc/<pid>/maps) and the LD_DEBUG lines that name GL/EGL libraries; ended with SIGTERM to that PID.
2: the same with QT_QPA_PLATFORM=xcb (XWayland).
5: the test program (installed before) that needs only libOpenGL.so.0 and opens libGL.so.1 with dlopen: its output.
Usage: vm_glvnd.py <qb launcher> <t5 launcher> <out.json> <log.txt> [tests, default 6125]"""
import json, os, re, signal, subprocess, sys, time
from pathlib import Path

qb, t5, out, logp = sys.argv[1], sys.argv[2], Path(sys.argv[3]), Path(sys.argv[4])
which = sys.argv[5] if len(sys.argv) > 5 else '6125'
log = open(logp, 'a')
res = {'date': time.strftime('%Y-%m-%d %H:%M:%S %Z'), 'kernel': os.uname().release, 'os': Path('/etc/os-release').read_text().split('PRETTY_NAME=')[1].split('\n')[0]}
GLVND = ['libGLdispatch.so.0', 'libGL.so.1', 'libGLX.so.0', 'libOpenGL.so.0', 'libEGL.so.1', 'libGLESv1_CM.so.1', 'libGLESv2.so.2']
SYSTEM_ONLY = ['libvulkan.so.1', 'libgbm.so.1', 'libdrm.so.2', 'libwayland-client.so.0', 'libwayland-egl.so.1', 'libwayland-cursor.so.0', 'libGLESv2.so.2',
               'libglapi.so.0', 'libxcb-dri2.so.0', 'libxcb-dri3.so.0']
GLRE = re.compile(r'lib(GL|OpenGL|EGL|GLES|GLX|gallium|glapi|gbm|drm|vulkan|wayland-egl|nvidia)', re.I)


def note(label, cmd, r):
    log.write(f'### {label}\n$ {cmd}\nrc={r.returncode}\n--- stdout\n{r.stdout}--- stderr\n{r.stderr}\n\n')
    log.flush()


def started(label, launcher, env_extra):
    env = dict(os.environ, LD_DEBUG='libs', **env_extra)
    errp = logp.with_name(f'{label}.stderr')
    before = {d for d in os.listdir('/proc') if d.isdigit()}
    app = subprocess.Popen([launcher], stdout=subprocess.DEVNULL, stderr=open(errp, 'w'), stdin=subprocess.DEVNULL, env=env, start_new_session=True)
    pid = None
    for _ in range(40):
        time.sleep(0.5)
        for d in os.listdir('/proc'):
            if d.isdigit() and d not in before:
                try:
                    if Path(f'/proc/{d}/comm').read_text().strip() == 'qbittorrent':
                        pid = int(d)
                except OSError:
                    pass
        if pid:
            break
    r = {'launcher': launcher, 'env': env_extra, 'pid': pid}
    if pid:
        time.sleep(10)
        try:
            maps = Path(f'/proc/{pid}/maps').read_text()
            objs = sorted({l.split(None, 5)[5] for l in maps.splitlines() if len(l.split(None, 5)) == 6 and '.so' in l.split(None, 5)[5]})
            r['alive_after_10s'] = True
            r['gl_objects_mapped'] = [o for o in objs if GLRE.search(o.rsplit('/', 1)[-1])]
            r['objects_mapped_count'] = len(objs)
            env_in = Path(f'/proc/{pid}/environ').read_bytes().split(b'\0')
            r['env_in_process'] = [e.decode(errors='replace') for e in env_in if e.startswith((b'LD_DEBUG', b'QT_QPA_PLATFORM', b'WAYLAND_DISPLAY', b'DISPLAY', b'LD_LIBRARY_PATH'))]
            log.write(f'### {label}: /proc/{pid}/maps, shared objects\n' + '\n'.join(objs) + '\n\n')
        except OSError as e:
            r['alive_after_10s'] = False
            r['maps_error'] = str(e)
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    try:
        app.wait(timeout=20)
        r['launcher_rc'] = app.returncode
    except subprocess.TimeoutExpired:
        r['launcher_rc'] = 'still running after 20 s'
        os.killpg(app.pid, signal.SIGTERM)
    err = errp.read_text(errors='replace')
    r['ld_debug_gl_lines'] = [l.strip() for l in err.splitlines() if 'calling init' in l and GLRE.search(l)][:40]
    r['stderr_lines'] = len(err.splitlines())
    r['stderr_not_ld_debug'] = [l for l in err.splitlines() if not re.match(r'^\s*\d+:', l)][:20]
    log.write(f'### {label}: summary\n{json.dumps(r, indent=1)}\n\n')
    return r


if '6' in which:
    r = subprocess.run(['ldconfig', '-p'], capture_output=True, text=True)
    note('6 ldconfig -p (filtered below)', 'ldconfig -p', subprocess.CompletedProcess(r.args, r.returncode, '', r.stderr))
    have = {}
    for l in r.stdout.splitlines():
        m = re.match(r'\s*(\S+) \((.*)\) => (\S+)', l)
        if m and 'x86-64' in m.group(2):
            have.setdefault(m.group(1), m.group(3))
    res['6'] = {n: have.get(n, 'absent') for n in SYSTEM_ONLY + [g for g in GLVND if g not in SYSTEM_ONLY]}
    res['6_libdrm_star'] = sorted(n for n in have if n.startswith('libdrm_'))
    log.write('### 6 result\n' + json.dumps(res['6'], indent=1) + '\n' + json.dumps(res['6_libdrm_star']) + '\n\n')
if '1' in which:
    res['1'] = started('1-wayland', qb, {})
if '2' in which:
    res['2'] = started('2-xcb', qb, {'QT_QPA_PLATFORM': 'xcb'})
if '5' in which:
    r = subprocess.run([t5], capture_output=True, text=True, timeout=60)
    note('5 t5 launcher', t5, r)
    res['5'] = {'rc': r.returncode, 'stdout': r.stdout.splitlines(), 'stderr_tail': r.stderr.splitlines()[-10:]}
log.close()
prev = json.loads(out.read_text()) if out.exists() else {}
prev.update(res)
out.write_text(json.dumps(prev, indent=1))
print(json.dumps(res, indent=1))
