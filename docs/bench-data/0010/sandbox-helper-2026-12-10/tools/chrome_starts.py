#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Key test on Ubuntu 24.04, evening of 2026-12-09 (local, not in the repository): the two-level profile. Run on the VM over SSH, as the
user of the graphical session. Built on chiave.py of the afternoon; the same checks, plus the kernel log of AppArmor and the browser use.

  chiave2.py facts <state>           the AppArmor labels and sysctls of this state (with Panpak's private bwrap)
  chiave2.py panpak <state> [n]      install (once) the probe and Chrome; probe twice; Chrome n times (default 1) with the checks
  chiave2.py use <state>             Chrome once: ten pages, a download, the file chooser, print to PDF, close and open again
  chiave2.py flatpak <state>         Chrome of Flathub (user installation, installed beforehand) once with the same checks

Every output goes to ~/panpak-bench/chiave/out/<state>/. Processes are stopped only by PID. Python standard library only.
"""
import base64, http.client, json, os, re, socket, struct, subprocess, sys, time
from pathlib import Path

B = Path.home() / 'panpak-bench/chiave'
BIN = B / 'bin'
uid = os.getuid()
C = {**os.environ, 'LC_ALL': 'C'}
SESSION = {'XDG_RUNTIME_DIR': f'/run/user/{uid}', 'WAYLAND_DISPLAY': 'wayland-0', 'DBUS_SESSION_BUS_ADDRESS': f'unix:path=/run/user/{uid}/bus'}
for line in subprocess.run(['systemctl', '--user', 'show-environment'], capture_output=True, text=True, env=C).stdout.splitlines():
    k, _, v = line.partition('=')
    if k in ('DISPLAY', 'XAUTHORITY', 'LANG'):
        SESSION[k] = v
W = Path.home() / '.cache/panpak-bench/windows.jsonl'
CHROME_ID, PROBE_ID = 'org.panpaktest.Chrome', 'org.panpaktest.Probe'
PAGE = 'https://example.com/'


def sh(cmd, env=None, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, env=env or C, **kw)


def write(p, s):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(s)


def penv(extra=None):
    h = B / 'home'
    e = {k: v for k, v in os.environ.items() if k not in ('LC_ALL', 'LANGUAGE', 'LC_MESSAGES', 'PANPAK_TEST_BROWSER_SANDBOX')}
    e.update(SESSION)
    e.update({'HOME': str(h), 'XDG_DATA_HOME': str(h / '.local/share'), 'XDG_CONFIG_HOME': str(h / '.config'), 'XDG_CACHE_HOME': str(h / '.cache'),
              'PANPAK_NO_BACKGROUND': '1'})
    e.update(extra or {})
    return e


def procs():
    out = []
    for p in Path('/proc').iterdir():
        if not p.name.isdigit():
            continue
        try:
            raw = (p / 'cmdline').read_bytes().split(b'\0')
            args = ' '.join(a.decode(errors='replace') for a in raw if a).split()
            ppid = int((p / 'stat').read_text().rsplit(')', 1)[1].split()[1])
        except (OSError, ValueError, IndexError):
            continue
        if args:
            out.append({'pid': int(p.name), 'ppid': ppid, 'args': args})
    return out


def chrome_procs():
    """Every process whose program is called chrome (one Chrome runs at a time in this test)."""
    return [p for p in procs() if os.path.basename(p['args'][0]) == 'chrome']


def role(p):
    return next((a[7:] for a in p['args'] if a.startswith('--type=')), 'browser')


def status(pid):
    d = {}
    try:
        for l in Path(f'/proc/{pid}/status').read_text().splitlines():
            k, _, v = l.partition(':')
            d[k] = v.strip()
    except OSError as e:
        d['error'] = str(e)
    return d


def ns_links(pid):
    out = {}
    for n in ('user', 'pid', 'net', 'mnt'):
        try:
            out[n] = os.readlink(f'/proc/{pid}/ns/{n}')
        except OSError as e:
            out[n] = f'unreadable ({e.strerror})'
    return out


def net_ifaces(pid):
    try:
        lines = Path(f'/proc/{pid}/net/dev').read_text().splitlines()[2:]
        return sorted(l.split(':')[0].strip() for l in lines)
    except OSError as e:
        return [f'unreadable ({e.strerror})']


def label(pid):
    try:
        return Path(f'/proc/{pid}/attr/apparmor/current').read_text().strip()
    except OSError as e:
        return f'unreadable ({e.strerror})'


def snapshot():
    rows = []
    for p in sorted(chrome_procs(), key=lambda p: p['pid']):
        s = status(p['pid'])
        rows.append({'pid': p['pid'], 'ppid': p['ppid'], 'role': role(p), 'NSpid': s.get('NSpid'), 'Seccomp': s.get('Seccomp'),
                     'Seccomp_filters': s.get('Seccomp_filters'), 'NoNewPrivs': s.get('NoNewPrivs'), 'CapEff': s.get('CapEff'),
                     'ns': ns_links(p['pid']), 'net_dev': net_ifaces(p['pid']), 'apparmor': label(p['pid']),
                     'no_sandbox_flag': any(a in ('--no-sandbox', '--disable-namespace-sandbox', '--disable-seccomp-filter-sandbox') for a in p['args']),
                     'args': ' '.join(p['args'])[:600]})
    return rows


# ---- chrome://sandbox and the page through the debugging port (the client of e0.py, 2026-11-26)
def ws_open(port, path):
    s = socket.create_connection(('127.0.0.1', port), timeout=10)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall((f'GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
               f'Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n').encode())
    buf = b''
    while b'\r\n\r\n' not in buf:
        buf += s.recv(4096)
    if b' 101 ' not in buf.split(b'\r\n', 1)[0]:
        raise RuntimeError('websocket refused: ' + buf[:120].decode(errors='replace'))
    return s, buf.split(b'\r\n\r\n', 1)[1]


def ws_send(s, obj):
    data = json.dumps(obj).encode()
    mask = os.urandom(4)
    n = len(data)
    head = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + struct.pack('>H', n))
    s.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))


def ws_recv(s, pending):
    def need(n):
        nonlocal pending
        while len(pending) < n:
            chunk = s.recv(65536)
            if not chunk:
                raise RuntimeError('websocket closed')
            pending += chunk
    need(2)
    ln, off = pending[1] & 0x7f, 2
    if ln == 126:
        need(4); ln = struct.unpack('>H', pending[2:4])[0]; off = 4
    elif ln == 127:
        need(10); ln = struct.unpack('>Q', pending[2:10])[0]; off = 10
    need(off + ln)
    return pending[off:off + ln], pending[off + ln:]


def http_json(port, method, path):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=5)
    c.request(method, path)
    return json.loads(c.getresponse().read())


def page_text(port, url, secs=30):
    info = http_json(port, 'PUT', '/json/new?' + url)
    s, pending = ws_open(port, info['webSocketDebuggerUrl'].split(f':{port}', 1)[1])
    t0, text, n = time.time(), '', 0
    while time.time() - t0 < secs:
        n += 1
        ws_send(s, {'id': n, 'method': 'Runtime.evaluate', 'params': {'expression': 'document.title + "\\n" + (document.body ? document.body.innerText : "")', 'returnByValue': True}})
        while True:
            msg, pending = ws_recv(s, pending)
            j = json.loads(msg)
            if j.get('id') == n:
                text = j.get('result', {}).get('result', {}).get('value', '') or ''
                break
        if len(text) > 40:
            break
        time.sleep(1)
    s.close()
    return text


def wait_port(port, secs):
    t0 = time.time()
    while time.time() - t0 < secs:
        try:
            return http_json(port, 'GET', '/json/version')
        except (OSError, ValueError):
            time.sleep(0.5)
    return None


def stop(pids):
    for p in pids:
        try:
            os.kill(p, 15)
        except ProcessLookupError:
            pass
    t0 = time.time()
    while time.time() - t0 < 15 and chrome_procs():
        time.sleep(0.5)
    left = [p['pid'] for p in chrome_procs()]
    for p in left:
        try:
            os.kill(p, 9)
        except ProcessLookupError:
            pass
    return left


def klog(since, out, name):
    """The lines of AppArmor in the kernel log since `since` (epoch seconds), saved; returns the DENIED ones."""
    q = sh(['journalctl', '-k', '--no-pager', '-o', 'short-iso', '--since', f'@{int(since)}', '-g', 'apparmor'])
    write(out / name, q.stdout + q.stderr)
    return [l for l in q.stdout.splitlines() if 'apparmor="DENIED"' in l]


def run_chrome(argv, env, port, out, keep=False):
    """Starts Chrome, waits for a window and the debugging port, reads chrome://sandbox and a real page, takes the processes, stops it."""
    if chrome_procs():
        sys.exit('a chrome process is already running: ' + json.dumps([p['pid'] for p in chrome_procs()]))
    out.mkdir(parents=True, exist_ok=True)
    before = W.read_text().count('\n') if W.exists() else 0
    t0 = time.time()
    time.sleep(1.1)
    log = open(out / 'chrome-output.txt', 'w')
    p = subprocess.Popen(argv, env=env, stdout=log, stderr=subprocess.STDOUT)
    r = {'argv': argv, 'window': None}
    while time.time() - t0 < 60 and r['window'] is None and (p.poll() is None or chrome_procs()):
        pids = {q['pid'] for q in chrome_procs()}
        if W.exists():
            for l in W.read_text().splitlines()[before:]:
                try:
                    e = json.loads(l)
                except ValueError:
                    continue
                if e.get('event') == 'first-frame' and e.get('pid') in pids:
                    r['window'] = {'s': round(time.time() - t0, 2), 'title': e.get('title'), 'pid': e.get('pid')}
        time.sleep(0.1)
    r['launcher_exit_while_waiting'] = p.poll()
    ver = wait_port(port, 20)
    r['debug_port'] = ver
    if ver:
        try:
            r['sandbox_page'] = page_text(port, 'chrome://sandbox')
        except Exception as e:  # recorded, not hidden
            r['sandbox_page'] = f'error: {e}'
        try:
            r['real_page'] = page_text(port, PAGE)[:400]
        except Exception as e:
            r['real_page'] = f'error: {e}'
        time.sleep(3)
    r['processes'] = snapshot()
    # The processes of the pages: Chromium forks them from the zygote without exec, so their command line can still say --type=zygote.
    roles = {x['pid']: x['role'] for x in r['processes']}
    rend = [x for x in r['processes'] if x['role'] == 'renderer' or (x['role'] == 'zygote' and roles.get(x['ppid']) == 'zygote')]
    br = [x for x in r['processes'] if x['role'] == 'browser']
    r['summary'] = {
        'processes': len(r['processes']), 'renderers': len(rend),
        'any_no_sandbox_flag': any(x['no_sandbox_flag'] for x in r['processes']),
        'renderer_NSpid_depth': sorted({len((x['NSpid'] or '').split()) for x in rend}),
        'browser_NSpid_depth': sorted({len((x['NSpid'] or '').split()) for x in br}),
        'renderer_seccomp_filters': sorted({x['Seccomp_filters'] for x in rend}),
        'browser_seccomp_filters': sorted({x['Seccomp_filters'] for x in br}),
        'renderer_net_dev': sorted({','.join(x['net_dev']) for x in rend}),
        'renderer_ns_differs_from_browser': None,
    }
    if rend and br:
        bns = br[0]['ns']
        r['summary']['renderer_ns_differs_from_browser'] = {n: sorted({x['ns'][n] != bns[n] for x in rend}) for n in ('user', 'pid', 'net')}
    r['summary']['labels'] = sorted({x['apparmor'] for x in r['processes']})
    r['summary']['CapEff'] = sorted({x['CapEff'] for x in r['processes']})
    sb = str(r.get('sandbox_page', ''))
    r['summary']['adequately_sandboxed'] = 'You are adequately sandboxed' in sb
    if keep:
        r['_popen'], r['_log'], r['_t0'] = p, log, t0
        return r
    main = [x['pid'] for x in br]
    r['left_after_stop'] = stop(main)
    try:
        r['launcher_rc'] = p.wait(20)
    except subprocess.TimeoutExpired:
        r['launcher_rc'] = 'timeout'
    log.close()
    r['apparmor_denied'] = klog(t0 - 1, out, 'kernel-apparmor.txt')
    write(out / 'chrome.json', json.dumps(r, indent=1) + '\n')
    print(json.dumps({'window': r['window'], 'port': bool(ver), 'summary': r['summary'], 'left': r['left_after_stop'],
                      'apparmor_denied': r['apparmor_denied']}, indent=1))
    print('--- chrome://sandbox ---\n' + str(r.get('sandbox_page', ''))[:1500])
    print('--- page ---\n' + str(r.get('real_page', ''))[:200])
    print('--- last lines of the output of Chrome ---\n' + '\n'.join((out / 'chrome-output.txt').read_text(errors='replace').splitlines()[-25:]))


def facts(state, *_):
    out = B / 'out' / state
    lines = [f'date: {time.strftime("%Y-%m-%dT%H:%M:%S%z")}']
    pb = '/usr/libexec/panpak/bwrap'
    t0 = time.time()
    for cmd in ([pb, '--ro-bind', '/', '/', 'cat', '/proc/self/attr/apparmor/current'],
                [pb, '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', '--unshare-user', '--unshare-pid', 'cat', '/proc/self/attr/apparmor/current'],
                [pb, '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', str(BIN / 'nsprobe')],
                ['sudo', '-n', 'aa-status'],['uname', '-r'], ['sysctl', 'kernel.apparmor_restrict_unprivileged_userns', 'kernel.apparmor_restrict_unprivileged_unconfined'],
                ['cat', '/proc/self/attr/current'],
                ['/usr/bin/bwrap', '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', 'cat', '/proc/self/attr/current'],
                ['/usr/bin/bwrap', '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', '--unshare-user', '--unshare-pid', 'cat', '/proc/self/attr/current'],
                ['/usr/bin/bwrap', '--ro-bind', '/', '/', '--proc', '/proc', '--dev', '/dev', str(BIN / 'nsprobe')],
                ['ls', '-l', '/etc/apparmor.d/bwrap-userns-restrict', '/etc/apparmor.d/disable/', '/etc/apparmor.d/panpak-bwrap'],
                ['ls', '-l', '/usr/libexec/panpak/']):
        q = sh(cmd)
        lines.append('$ ' + ' '.join(cmd) + '\n' + q.stdout + q.stderr + f'[exit {q.returncode}]')
    time.sleep(1)
    klog(t0 - 1, out, 'facts-kernel-apparmor.txt')
    write(out / 'facts.txt', '\n'.join(lines) + '\n')
    print('\n'.join(lines))


def chrome_argv(port=9223):
    return [str(B / f'home/.local/bin/{CHROME_ID}'), '--user-data-dir=/tmp/chrome-key', f'--remote-debugging-port={port}', '--no-first-run',
            '--no-default-browser-check', '--password-store=basic', 'about:blank']


def panpak(state, n='1'):
    out = B / 'out' / state
    out.mkdir(parents=True, exist_ok=True)
    for app, pkg in ((PROBE_ID, 'probe'), (CHROME_ID, 'chrome')):
        if not (B / f'home/.local/bin/{app}').exists():
            q = sh([str(BIN / 'panpak'), 'install', '--trust-first-key', '--yes', '--accept-new-permissions', '--runtime', str(BIN / 'panpak-stub'),
                    str(B / f'pkg/{pkg}.panpak')], env=penv())
            write(out / f'install-{pkg}.txt', q.stdout + q.stderr + f'\n[exit {q.returncode}]\n')
            print(f'install {pkg}: exit {q.returncode}')
    q = sh([str(BIN / 'panpak'), 'doctor'], env=penv())
    write(out / 'doctor.txt', q.stdout + q.stderr + f'\n[exit {q.returncode}]\n')
    # The probe: once as "another app" (the variable names Chrome), once as the app with the forms (the variable names the probe).
    for tag, who in (('other-app', CHROME_ID), ('with-forms', PROBE_ID)):
        q = sh([str(B / f'home/.local/bin/{PROBE_ID}')], env=penv({'PANPAK_TEST_BROWSER_SANDBOX': who}), timeout=60)
        write(out / f'probe-{tag}.txt', f'PANPAK_TEST_BROWSER_SANDBOX={who}\n' + q.stdout + q.stderr + f'\n[exit {q.returncode}]\n')
        print(f'--- probe {tag} (variable = {who}) ---\n' + q.stdout + q.stderr)
    for i in range(1, int(n) + 1):
        print(f'=== Chrome start {i} of {n}')
        run_chrome(chrome_argv(), penv({'PANPAK_TEST_BROWSER_SANDBOX': CHROME_ID}), 9223, out / f'run{i:02d}')
    tally = []
    for i in range(1, int(n) + 1):
        try:
            j = json.loads((out / f'run{i:02d}/chrome.json').read_text())
            sm = j['summary']
            tally.append({'run': i, 'window': bool(j['window']), 'adequately_sandboxed': sm.get('adequately_sandboxed'), 'renderers': sm['renderers'],
                          'renderer_ns_differs': sm['renderer_ns_differs_from_browser'], 'filters': [sm['browser_seccomp_filters'], sm['renderer_seccomp_filters']],
                          'labels': sm.get('labels'), 'denied': len(j.get('apparmor_denied', []))})
        except (OSError, ValueError, KeyError) as e:
            tally.append({'run': i, 'error': str(e)})
    write(out / 'tally.json', json.dumps(tally, indent=1) + '\n')
    print('=== tally\n' + '\n'.join(json.dumps(t) for t in tally))


def cdp(s, pending, n, method, params=None, secs=60):
    ws_send(s, {'id': n, 'method': method, 'params': params or {}})
    s.settimeout(secs)
    while True:
        msg, pending = ws_recv(s, pending)
        j = json.loads(msg)
        if j.get('id') == n:
            return j, pending


class Tab:
    def __init__(self, port, url):
        self.info = http_json(port, 'PUT', '/json/new?' + url)
        self.s, self.pending = ws_open(port, self.info['webSocketDebuggerUrl'].split(f':{port}', 1)[1])
        self.n = 0

    def call(self, method, params=None, secs=60):
        self.n += 1
        j, self.pending = cdp(self.s, self.pending, self.n, method, params, secs)
        return j

    def js(self, expr):
        return self.call('Runtime.evaluate', {'expression': expr, 'returnByValue': True, 'awaitPromise': True}).get('result', {}).get('result', {}).get('value')

    def wait_loaded(self, secs=30):
        t0 = time.time()
        while time.time() - t0 < secs:
            if self.js("location.href !== 'about:blank' && document.readyState === 'complete' && document.title.length > 0"):
                return round(time.time() - t0, 2)
            time.sleep(0.5)
        return None


PAGES = ['https://example.com/', 'https://www.gnu.org/', 'https://www.kernel.org/', 'https://www.debian.org/', 'https://ubuntu.com/',
         'https://www.mozilla.org/', 'https://www.w3.org/', 'https://www.python.org/', 'https://en.wikipedia.org/wiki/Sandbox_(computer_security)',
         'https://flathub.org/']


def use(state, *_):
    out = B / 'out' / state / 'use'
    env = penv({'PANPAK_TEST_BROWSER_SANDBOX': CHROME_ID})
    r = run_chrome(chrome_argv(9225), env, 9225, out / 'open1', keep=True)
    p, log, t0 = r.pop('_popen'), r.pop('_log'), r.pop('_t0')
    res = {'open1': {'window': r['window'], 'summary': r['summary']}}
    try:
        tabs = []
        for u in PAGES:
            t = Tab(9225, u)
            secs = t.wait_loaded()
            res.setdefault('pages', []).append({'url': u, 'loaded_s': secs, 'title': t.js('document.title')})
            tabs.append(t)
        # A download: a file made by the page and saved by the browser where it saves downloads (the default, no question).
        t = tabs[0]
        t.call('Page.bringToFront')
        t.js("(() => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['panpak key test\\n'])); "
             "a.download = 'panpak-key-test.txt'; document.body.appendChild(a); a.click(); return 'clicked'; })()")
        time.sleep(5)
        found = sorted(str(x) for x in (B / 'home').rglob('panpak-key-test*'))
        res['download'] = found
        # Print to PDF (the print compositor of Chromium, through the debugging protocol; not the dialog).
        pdf = t.call('Page.printToPDF', {}, 120)
        data = base64.b64decode(pdf.get('result', {}).get('data', '')) if 'result' in pdf else b''
        (out / 'print.pdf').write_bytes(data)
        res['print_to_pdf'] = {'bytes': len(data), 'starts_with_%PDF': data[:4] == b'%PDF', 'error': pdf.get('error')}
        # The file chooser: a real click (a user gesture for Chromium) on an <input type=file>; the dialog is a window of the browser.
        before = W.read_text().count('\n') if W.exists() else 0
        import urllib.parse
        fc = Tab(9225, 'data:text/html,' + urllib.parse.quote('<title>chooser</title><input type=file style="position:fixed;left:0;top:0;width:400px;height:200px">'))
        fc.wait_loaded()
        fc.call('Page.bringToFront')
        time.sleep(1)
        for typ in ('mousePressed', 'mouseReleased'):
            fc.call('Input.dispatchMouseEvent', {'type': typ, 'x': 50, 'y': 50, 'button': 'left', 'clickCount': 1})
        time.sleep(6)
        new = W.read_text().splitlines()[before:] if W.exists() else []
        res['file_chooser_windows'] = new
        res['after_use'] = {'processes': len(chrome_procs()), 'alive': p.poll() is None}
        oom = {}
        for x in chrome_procs():
            try:
                oom.setdefault(role(x), []).append(int(Path(f"/proc/{x['pid']}/oom_score_adj").read_text()))
            except (OSError, ValueError):
                pass
        res['oom_score_adj_by_role'] = oom
        res['sandbox_after_use'] = 'You are adequately sandboxed' in str(page_text(9225, 'chrome://sandbox'))
    except Exception as e:  # recorded, not hidden
        res['error'] = repr(e)
    br = [x['pid'] for x in chrome_procs() if role(x) == 'browser']
    res['left_after_stop'] = stop(br)
    try:
        res['launcher_rc'] = p.wait(20)
    except subprocess.TimeoutExpired:
        res['launcher_rc'] = 'timeout'
    log.close()
    res['denied_open1'] = klog(t0 - 1, out / 'open1', 'kernel-apparmor.txt')
    # Close and open again, same profile folder.
    run_chrome(chrome_argv(9225), env, 9225, out / 'open2')
    j = json.loads((out / 'open2/chrome.json').read_text())
    res['open2'] = {'window': j['window'], 'summary': j['summary'], 'denied': j.get('apparmor_denied')}
    write(out / 'use.json', json.dumps(res, indent=1) + '\n')
    print(json.dumps(res, indent=1))


def flatpak(state, *_):
    out = B / 'out' / state
    out.mkdir(parents=True, exist_ok=True)
    q = sh(['flatpak', 'info', '--user', 'com.google.Chrome'])
    write(out / 'flatpak-info.txt', q.stdout + q.stderr)
    argv = ['flatpak', 'run', '--user', 'com.google.Chrome', '--user-data-dir=/tmp/chrome-key-fp', '--remote-debugging-port=9224', '--no-first-run',
            '--no-default-browser-check', '--password-store=basic', 'about:blank']
    env = {k: v for k, v in os.environ.items() if k != 'LC_ALL'}
    env.update(SESSION)
    run_chrome(argv, env, 9224, out)


if __name__ == '__main__':
    what, state = sys.argv[1], sys.argv[2]
    {'facts': facts, 'panpak': panpak, 'use': use, 'flatpak': flatpak}[what](state, *sys.argv[3:])
