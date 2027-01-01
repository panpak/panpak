#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""The filtered session bus (PANPAK-FORMAT.md §9.5), end to end.

Usage: python3 tests/dbus_filter.py [--input-methods] [work-directory]
Build release first. Everything runs in a private session (tests/dbus_lab.py): a bus of its own,
the real xdg-desktop-portal, a fake backend, an isolated HOME. The only thing outside is the
transient systemd scope of each start, which ends with the process.

1. The closed list. Every interface and method the portal exports is called through a proxy with
   the rules the product builds for the package (`panpak dbus-rules`). The ones the rules allow
   reach the portal; every other is refused by the proxy. Names of other services too.
2. An app in the isolated view: portal settings and their change, the identity the portal sees
   (`panpak.<id>`), the notification permission, the names it may own, a second copy that finds
   the first by D-Bus (single instance), the document folder, what the app is told in its environment.
3. The start of the input method clients (IBus and Fcitx): the calls they make to start cross the
   proxy, and the names stay closed around them. With `--input-methods` only this part runs (it
   does not start the portal, though the lab still needs xdg-desktop-portal installed).
"""
import fnmatch
from pathlib import Path
import os
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import app_dirs  # noqa: E402
import dbus_lab  # noqa: E402
import isolation  # noqa: E402

# The systemd of the user is outside the lab, as for a real start. Every test starts without the session of the person at the keyboard (tests/isolation.py), so only
# the calls to systemd below get its runtime folder back.
USER_MANAGER = dict(os.environ, XDG_RUNTIME_DIR=f'/run/user/{os.getuid()}', DBUS_SESSION_BUS_ADDRESS=f'unix:path=/run/user/{os.getuid()}/bus')

PROBE = r'''#!/usr/bin/python3
import os, subprocess, sys, time
out = {}
rt = os.environ.get('XDG_RUNTIME_DIR', '')

def gd(*a, timeout=10):
    p = subprocess.run(['gdbus', 'call', '--session', *a], capture_output=True, text=True, timeout=timeout)
    t = (p.stdout + p.stderr).strip().replace('\n', ' ')
    if p.returncode == 0:
        return 'ok ' + t
    # The proxy answers AccessDenied for a name it shows and ServiceUnknown for one it hides: both are a refusal.
    return 'denied' if any(w in t for w in ('AccessDenied', 'ServiceUnknown', 'NameHasNoOwner')) else 'err ' + t[:120]

PORTAL = ['--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop', '--method']
BUS = ['--dest', 'org.freedesktop.DBus', '--object-path', '/org/freedesktop/DBus', '--method']
out['env_bus'] = os.environ.get('DBUS_SESSION_BUS_ADDRESS', 'UNSET')
out['env_gtk_portal'] = os.environ.get('GTK_USE_PORTAL', 'UNSET')
out['env_ibus_portal'] = os.environ.get('IBUS_USE_PORTAL', 'UNSET')
out['env_qt_theme'] = os.environ.get('QT_QPA_PLATFORMTHEME', 'UNSET')
out['bus_socket'] = 'yes' if os.path.exists(rt + '/bus') else 'no'
out['pid'] = os.getpid()
try:
    out['cgroup'] = open('/proc/self/cgroup').read().strip().split('/')[-1]
except OSError as e:
    out['cgroup'] = f'err{e.errno}'
# The cgroup file system is read-only in the view, also when the scope of the app is delegated (Delegate=yes).
try:
    with open('/sys/fs/cgroup' + open('/proc/self/cgroup').read().strip().split('::', 1)[1].rstrip('/') + '/cgroup.procs', 'w') as f:
        f.write(str(os.getpid()))
    out['cgroup_write'] = 'ok'
except OSError as e:
    out['cgroup_write'] = f'denied{e.errno}'
if '--hold' in sys.argv:
    time.sleep(2)
if '--no-bus' in sys.argv:
    pass
else:
    out['settings'] = gd(*PORTAL, 'org.freedesktop.portal.Settings.ReadOne', 'org.freedesktop.appearance', 'color-scheme')
    out['names'] = gd(*BUS, 'org.freedesktop.DBus.ListNames')
    out['location'] = gd(*PORTAL, 'org.freedesktop.portal.Location.CreateSession', '{}')
    out['registry'] = gd('--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop', '--method', 'org.freedesktop.host.portal.Registry.Register', 'org.example.fake', '{}')
    out['documents'] = gd('--dest', 'org.freedesktop.portal.Documents', '--object-path', '/org/freedesktop/portal/documents', '--method', 'org.freedesktop.portal.Documents.GetMountPoint')
    out['properties'] = gd(*PORTAL, 'org.freedesktop.DBus.Properties.Get', 'org.freedesktop.portal.Settings', 'version')
    out['introspect'] = gd(*PORTAL, 'org.freedesktop.DBus.Introspectable.Introspect')
    out['secrets'] = gd('--dest', 'org.freedesktop.secrets', '--object-path', '/org/freedesktop/secrets', '--method', 'org.freedesktop.Secret.Service.OpenSession', 'plain', '<""')
    out['systemd'] = gd('--dest', 'org.freedesktop.systemd1', '--object-path', '/org/freedesktop/systemd1', '--method', 'org.freedesktop.systemd1.Manager.ListUnits')
    out['old_notify'] = gd('--dest', 'org.freedesktop.Notifications', '--object-path', '/org/freedesktop/Notifications', '--method', 'org.freedesktop.Notifications.GetServerInformation')
    # Each call is a connection of its own, as of another copy of the app.
    NOTES = ['--dest', 'org.freedesktop.Notifications', '--object-path', '/org/freedesktop/Notifications', '--method']
    def note(title, n):
        t = gd(*NOTES, 'org.freedesktop.Notifications.Notify', 'app', f'uint32 {n}', '', title, 'text', '@as []', '@a{sv} {}', 'int32 -1')
        return int(t.split('uint32 ')[1].split(',')[0]) if 'uint32 ' in t else t
    def close(n):
        return gd(*NOTES, 'org.freedesktop.Notifications.CloseNotification', f'uint32 {n}').split(' ')[0]
    one = note('one', 0)
    if isinstance(one, int):
        other = note('other', one + 1000)
        said = [note('changed', one) == one, other == one + 1, close(one + 1000), close(one), note('restart', other) == other]
        time.sleep(1)
        said += [note('late', other), note('later', other)]
        out['notes'] = ' '.join(map(str, said))
    else:
        out['notes'] = one
    out['portal_notify'] = gd(*PORTAL, 'org.freedesktop.portal.Notification.AddNotification', 'n1', '{"title": <"hello">, "body": <"world">}')
    out['inhibit'] = gd(*PORTAL, 'org.freedesktop.portal.Inhibit.Inhibit', '', 'uint32 4', '{"reason": <"test">}')
    out['own_self'] = gd(*BUS, 'org.freedesktop.DBus.RequestName', os.environ.get('PANPAK_APP_ID', ''), '4')
    out['own_other'] = gd(*BUS, 'org.freedesktop.DBus.RequestName', 'org.example.notmine.Name', '4')
    out['own_notif'] = gd(*BUS, 'org.freedesktop.DBus.RequestName', 'org.freedesktop.Notifications', '4')
    out['own_tray'] = gd(*BUS, 'org.freedesktop.DBus.RequestName', 'org.kde.StatusNotifierItem-2-1', '4')
    out['own_declared'] = gd(*BUS, 'org.freedesktop.DBus.RequestName', 'org.example.dirs.Second', '4')
    out['talk_tray'] = gd('--dest', 'org.kde.StatusNotifierWatcher', '--object-path', '/StatusNotifierWatcher', '--method', 'org.freedesktop.DBus.Peer.Ping')
    if '--ping-first' in sys.argv:
        out['ping_first'] = gd('--dest', os.environ.get('PANPAK_APP_ID', ''), '--object-path', '/', '--method', 'org.freedesktop.DBus.Peer.Ping')
    if '--watch-theme' in sys.argv:
        # Listen for the portal's SettingChanged for a few seconds; the harness changes the theme meanwhile.
        mon = subprocess.Popen(['gdbus', 'monitor', '--session', '--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop'],
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        open(os.environ['XDG_DATA_HOME'] + '/watching', 'w').write('x')
        import select
        end = time.time() + 12
        out['setting_changed'] = 'none'
        while time.time() < end:
            r, _, _ = select.select([mon.stdout], [], [], 0.5)
            if r:
                line = mon.stdout.readline()
                if 'SettingChanged' in line and 'color-scheme' in line:
                    out['setting_changed'] = line.strip()[-60:]
                    break
        mon.kill()
    if '--hold-name' in sys.argv:
        # Keep the name until the harness leaves a mark in the data folder (the harness sees it; /tmp is the view's).
        import gi
        gi.require_version('Gio', '2.0')
        from gi.repository import Gio, GLib
        loop = GLib.MainLoop()
        done = []
        def on_name(c, n):
            open(os.environ['XDG_DATA_HOME'] + '/name-held', 'w').write('x')
        Gio.bus_own_name(Gio.BusType.SESSION, os.environ['PANPAK_APP_ID'], Gio.BusNameOwnerFlags.NONE, None, on_name, None)
        def poll():
            if os.path.exists(os.environ['XDG_DATA_HOME'] + '/name-release'):
                loop.quit()
                return False
            return True
        GLib.timeout_add(100, poll)
        GLib.timeout_add_seconds(40, loop.quit)
        loop.run()
try:
    out['doc_dir'] = ','.join(sorted(os.listdir(rt + '/doc'))) or 'empty'
except OSError as e:
    out['doc_dir'] = f'err{e.errno}'
with open(os.environ['XDG_DATA_HOME'] + '/report.txt', 'w') as f:
    for k, v in out.items():
        f.write(f'{k}={v}\n')
'''


# The proxy the closed-list checks run against. PANPAK_TEST_PROXY names another build, for example the
# 0.1.5 of Ubuntu 24.04 unpacked from its package; the stub itself always uses the system one.
PROXY = os.environ.get('PANPAK_TEST_PROXY') or '/usr/bin/xdg-dbus-proxy'


def direct_checks(sess, lab, pkg):
    """Behaviour the product relies on, seen through a proxy started by hand with the product rules."""
    rules = rules_of(lab, pkg)
    bus = proxy_for(sess, rules, None, 'direct')
    rc, t = sess.call('org.freedesktop.portal.Desktop', '/org/freedesktop/portal/desktop', 'org.freedesktop.portal.Settings.ReadOne', 'org.freedesktop.appearance', 'color-scheme', bus=bus)
    need(rc == 0 and 'uint32' in t, f'Settings.ReadOne through {PROXY}: {t}')
    # The proxy gives no name of the app: they are on its private bus, in the router. (Before step 13p the app's id was owned here.)
    for name in (app_dirs.ID, 'org.example.notmine.Name'):
        rc, t = sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.RequestName', name, 'uint32 4', bus=bus)
        need(rc != 0 and ('AccessDenied' in t or 'ServiceUnknown' in t), f'{name} was given by {PROXY}: {t}')
    # a signal crosses: the harness changes the theme while a monitor listens through the proxy
    mon = subprocess.Popen(['gdbus', 'monitor', '-a', bus, '--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop'], env=sess.env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    time.sleep(1)
    sess.call('org.freedesktop.impl.portal.desktop.fake', '/test/fake', 'test.Fake.SetColorScheme', 'uint32 2')
    time.sleep(1.5)
    mon.terminate()
    need('SettingChanged' in mon.stdout.read(), f'SettingChanged did not cross {PROXY}')
    sess.call('org.freedesktop.impl.portal.desktop.fake', '/test/fake', 'test.Fake.SetColorScheme', 'uint32 1')
    ver = subprocess.run([PROXY, '--version'], capture_output=True, text=True).stdout.strip()
    print(f'direct checks with {ver}: settings, no name given, SettingChanged: ok')


def need(cond, msg):
    if not cond:
        raise SystemExit(f'FAIL: {msg}')


def rules_of(lab, pkg):
    return lab.cli('dbus-rules', pkg).stdout.split()


def parse_rules(args):
    """(calls, broadcasts) as lists of (name, interface pattern, path pattern), and the policies."""
    calls, own, talk = [], [], []
    for a in args:
        m = re.match(r'--call=([^=]+)=([^@]*)@(.*)$', a)
        if m:
            calls.append(m.groups())
        elif a.startswith('--own='):
            own.append(a[6:])
        elif a.startswith('--talk='):
            talk.append(a[7:])
    return calls, own, talk


def allowed_by(calls, name, path, iface, method):
    for n, rule, p in calls:
        if n != name:
            continue
        if p.endswith('/*'):
            if not (path == p[:-2] or path.startswith(p[:-1])):
                continue
        elif p != path:
            continue
        full = f'{iface}.{method}'
        if rule == '*' or rule == full or (rule.endswith('.*') and (iface == rule[:-2] or full.startswith(rule[:-1]))):
            return True
    return False


def walk(sess, dest, path, seen, out):
    """Every (path, interface, method) the object tree under `path` exports (no recursion into requests)."""
    node = sess.introspect(dest, path)
    if node is None:
        return
    for i in node.findall('interface'):
        for m in i.findall('method'):
            out.append((path, i.get('name'), m.get('name')))
    for n in node.findall('node'):
        child = (path.rstrip('/') + '/' + n.get('name'))
        if child not in seen:
            seen.add(child)
            walk(sess, dest, child, seen, out)


def proxy_for(sess, rules, work, name):
    sock = Path(sess.rt) / f'{name}.sock'
    proc = subprocess.Popen([PROXY, sess.addr, str(sock), *rules], env={}, stdin=subprocess.DEVNULL)
    sess.procs.append(proc)
    for _ in range(100):
        if sock.exists():
            return f'unix:path={sock}'
        time.sleep(0.05)
    raise SystemExit('FAIL: the proxy made no socket')


def closed_list(sess, lab, pkg, extra_allowed=()):
    rules = rules_of(lab, pkg)
    need(rules[0] == '--filter', f'rules do not start with --filter: {rules[:2]}')
    need(not any(r.startswith('--talk=org.freedesktop') for r in rules), 'a --talk to an org.freedesktop name')
    calls, own, talk = parse_rules(rules)
    objects = []
    walk(sess, 'org.freedesktop.portal.Desktop', '/', {'/'}, objects)
    objects = [o for o in objects if '/request/' not in o[0] and '/session/' not in o[0]]
    ifaces = sorted({i for _, i, _ in objects})
    for want in ('org.freedesktop.portal.Settings', 'org.freedesktop.portal.Inhibit', 'org.freedesktop.portal.Notification',
                 'org.freedesktop.portal.Location', 'org.freedesktop.portal.Background', 'org.freedesktop.portal.Screenshot', 'org.freedesktop.portal.ScreenCast',
                 'org.freedesktop.portal.RemoteDesktop', 'org.freedesktop.portal.Secret', 'org.freedesktop.portal.FileChooser',
                 'org.freedesktop.portal.OpenURI', 'org.freedesktop.portal.Account'):
        need(want in ifaces, f'the portal of this machine does not export {want}: the test would not cover it (exports: {ifaces})')
    if 'org.freedesktop.portal.Camera' not in ifaces:
        isolation.skip_part('dbus_filter: org.freedesktop.portal.Camera', 'this portal does not export it (no PipeWire camera support)')
    if 'org.freedesktop.host.portal.Registry' not in ifaces:
        isolation.skip_part('dbus_filter: org.freedesktop.host.portal.Registry', 'this portal does not have it (before 1.19.4)')
    bus = proxy_for(sess, rules, None, 'closed-' + str(abs(hash(tuple(rules))) % 10**6))
    allowed, denied, wrong = [], [], []
    for path, iface, method in objects:
        # Call with no arguments: the proxy decides on the header alone. A service that gets it
        # answers with something else (invalid arguments, unknown object); the proxy says AccessDenied
        # with the error name as text.
        rc, text = sess.call('org.freedesktop.portal.Desktop', path, f'{iface}.{method}', bus=bus, timeout=15)
        proxy_denied = 'GDBus.Error:org.freedesktop.DBus.Error.AccessDenied: org.freedesktop.DBus.Error.AccessDenied' in text
        want = allowed_by(calls, 'org.freedesktop.portal.Desktop', path, iface, method)
        (denied if proxy_denied else allowed).append((iface, method))
        if want == proxy_denied:
            wrong.append((path, iface, method, 'allowed by the rules but refused' if want else 'not in the rules but it got through', text[:100]))
    need(not wrong, f'closed list broken: {wrong[:6]}')
    # The same call on the unfiltered bus is not an AccessDenied from the proxy: the refusals above are the proxy's.
    rc, text = sess.call('org.freedesktop.portal.Desktop', '/org/freedesktop/portal/desktop', 'org.freedesktop.portal.Location.CreateSession')
    need('GDBus.Error:org.freedesktop.DBus.Error.AccessDenied: org.freedesktop.DBus.Error.AccessDenied' not in text, f'control call also refused without the proxy: {text}')
    # Other services: the fake backend owns their names and answers anything, so a refusal is the proxy's.
    for dest, path, method in [('org.freedesktop.secrets', '/org/freedesktop/secrets', 'org.freedesktop.Secret.Service.OpenSession'),
                               ('org.freedesktop.systemd1', '/org/freedesktop/systemd1', 'org.freedesktop.systemd1.Manager.ListUnits'),
                               ('org.freedesktop.Notifications', '/org/freedesktop/Notifications', 'org.freedesktop.Notifications.GetServerInformation'), ('org.freedesktop.Notifications', '/org/freedesktop/Notifications', 'org.freedesktop.Notifications.ListCapabilitiesNot'),
                               ('org.gnome.keyring', '/', 'org.freedesktop.DBus.Peer.Ping'), ('ca.desrt.dconf', '/', 'org.freedesktop.DBus.Peer.Ping'),
                               ('org.gnome.Shell', '/org/gnome/Shell', 'org.gnome.Shell.Eval'), ('org.a11y.Bus', '/org/a11y/bus', 'org.a11y.Bus.GetAddress'),
                               ('org.freedesktop.login1', '/org/freedesktop/login1', 'org.freedesktop.login1.Manager.PowerOff'),
                               ('org.freedesktop.PolicyKit1', '/', 'org.freedesktop.DBus.Peer.Ping')]:
        rc, direct = sess.call(dest, path, method)
        need(rc == 0 and 'reached' in direct, f'control: {dest} does not answer on the bus itself: {direct}')
        rc, text = sess.call(dest, path, method, bus=bus)
        iface, member = method.rsplit('.', 1)
        if allowed_by(calls, dest, path, iface, member) or dest in own:
            need(rc == 0 and 'reached' in text, f'{dest} {method} is in the rules but did not get through: {text}')
        else:
            need(rc != 0 and 'reached' not in text and ('AccessDenied' in text or 'ServiceUnknown' in text or 'NameHasNoOwner' in text), f'{dest} {method} got through the proxy: {text}')
    # A name with a rule still allows only the methods of the rule.
    rc, text = sess.call('org.freedesktop.Notifications', '/org/freedesktop/Notifications', 'org.freedesktop.DBus.Properties.GetAll', bus=bus)
    need(rc != 0 and 'reached' not in text, f'Properties on the notification service got through: {text}')
    print(f'closed list: {len(objects)} methods of {len(ifaces)} portal interfaces called through the proxy; {len(allowed)} reached the portal, {len(denied)} refused')
    return len(objects), len(allowed), len(denied)


IBUS, FCITX = 'org.freedesktop.portal.IBus', 'org.freedesktop.portal.Fcitx'
IBUS_IC = '/org/freedesktop/IBus/InputContext_1'
FCITX_IC = '/org/freedesktop/portal/inputcontext/1'
# The calls the clients of the two input method portals make to start, in their order (PANPAK-FORMAT.md §9.5 list 1). Each must cross the
# proxy: the clients give up, or lose a function, when one is refused.
# IBus, GTK module and libibus (ibus src/ibusbus.c, src/ibusinputcontext.c): `Peer.Ping` on the main object (the client closes its connection
# when the ping fails and never makes a context), `CreateInputContext`, `Properties.GetAll` of the new context (its GDBusProxy loads them),
# `Properties.Set` of the content type, then the context's own calls. The IBus module of Qt makes the same calls without the ping.
# Fcitx (fcitx5-gtk fcitx-gclient/fcitxgclient.c, fcitx5-qt dbusaddons/fcitxqtinputcontextproxy_p.h): `InputMethod1.Version`,
# `CreateInputContext`, `Introspect` of the new context (Qt, to learn which calls it supports), then the context's own calls.
IM_START = [
    (IBUS, '/org/freedesktop/IBus', 'org.freedesktop.DBus.Peer.Ping'),
    (IBUS, '/org/freedesktop/IBus', 'org.freedesktop.IBus.Portal.CreateInputContext'),
    (IBUS, IBUS_IC, 'org.freedesktop.DBus.Properties.GetAll'),
    (IBUS, IBUS_IC, 'org.freedesktop.DBus.Properties.Set'),
    (IBUS, IBUS_IC, 'org.freedesktop.IBus.InputContext.SetCapabilities'),
    (IBUS, IBUS_IC, 'org.freedesktop.IBus.InputContext.FocusIn'),
    (IBUS, IBUS_IC, 'org.freedesktop.IBus.InputContext.ProcessKeyEvent'),
    (IBUS, IBUS_IC, 'org.freedesktop.IBus.Service.Destroy'),
    (FCITX, '/org/freedesktop/portal/inputmethod', 'org.fcitx.Fcitx.InputMethod1.Version'),
    (FCITX, '/org/freedesktop/portal/inputmethod', 'org.fcitx.Fcitx.InputMethod1.CreateInputContext'),
    (FCITX, FCITX_IC, 'org.freedesktop.DBus.Introspectable.Introspect'),
    (FCITX, FCITX_IC, 'org.fcitx.Fcitx.InputContext1.FocusIn'),
    (FCITX, FCITX_IC, 'org.fcitx.Fcitx.InputContext1.ProcessKeyEvent'),
]
# Around them the names stay closed: `Peer` only as `Ping` and only on the IBus main object, `Introspect` only on the Fcitx input contexts.
IM_CLOSED = [
    (IBUS, '/org/freedesktop/IBus', 'org.freedesktop.DBus.Peer.GetMachineId'),
    (IBUS, '/', 'org.freedesktop.DBus.Peer.Ping'),
    (IBUS, IBUS_IC, 'org.freedesktop.DBus.Peer.Ping'),
    (IBUS, '/org/freedesktop/IBus', 'org.freedesktop.DBus.Introspectable.Introspect'),
    (IBUS, '/org/freedesktop/IBus', 'org.freedesktop.IBus.GetAddress'),
    (FCITX, '/org/freedesktop/portal/inputmethod', 'org.freedesktop.DBus.Introspectable.Introspect'),
    (FCITX, '/', 'org.freedesktop.DBus.Peer.Ping'),
    (FCITX, FCITX_IC, 'org.freedesktop.DBus.Peer.GetMachineId'),
]


def input_method_start(sess, lab, pkg):
    """The start of the input method clients through a proxy with the product rules: every call of IM_START reaches the portal, every call
    of IM_CLOSED is refused. The portals are stand-ins of the fake backend that answer anything, so a refusal is the proxy's."""
    bus = proxy_for(sess, rules_of(lab, pkg), None, 'im')
    for dest, path, method in IM_START + IM_CLOSED:
        rc, direct = sess.call(dest, path, method)
        need(rc == 0 and 'reached' in direct, f'control: the stand-in of {dest} does not answer on the bus itself: {direct}')
    for dest, path, method in IM_START:
        rc, text = sess.call(dest, path, method, bus=bus)
        need(rc == 0 and 'reached' in text, f'the input method client cannot start: {dest} {path} {method} is refused: {text}')
    for dest, path, method in IM_CLOSED:
        rc, text = sess.call(dest, path, method, bus=bus)
        need(rc != 0 and 'reached' not in text and 'AccessDenied' in text, f'{dest} {path} {method} got through the proxy: {text}')
    print(f'input method start: {len(IM_START)} calls of the IBus and Fcitx clients reached the portals, {len(IM_CLOSED)} around them refused')


def main():
    why = dbus_lab.missing()
    if why:
        if dbus_lab.required():
            print(f'FAIL: the lab is required here (PANPAK_REQUIRE_LAB=1): {why}')
            sys.exit(1)
        isolation.skip(why)
    # `--input-methods`: only the start of the input method clients (input_method_start). It does not start the portal (the lab still
    # needs it installed).
    only_im = '--input-methods' in sys.argv[1:]
    args = [a for a in sys.argv[1:] if a != '--input-methods']
    work = Path(args[0]).resolve() if args else ROOT / ('target/dbus-filter-im-test' if only_im else 'target/dbus-filter-test')
    if work.exists():
        isolation.require_inside(work, work.parent, 'work')
        subprocess.run(['chmod', '-R', 'u+w', str(work)], check=True)
        isolation.safe_rmtree(work, work.parent)
    work.mkdir(parents=True)
    app_dirs.PROBE = PROBE
    lab = app_dirs.Lab(work)
    # The portal looks for `panpak.<id>.desktop` in the data folder of the app's user: the lab's home.
    sess = dbus_lab.Session(ROOT / 'tests', portal=not only_im, data_home=lab.home / '.local/share')
    try:
        # The lab's own buses are not used; its commands run in the private session.
        lab.env.update({k: sess.env[k] for k in ('XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS', 'XDG_CURRENT_DESKTOP')})
        if only_im:
            input_method_start(sess, lab, lab.pack(''))
        else:
            run_all(lab, sess, work)
    finally:
        sess.close()
        for p in (lab.bus, lab.sysbus):
            p.terminate()
        shutil.rmtree(lab.runtime, ignore_errors=True)


def fast_path(lab, sess):
    """Started the way a desktop does, the runtime may skip the scope of its own, but only when the desktop's unit is a
    scope that the portal reads as `panpak.<id>` (panpak-core/src/unitname.rs). GNOME's scope and a scope with no launcher
    word are reused: the app, the proxy and the stub are all in the desktop's scope. A service (`app-...@<n>.service`) is not
    reused, because a portal older than 1.21 may not read services: the runtime makes its own scope, as from a terminal,
    and the portal still knows `panpak.<id>`."""
    report_file = lab.home / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/report.txt'
    launcher = [*[f'{k}={v}' for k, v in lab.env.items()], str(lab.home / '.local/bin' / app_dirs.ID)]
    n = os.getpid()
    own = re.compile(rf'app-panpak\.{re.escape(app_dirs.ID)}-[0-9a-f]{{8}}\.scope')
    shapes = [
        (f'app-gnome-panpak.{app_dirs.ID}-{n}.scope', ['--scope'], True),
        (f'app-panpak.{app_dirs.ID}-{n}.scope', ['--scope'], True),
        (f'app-gnome-panpak.{app_dirs.ID}@{n}.service', ['--wait', '--collect'], False),
    ]
    def portal():
        return sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.GetNameOwner', 'org.freedesktop.portal.Desktop')

    # The portal of the system can end by itself in the middle (seen with the one of Ubuntu 24.04, tests/UNSTABLE.md): the bus starts another one and the call of the app is lost.
    # Then, and only then, the same start is done once more, in a unit with another name.
    shapes = [(unit.replace(str(n), f'{n}{again}'), how, reused, not again) for unit, how, reused in shapes for again in ('', '1')]
    done = set()
    for unit, how, reused, first in shapes:
        kind = unit.split(str(n))[0]
        if kind in done:
            continue
        before = portal()
        report_file.unlink(missing_ok=True)
        sess.log.write_text('')
        # systemd-run talks to the real user manager; the launcher gets the lab's environment.
        p = subprocess.run(['systemd-run', '--user', *how, '--quiet', f'--unit={unit}', 'env', '-i', *launcher], capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL,
                           env=USER_MANAGER)
        need(p.returncode == 0, f'fast path start in {unit} failed: {p.stderr}')
        rep = dict(l.partition('=')[::2] for l in report_file.read_text().splitlines())
        cg = rep.get('cgroup', '')
        if reused:
            need(cg == unit, f'desktop unit: the app is in {cg}, not in {unit}')
        else:
            need(own.fullmatch(cg), f'{unit}: the runtime should have made its own scope, the app is in {cg}')
        log = sess.log.read_text()
        if first and f'Inhibit app_id=panpak.{app_dirs.ID}' not in log and portal() != before:
            print(f'  {unit}: the portal of the system ended in the middle and another one was started: once more')
            continue
        done.add(kind)
        need(f'Inhibit app_id=panpak.{app_dirs.ID}' in log, f'{unit}: the portal does not know the app: {log!r}')
        print('  desktop unit', 'reused:' if reused else 'not reused, own scope made:', 'the app is in', cg, 'and the portal knows panpak.' + app_dirs.ID)


def desktop_moves(lab, sess):
    """What GNOME does from its menu: 30-50 ms after the start it moves the process it started (the stub) into a scope of its own,
    `app-gnome-<id>-<pid>.scope`, once. The runtime made its own scope with `Delegate=yes` and watches the first second: it brings the
    stub back, and the app stays one unit (PANPAK-FORMAT.md §9.5). A move into a unit that is not the app's is not fought: the app
    stays split and `panpak doctor` says so. Done here by hand, with the call GNOME makes (`StartTransientUnit` with `PIDs`)."""
    store = lab.home / '.local/share/panpak'
    split = isolation.app_runtime_dir(lab.env['XDG_RUNTIME_DIR'], app_dirs.ID) / 'scope-split'

    def stub_pid(app):
        """The process that was started, once it runs the stub: the launcher becomes it. Another process of the stub may be a helper that ends at once, and cannot be moved then."""
        for _ in range(4000):
            try:
                if os.readlink(f'/proc/{app.pid}/exe').startswith(str(store)):
                    return app.pid
            except OSError:
                pass
            time.sleep(0.0005)
        return None

    def unit_of(pid):
        try:
            return open(f'/proc/{pid}/cgroup').read().strip().split('/')[-1]
        except OSError:
            return None

    def tree(pid):
        out, todo = [], [pid]
        kids = {}
        for d in os.listdir('/proc'):
            if d.isdigit():
                try:
                    kids.setdefault(int(open(f'/proc/{d}/stat').read().rsplit(')', 1)[1].split()[1]), []).append(int(d))
                except (OSError, IndexError, ValueError):
                    pass
        while todo:
            q = todo.pop()
            out.append(q)
            todo += kids.get(q, [])
        return out

    for case in ('gnome', 'foreign'):
        split.unlink(missing_ok=True)
        app = subprocess.Popen([str(lab.home / '.local/bin' / app_dirs.ID), '--hold'], env=lab.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, stdin=subprocess.DEVNULL)
        try:
            stub = stub_pid(app)
            need(stub is not None, f'{case}: the stub was not seen')
            # The number is the one of the process, as GNOME does: a unit of an earlier start may still be there.
            target_unit = f'app-gnome-panpak.{app_dirs.ID}-{stub}.scope' if case == 'gnome' else f'panpak-test-foreign-{stub}.scope'
            # As GNOME: after the runtime made its scope (the order seen in 3 of 5 starts from the menu on 30/11).
            own = None
            for _ in range(2000):
                own = unit_of(stub)
                if own and own.startswith('app-panpak.'):
                    break
                time.sleep(0.0005)
            need(own and own.startswith('app-panpak.'), f'{case}: the stub did not make its scope: {own}')
            p = subprocess.run(['busctl', '--user', 'call', 'org.freedesktop.systemd1', '/org/freedesktop/systemd1', 'org.freedesktop.systemd1.Manager', 'StartTransientUnit',
                                'ssa(sv)a(sa(sv))', target_unit, 'fail', '1', 'PIDs', 'au', '1', str(stub), '0'], capture_output=True, text=True, timeout=10, env=USER_MANAGER)
            need(p.returncode == 0, f'{case}: the move by hand failed: {p.stderr}')
            # After the move, which must come within the first second of the start of the stub.
            d = subprocess.run(['systemctl', '--user', 'show', '-p', 'Delegate', '--value', own], capture_output=True, text=True, timeout=10, env=USER_MANAGER).stdout.strip()
            need(d == 'yes', f'{case}: the scope of the app is not delegated: Delegate={d!r}')
            time.sleep(1.2)
            units = {q: unit_of(q) for q in tree(stub)}
        finally:
            _, err = app.communicate(timeout=60)
        rep = dict(l.partition('=')[::2] for l in (store / 'userdata' / app_dirs.ID / '.local/share/report.txt').read_text().splitlines())
        need(rep.get('cgroup_write', '').startswith('denied'), f'{case}: the app could write the cgroup file system: {rep.get("cgroup_write")}')
        if case == 'gnome':
            need(set(units.values()) == {own}, f'gnome: the app is not one unit after the move: {units}')
            need(not split.exists(), f'gnome: the stub said the app is split: {split.read_text() if split.exists() else ""}')
            gone = subprocess.run(['systemctl', '--user', 'is-active', target_unit], capture_output=True, text=True, timeout=10, env=USER_MANAGER).stdout.strip()
            need(gone != 'active', f'gnome: the scope of the desktop is still active: {gone}')
            print('  desktop move: the stub came back,', len(units), 'processes in', own, '; the scope of the desktop is', gone)
        else:
            need(split.exists() and own in split.read_text(), f'foreign: no note of the split: {err!r}')
            need('two systemd units' in err, f'foreign: the stub did not say it: {err!r}')
            out = lab.cli('doctor', check=False).stdout
            need('registered it as two apps' in out, f'foreign: doctor does not say it: {out!r}')
            print('  move into another unit: not fought, written in', split.name, 'and said by doctor')
            subprocess.run(['systemctl', '--user', 'stop', target_unit], capture_output=True, timeout=10, env=USER_MANAGER)


def report(lab, args=()):
    rc, rep, err = lab.run(*args)
    need(rc == 0, f'the app failed: {err}')
    return rep


def run_all(lab, sess, work):
    # --- 1. the closed list, with and without the optional permissions
    plain = lab.pack('')
    # With every optional permission that opens a portal interface: notifications, and the camera (its rule is checked when the portal of this
    # machine exports Camera).
    both = lab.pack('[permissions]\nnotifications = true\ntray = true\ndevices = ["camera"]\ndbus_own = ["org.example.dirs.Second"]\n')
    closed_list(sess, lab, plain)
    closed_list(sess, lab, both)
    direct_checks(sess, lab, plain)
    input_method_start(sess, lab, plain)
    # --- 2. an app in the view
    need(lab.install('[permissions]\nnotifications = true\ndbus_own = ["org.example.dirs.Second"]\n').returncode == 0, 'install failed')
    sess.log.write_text('')
    rep = report(lab)
    pid = f'panpak.{app_dirs.ID}'
    env_bus = f'unix:path={sess.rt}/bus'
    for k, want in {'env_bus': env_bus, 'env_gtk_portal': '1', 'env_ibus_portal': '1', 'env_qt_theme': 'xdgdesktopportal', 'bus_socket': 'yes'}.items():
        need(rep.get(k) == want, f'{k}: {rep.get(k)!r}, wanted {want!r}')
    # Slow path: started from here (not in a scope that names the app), the stub makes its own scope and the app is in it.
    need(re.fullmatch(r'app-panpak\.org\.example\.dirs-[0-9a-f]{8}\.scope', rep.get('cgroup', '')), f'the app is not in its own scope: {rep.get("cgroup")}')
    need('uint32 1' in rep['settings'], f'portal settings: {rep["settings"]}')
    # The properties of an open interface (Settings) now reach the host (§9.5 rule *Properties*): the router forwards them and the portal answers the
    # version. Before, the proxy had no Properties rule and the call was refused.
    need(rep['properties'].startswith('ok'), f'portal properties of Settings should reach the host: {rep["properties"]}')
    names = rep['names']
    for bad in ('secrets', 'systemd1', 'gnome', 'kde', 'dconf', 'Documents'):
        need(bad not in names, f'ListNames shows {bad}: {names}')
    need('org.freedesktop.portal.Desktop' in names and 'org.freedesktop.Notifications' in names, f'ListNames: {names}')
    # 'registry': the app cannot register an identity (the router does, and refuses the app's own call). 'introspect': not in the rules.
    for k in ('location', 'registry', 'documents', 'introspect', 'secrets', 'systemd', 'talk_tray'):
        need(rep[k] == 'denied', f'{k}: {rep[k]}')
    for k in ('portal_notify', 'inhibit', 'old_notify'):
        need(rep[k].startswith('ok'), f'{k}: {rep[k]}')
    # Names: every name is the app's own on its private bus, whatever it is (even one of a desktop service: it only talks to itself) ...
    for k in ('own_self', 'own_other', 'own_notif', 'own_tray', 'own_declared'):
        need(rep[k].startswith('ok') and '(uint32 1,)' in rep[k], f'{k}: {rep[k]}')
    # ... and none of them is on the host bus, where the real owner of org.freedesktop.Notifications is still the desktop's.
    for name in (app_dirs.ID, 'org.example.notmine.Name', 'org.kde.StatusNotifierItem-2-1', 'org.example.dirs.Second'):
        rc, out = sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.GetNameOwner', name)
        need(rc != 0, f'{name} is owned on the host bus: {out}')
    log = sess.log.read_text()
    # Of the older service: its own notification is changed and closed; another number is made new, or refused. After the service started again the first change of an old one
    # fails and the next makes a new one (the numbers began again).
    need(rep['notes'] == 'True True denied ok True denied 1', f'the notifications of the app: {rep["notes"]}')
    made = [l for l in log.splitlines() if l.startswith('note ')]
    need([l.split(' is=')[0] for l in made[:2]] == ['note one replaces=0', 'note other replaces=0'] and sum('close=' in l for l in made) == 1 and made[-1] == 'note later replaces=0 is=1', f'the notification service got {made}')
    need(f'AddNotification app_id={pid} id=n1' in log, f'the portal did not know the app as {pid}: {log!r}')
    need(f'Inhibit app_id={pid}' in log, f'inhibit identity: {log!r}')
    need(rep['doc_dir'] == 'empty', f'document folder: {rep["doc_dir"]}')
    fast_path(lab, sess)
    desktop_moves(lab, sess)
    print('app in the view: scope, identity', pid, ', settings, refusals, own names: ok')
    # --- 3. without the permission: no notification, no declared name
    need(lab.install('').returncode == 0, 'install failed')
    rep = report(lab)
    for k in ('portal_notify', 'old_notify', 'notes'):
        need(rep[k] == 'denied', f'without the permission {k}: {rep[k]}')
    need('org.freedesktop.Notifications' not in rep['names'], f'the notification service is visible without the permission: {rep["names"]}')
    need(rep['inhibit'].startswith('ok') and rep['own_self'].startswith('ok'), 'base rules lost')
    print('without the permissions: notification refused, base rules kept: ok')
    data = lab.home / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share'
    # --- 3b. the tray: only the watcher; no item name is owned (the icon is registered with the unique name)
    need(lab.install('[permissions]\ntray = true\n').returncode == 0, 'install failed')
    rep = report(lab)
    need(rep['talk_tray'].startswith('ok'), f'tray: {rep["talk_tray"]}')
    rc, out = sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.GetNameOwner', 'org.kde.StatusNotifierItem-2-1')
    need(rc != 0, f'the tray permission gave an item name on the host bus: {out}')
    need(rep['portal_notify'] == 'denied', 'tray permission opened the notifications')
    print('tray permission: the watcher is reachable, no item name is on the host bus, other rules unchanged: ok')
    need(lab.install('').returncode == 0, 'install failed')
    # --- 4. single instance across two starts
    first = subprocess.Popen([str(lab.home / '.local/bin' / app_dirs.ID), '--hold-name'], env=lab.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(200):
            if (data / 'name-held').exists():
                break
            time.sleep(0.1)
        need((data / 'name-held').exists(), 'the first copy never held the name')
        # The name is on the app's private bus, not on the host's; the second copy is a second launch, which reaches the first through the router that
        # both share. With one router for each launch this fails (the second launch gets ServiceUnknown): that is the control of this test.
        rc, out = sess.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.GetNameOwner', app_dirs.ID)
        need(rc != 0, f'the app holds its id on the host bus: {out}')
        second = report(lab, ['--ping-first'])
        need(second['ping_first'].startswith('ok'), f'the second launch cannot reach the first: {second["ping_first"]}')
        print('single instance: the second launch reaches the first through the router of the app (and the id is not on the host bus): ok')
    finally:
        (data / 'name-release').write_text('x')
        first.wait(timeout=60)
        for f in ('name-held', 'name-release'):
            (data / f).unlink(missing_ok=True)
    # --- 5. the theme changes while the app runs: the signal crosses the proxy
    (data / 'watching').unlink(missing_ok=True)
    watcher = subprocess.Popen([str(lab.home / '.local/bin' / app_dirs.ID), '--watch-theme'], env=lab.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(200):
            if (data / 'watching').exists():
                break
            time.sleep(0.1)
        need((data / 'watching').exists(), 'the app never started to watch')
        time.sleep(1)
        rc, text = sess.call('org.freedesktop.impl.portal.desktop.fake', '/test/fake', 'test.Fake.SetColorScheme', 'uint32 2')
        need(rc == 0, f'cannot change the theme: {text}')
        watcher.wait(timeout=60)
    finally:
        (data / 'watching').unlink(missing_ok=True)
    changed = (lab.home / f'.local/share/panpak/userdata/{app_dirs.ID}/.local/share/report.txt').read_text()
    need('setting_changed=' in changed and 'none' not in changed.split('setting_changed=')[1].splitlines()[0], f'the app did not see the theme change: {changed[-300:]}')
    print('theme change: the app sees SettingChanged through the proxy: ok')
    print('all D-Bus filter tests passed')


if __name__ == '__main__':
    main()
