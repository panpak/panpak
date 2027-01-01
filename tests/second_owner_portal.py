#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""What the portals keep for an app belongs to its owner, not to its id (PANPAK-FORMAT.md 6.11): with the real permission store and document portal on a private bus.

  1. a removal takes away what was allowed to the app, also when the data stay; the one of the second owner of an id, with and without its data, takes away the documents and the permissions of that one only: the documents and the permissions of the first owner stay;
  2. once the first owner is gone with its data, its name on the desktop goes to the next one without any document or permission;
  3. data of nobody that a person gives to an app come without what was allowed on the desktop to the app before;
  4. what a drag gave for one session goes too, although it is in no table; and a store that cannot write its file is an error, at the second try as at the first;
  5. when the store still names the app after it was told to forget it, a removal says so, the data are not given and the name is not used again.

The tables are the ones that are on the disk: the shortcuts of GNOME, which writes the name with `.desktop`, and one that Panpak has never heard of.
"""
import os
from pathlib import Path
import signal
import sys
import tempfile
import time

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import dbus_lab  # noqa: E402
from data_owner import BIN, ID, nothing_runs  # noqa: E402
from second_owner import Two  # noqa: E402

STORE = 'org.freedesktop.impl.portal.PermissionStore'
DOCS = 'org.freedesktop.portal.Documents'
ENTRIES = (('devices', 'camera', ''), ('notifications', 'notification', ''), ('screencast', 'a-token', ''), ('gnome', 'shortcuts-inhibitor', '.desktop'), ('made-tomorrow', 'any', ''))


def deaf_store():
    """A permission store that says yes to every deletion and forgets nothing (`second_owner_portal.py --deaf-store NAME ADDRESS`)."""
    from gi.repository import Gio, GLib
    xml = ('<node><interface name="%s"><method name="List"><arg type="s" direction="in"/><arg type="as" direction="out"/></method>'
           '<method name="Lookup"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sas}" direction="out"/><arg type="v" direction="out"/></method>'
           '<method name="DeletePermission"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/></method></interface></node>') % STORE
    said = {'List': GLib.Variant('(as)', (['any'],)), 'Lookup': GLib.Variant('(a{sas}v)', ({sys.argv[2]: ['yes']}, GLib.Variant('y', 0))), 'DeletePermission': None}
    iface = Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0]
    bus = Gio.DBusConnection.new_for_address_sync(sys.argv[3], Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
    bus.register_object('/org/freedesktop/impl/portal/PermissionStore', iface, lambda *a: a[6].return_value(said[a[4]]), None, None)
    Gio.bus_own_name_on_connection(bus, STORE, Gio.BusNameOwnerFlags.NONE, None, None)
    # Stopped as a program that ends by itself, so that its runtime folder goes (tests/isolation.py).
    loop = GLib.MainLoop()
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, loop.quit)
    loop.run()


def main():
    why = dbus_lab.missing() or next((f'{p} not found' for p in ('/usr/libexec/xdg-permission-store', '/usr/libexec/xdg-document-portal') if not Path(p).exists()), None)
    if why:
        if dbus_lab.required():
            sys.exit(f'FAIL: {why}')
        isolation.skip(why)
    with tempfile.TemporaryDirectory(prefix='panpak-portal-owner-') as tmp:
        tmp = Path(tmp)
        isolation.require_isolated_home(tmp, tmp)
        session = dbus_lab.Session(ROOT / 'tests', portal=False, data_home=tmp / 'data', fake=False)
        try:
            lab = Two(tmp, session.rt)
            lab.env['DBUS_SESSION_BUS_ADDRESS'] = session.addr
            scenario(lab, session)
            nothing_runs(lab)
        finally:
            session.close()
        (tmp / 'deaf').mkdir()
        session = dbus_lab.Session(ROOT / 'tests', portal=False, data_home=tmp / 'deaf/data', fake=False)
        try:
            lab = Two(tmp / 'deaf', session.rt)
            lab.env['DBUS_SESSION_BUS_ADDRESS'] = session.addr
            forgets_nothing(lab, session)
        finally:
            session.close()
    print('second owner, portals PASS')


def scenario(lab, session):
    from gi.repository import Gio, GLib
    bus = Gio.DBusConnection.new_for_address_sync(session.addr, Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)

    def store(method, *args):
        rc, out = session.call(STORE, '/org/freedesktop/impl/portal/PermissionStore', f'{STORE}.{method}', *args)
        assert rc == 0 or 'NotFound' in out, out
        return out

    def allow(app):
        # Between other apps, as on a real desktop: what stands before a name in the files of the store depends on them.
        for table, entry, end in ENTRIES:
            for name in ('org.example.a-name-of-a-length-that-ends-in-a-digit', app + end, 'snap.zebra', f'x.{app}{end}'):
                store('SetPermission', table, 'true', entry, name, "['yes']")

    def allowed(app):
        return sum(f"'{app}{end}'" in store('Lookup', t, e) for t, e, end in ENTRIES)

    def give(app, name, persistent=True):
        f = lab.tmp / name
        f.write_text(name)
        fds = Gio.UnixFDList.new()
        fd = os.open(f, os.O_PATH | os.O_CLOEXEC)
        fds.append(fd)
        os.close(fd)
        reply, _ = bus.call_with_unix_fd_list_sync(DOCS, '/org/freedesktop/portal/documents', DOCS, 'Add', GLib.Variant('(hbb)', (0, False, persistent)), None, 0, 10000, fds, None)
        doc = reply.unpack()[0]
        bus.call_sync(DOCS, '/org/freedesktop/portal/documents', DOCS, 'GrantPermissions', GLib.Variant('(ssas)', (doc, app, ['read'])), None, 0, 10000, None)

    def documents(app):
        return len(bus.call_sync(DOCS, '/org/freedesktop/portal/documents', DOCS, 'List', GLib.Variant('(s)', (app,)), None, 0, 10000, None).unpack()[0])

    a1, b1 = lab.pack('A1', 'a', 1), lab.pack('B1', 'b', 1)
    first = f'panpak.{ID}'
    lab.install(a1)
    lab.start()
    allow(first)
    lab.cli('remove', '--yes', ID)
    assert allowed(first) == 0 and lab.spaces() == [ID], 'a removal that keeps the data keeps what was allowed'
    assert allowed(f'x.{first}') == len(ENTRIES), 'an app with a longer name lost what it was allowed'
    # As a Panpak from before left it.
    allow(first)
    give(first, 'of-a')
    for purge in ([], ['--purge-data']):
        lab.install(b1)
        lab.start()
        tag = lab.trust()['space'].split('@')[1]
        second = f'panpak_{tag}.{ID}'
        allow(second)
        give(second, f'of-b{len(purge)}')
        assert (documents(first), documents(second)) == (1, 1)
        lab.cli('remove', '--yes', *purge, ID)
        assert (documents(first), documents(second), allowed(first), allowed(second)) == (1, 0, len(ENTRIES), 0), (purge, documents(first), documents(second), allowed(first), allowed(second))
    # Its only document and its permissions go together: the document portal writes its table later than it answers.
    lab.scratch()
    for n in range(5):
        lab.install(a1)
        lab.start()
        allow(first)
        give(first, f'only-{n}')
        p = lab.cli('remove', '--yes', '--purge-data', ID)
        assert 'could be taken back' not in p.stdout and 'what your desktop remembered that it may do' in p.stdout and (documents(first), allowed(first)) == (0, 0), (n, p.stdout + p.stderr)
    # A table that names only an app with a longer name is nothing of this one.
    lab.install(a1)
    p = lab.cli('remove', '--yes', ID)
    assert 'your desktop' not in p.stdout, p.stdout
    # Not certain whose they are: they stay, and it is said.
    lab.install(a1)
    allow(first)
    (lab.app / 'trust').write_text('broken')
    p = lab.cli('remove', '--yes', ID)
    assert 'it is not certain that it is of this app' in p.stdout and allowed(first) == len(ENTRIES) and not (lab.app / 'current').exists(), p.stdout + p.stderr
    print('  1. a removal takes back what was allowed, also when the data stay; the one of the second owner takes nothing of the first one PASS')

    lab.scratch()
    p = lab.run(b1)
    assert 'B1 finds: \n' in p.stdout and lab.spaces() == [ID], (lab.spaces(), p.stderr)
    assert (documents(first), allowed(first)) == (0, 0), 'the next owner of the name has what was allowed to the one before'
    assert allowed(f'x.{first}') == len(ENTRIES), 'an app with a longer name lost what it was allowed'
    print('  2. a name on the desktop goes to its next owner with nothing PASS')

    lab.scratch()
    allow(first)
    give(first, 'of-nobody')
    (lab.data / '.config').mkdir(parents=True)
    (lab.data / '.config/labels').write_text('X\n')
    lab.install(b1, '--use-existing-data')
    assert lab.trust()['space'] == ID and lab.labels(ID) == ['X'] and (documents(first), allowed(first)) == (0, 0)
    print('  3. data that a person gives come without what the app before was allowed PASS')

    for others in (False, True):
        lab.scratch()
        give(first, f'of-a-drag{others}', persistent=False)
        if others:
            allow(first)
        assert documents(first) == 1
        lab.run(b1)
        assert lab.spaces() == [ID] and (documents(first), allowed(first)) == (0, 0), (others, lab.spaces(), documents(first))

    db = Path(session.env['XDG_DATA_HOME']) / 'flatpak/db'
    # The store of xdg-desktop-portal 1.18.4 (Ubuntu 24.04) frees the error of a write twice, and ends by itself at a later call: then this is what the message says.
    ended = 'disconnected from message bus without replying'
    # A name may stay in a file of the store with an empty list, which allows nothing (the store itself does not show it): what counts is the name with the right after it.
    for table, right in (('only-here', b'yes'), ('documents', b'read')):
        lab.scratch()
        if table == 'documents':
            give(f'{first}.desktop', 'of-another-app')
            give(first, 'of-a-full-disk')
        else:
            store('SetPermission', table, 'true', 'any', first, "['yes']")
        (lab.data / '.config').mkdir(parents=True)
        (lab.data / '.config/labels').write_text('X\n')

        def on_disk():
            return first.encode() + b'\0' + right in (db / table).read_bytes()
        for _ in range(100):   # the document portal does not wait for the store
            if on_disk():
                break
            time.sleep(0.05)
        assert on_disk(), table
        (db / table).chmod(0o444)
        db.chmod(0o555)
        for n in (1, 2):
            p = lab.install(b1, '--use-existing-data', ok=False)
            assert 'PANPAK-E2013' in p.stderr and ('`' + table + '`' in p.stderr or ended in p.stderr) and not (lab.app / 'current').exists() and on_disk(), (table, n, p.stdout + p.stderr)
        db.chmod(0o755)
        (db / table).chmod(0o644)
        p = lab.install(b1, '--use-existing-data', ok=None)
        if ended in p.stderr:   # the store that was already broken ends at this call; the next one has a new store
            p = lab.install(b1, '--use-existing-data', ok=None)
        assert p.returncode == 0 and not on_disk() and lab.labels(ID) == ['X'], (table, p.stdout + p.stderr)
    assert f'{first}.desktop'.encode() + b'\0read' in (db / 'documents').read_bytes(), 'the documents of the app `<id>.desktop` went with those of `<id>`'

    # Another data folder on the same desktop, as in a trial by hand: the app of every day keeps its documents.
    lab.scratch()
    give(first, 'of-every-day')
    here, lab.env = lab.env, dict(lab.env, XDG_DATA_HOME=str(lab.tmp / 'away'))
    lab.cli('install', '--yes', '--trust-first-key', '--runtime', BIN / 'panpak-stub', b1)
    lab.env = here
    assert (lab.tmp / 'away/panpak/apps' / ID / 'current').exists() and documents(first) == 1, 'an install in another data folder took the documents'
    print('  4. the documents of a drag go; a store that cannot write is an error each time; another data folder takes nothing PASS')


def forgets_nothing(lab, session):
    first = f'panpak.{ID}'
    session._spawn([sys.executable, __file__, '--deaf-store', first, session.addr])
    for _ in range(100):
        if 'true' in session.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus.NameHasOwner', STORE)[1]:
            break
        time.sleep(0.05)
    db = Path(session.env['XDG_DATA_HOME']) / 'flatpak/db'
    db.mkdir(parents=True)
    b1 = lab.pack('B1', 'b', 1)
    lab.install(b1)
    assert lab.trust()['space'] == ID
    (db / 'made-tomorrow').write_bytes(first.encode() + b'\0')
    # The app goes all the same, and the person reads that the desktop did not forget.
    p = lab.cli('remove', '--yes', ID)
    assert 'not all of it could be taken back (`made-tomorrow`' in p.stdout and 'is still there after it was taken away' in p.stdout and not (lab.app / 'current').exists(), p.stdout + p.stderr
    lab.scratch()
    (lab.data / '.config').mkdir(parents=True)
    (lab.data / '.config/labels').write_text('X\n')
    p = lab.install(b1, '--use-existing-data', ok=False)
    assert 'PANPAK-E2013' in p.stderr and 'is still there after it was taken away' in p.stderr and not (lab.app / 'current').exists(), p.stdout + p.stderr
    assert (lab.data / '.config/labels').read_text() == 'X\n', 'the data changed'
    lab.scratch()
    lab.install(b1)
    assert lab.trust()['space'].startswith(f'{ID}@'), lab.trust()
    print('  5. a store that still names the app: a removal says it, the data are not given, the name is not used again PASS')


if __name__ == '__main__':
    deaf_store() if sys.argv[1:2] == ['--deaf-store'] else main()
