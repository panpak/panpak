#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""What the portals keep for an app belongs to its owner, not to its id (PANPAK-FORMAT.md 6.11): with the real permission store and document portal on a private bus.

  1. the removal of the second owner of an id, with and without its data, takes away the documents of that one only: the documents and the permissions of the first owner stay;
  2. once the first owner is gone with its data, its name on the desktop goes to the next one without any document or permission;
  3. data of nobody that a person gives to an app come without what was allowed on the desktop to the app before.
"""
import os
from pathlib import Path
import sys
import tempfile

import isolation

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tests'))
import dbus_lab  # noqa: E402
from data_owner import ID, nothing_runs  # noqa: E402
from second_owner import Two  # noqa: E402

STORE = 'org.freedesktop.impl.portal.PermissionStore'
DOCS = 'org.freedesktop.portal.Documents'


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
        for table, entry in (('devices', 'camera'), ('notifications', 'notification'), ('screencast', 'a-token')):
            for name in ('org.example.a-name-of-a-length-that-ends-in-a-digit', app, 'snap.zebra'):
                store('SetPermission', table, 'true', entry, name, "['yes']")

    def allowed(app):
        return sum(f"'{app}'" in store('Lookup', t, e) for t, e in (('devices', 'camera'), ('notifications', 'notification'), ('screencast', 'a-token')))

    def give(app, name):
        f = lab.tmp / name
        f.write_text(name)
        fds = Gio.UnixFDList.new()
        fd = os.open(f, os.O_PATH | os.O_CLOEXEC)
        fds.append(fd)
        os.close(fd)
        reply, _ = bus.call_with_unix_fd_list_sync(DOCS, '/org/freedesktop/portal/documents', DOCS, 'Add', GLib.Variant('(hbb)', (0, False, True)), None, 0, 10000, fds, None)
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
    assert allowed(first) == 3, 'a removal that keeps the data keeps what was allowed with them'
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
        assert (documents(first), documents(second), allowed(first)) == (1, 0, 3), (purge, documents(first), documents(second), allowed(first))
    print('  1. the removal of the second owner leaves the documents and the permissions of the first one PASS')

    lab.scratch()
    p = lab.run(b1)
    assert 'B1 finds: \n' in p.stdout and lab.spaces() == [ID], (lab.spaces(), p.stderr)
    assert (documents(first), allowed(first)) == (0, 0), 'the next owner of the name has what was allowed to the one before'
    print('  2. a name on the desktop goes to its next owner with nothing PASS')

    lab.scratch()
    allow(first)
    give(first, 'of-nobody')
    (lab.data / '.config').mkdir(parents=True)
    (lab.data / '.config/labels').write_text('X\n')
    lab.install(b1, '--use-existing-data')
    assert lab.trust()['space'] == ID and lab.labels(ID) == ['X'] and (documents(first), allowed(first)) == (0, 0)
    print('  3. data that a person gives come without what the app before was allowed PASS')


if __name__ == '__main__':
    main()
