#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""A fake portal backend for tests/dbus_filter.py: no display, no desktop. It owns
org.freedesktop.impl.portal.desktop.fake on the session bus it is started on and implements the
backend side of Settings, Notification and Inhibit. Every call it gets is appended to the log
file (argv[1]) so that a test can see what reached it, with the application id the portal passed.

Control: the method test.Fake.SetColorScheme(u) on /test/fake changes the color scheme and emits
SettingChanged, as a desktop would when the user switches the theme.
"""
import sys

import gi

gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib  # noqa: E402

LOG = sys.argv[1]
scheme = [1]  # 1 = prefer dark


def log(line):
    with open(LOG, 'a') as f:
        f.write(line + '\n')


XML = '''<node>
 <interface name="org.freedesktop.impl.portal.Settings">
  <property name="version" type="u" access="read"/>
  <method name="ReadAll"><arg type="as" direction="in"/><arg type="a{sa{sv}}" direction="out"/></method>
  <method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
  <signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
 </interface>
 <interface name="org.freedesktop.impl.portal.Notification">
  <property name="version" type="u" access="read"/>
  <property name="SupportedOptions" type="a{sv}" access="read"/>
  <method name="AddNotification"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/></method>
  <method name="RemoveNotification"><arg type="s" direction="in"/><arg type="s" direction="in"/></method>
  <signal name="ActionInvoked"><arg type="s"/><arg type="s"/><arg type="s"/><arg type="av"/></signal>
 </interface>
 <interface name="org.freedesktop.impl.portal.Inhibit">
  <property name="version" type="u" access="read"/>
  <method name="Inhibit"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="a{sv}" direction="in"/></method>
  <method name="CreateMonitor"><arg type="o" direction="in"/><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="u" direction="out"/></method>
 </interface>
 <interface name="org.freedesktop.impl.portal.FileChooser">
  <property name="version" type="u" access="read"/>
  <method name="OpenFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
  <method name="SaveFile"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="u" direction="out"/><arg type="a{sv}" direction="out"/></method>
 </interface>
 <interface name="org.freedesktop.impl.portal.Request">
  <method name="Close"/>
 </interface>
 <interface name="org.freedesktop.impl.portal.Session">
  <method name="Close"/>
  <property name="version" type="u" access="read"/>
 </interface>
 <interface name="test.Fake">
  <method name="SetColorScheme"><arg type="u" direction="in"/></method>
 </interface>
</node>'''

# Services of the session that an app must never reach. The fake owns their names and answers any
# call with "reached", so a refusal cannot be mistaken for a service that is not there.
DECOYS = ['org.freedesktop.secrets', 'org.freedesktop.systemd1', 'org.freedesktop.Notifications', 'org.gnome.keyring', 'ca.desrt.dconf',
          'org.gnome.Shell', 'org.kde.StatusNotifierWatcher', 'org.a11y.Bus', 'org.freedesktop.login1', 'org.freedesktop.PolicyKit1']
# The two input method portals, which an app may reach on some of their objects (PANPAK-FORMAT.md §9.5 list 1). The fake stands in for
# them the same way, so that a test sees which of the clients' calls cross the proxy and which are refused.
STAND_INS = ['org.freedesktop.portal.IBus', 'org.freedesktop.portal.Fcitx']
filtered = [False]
# The notification service is on a connection of its own, so that it can start again under another unique name; its numbers then begin again.
NOTES = 'org.freedesktop.Notifications'
notes = {'conn': None, 'last': 0}


def serve_notes():
    if notes['conn']:
        notes['conn'].close_sync(None)
    c = Gio.DBusConnection.new_for_address_sync(
        Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION, None),
        Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
    notes.update(conn=c, last=0)
    c.add_filter(decoy_filter)
    c.call_sync('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'RequestName', GLib.Variant('(su)', (NOTES, 4)), None, 0, -1, None)
    return False


def note_reply(message):
    """What a service that lets any client reach any number answers; `None` for a call that is not one of the two."""
    body = message.get_body()
    kind = (message.get_member(), body.get_type_string() if body else '')
    if kind == ('Notify', '(susssasa{sv}i)'):
        n, title = body.unpack()[1], body.unpack()[3]
        if n == 0:
            notes['last'] += 1
            n = notes['last']
        log(f'note {title} replaces={body.unpack()[1]} is={n}')
        if title == 'restart':
            GLib.timeout_add(200, serve_notes)
        return GLib.Variant('(u)', (n,))
    if kind == ('CloseNotification', '(u)'):
        log(f'note close={body.unpack()[0]}')
        return GLib.Variant('()', ())
    return None


def decoy_filter(conn, message, incoming):
    if incoming and message.get_message_type() == Gio.DBusMessageType.METHOD_CALL and (
            message.get_destination() in DECOYS + STAND_INS or message.get_member() in ('Notify', 'CloseNotification')):
        log(f'decoy {message.get_destination()} {message.get_interface()}.{message.get_member()}')
        reply = Gio.DBusMessage.new_method_reply(message)
        reply.set_body(note_reply(message) or GLib.Variant('(s)', ('reached',)))
        conn.send_message(reply, Gio.DBusSendMessageFlags.NONE)
        return None
    return message


def method_call(conn, sender, path, iface, method, params, inv):
    a = params.unpack()
    if iface == 'org.freedesktop.impl.portal.Settings':
        if method == 'ReadAll':
            inv.return_value(GLib.Variant('(a{sa{sv}})', ({'org.freedesktop.appearance': {'color-scheme': GLib.Variant('u', scheme[0])}},)))
        elif method == 'Read':
            if a == ('org.freedesktop.appearance', 'color-scheme'):
                inv.return_value(GLib.Variant('(v)', (GLib.Variant('u', scheme[0]),)))
            else:
                inv.return_dbus_error('org.freedesktop.portal.Error.NotFound', 'no such setting')
    elif iface == 'org.freedesktop.impl.portal.Notification':
        log(f'{method} app_id={a[0]} id={a[1]}')
        inv.return_value(None)
    elif iface == 'org.freedesktop.impl.portal.Inhibit':
        log(f'{method} app_id={a[1] if method == "Inhibit" else a[2]}')
        inv.return_value(GLib.Variant('(u)', (0,)) if method == 'CreateMonitor' else None)
    elif iface == 'org.freedesktop.impl.portal.FileChooser':
        # The user's choice is scripted: the file `<log>.chooser` holds the addresses (one per line); an empty or missing file is a dialog the user closed.
        folder = bytes(a[4]['current_folder']).rstrip(b'\0').decode(errors='replace') if 'current_folder' in a[4] else '-'
        log(f'{method} app_id={a[1]} parent={a[2]} keys={",".join(sorted(a[4]))} folder={folder}')
        try:
            uris = [u for u in open(LOG + '.chooser').read().split() if u]
        except OSError:
            uris = []
        if uris:
            inv.return_value(GLib.Variant('(ua{sv})', (0, {'uris': GLib.Variant('as', uris)})))
        else:
            inv.return_value(GLib.Variant('(ua{sv})', (1, {})))
    elif iface == 'test.Fake':
        scheme[0] = a[0]
        conn.emit_signal(None, '/org/freedesktop/portal/desktop', 'org.freedesktop.impl.portal.Settings', 'SettingChanged',
                         GLib.Variant('(ssv)', ('org.freedesktop.appearance', 'color-scheme', GLib.Variant('u', scheme[0]))))
        inv.return_value(None)
    else:
        inv.return_value(None)


def get_prop(conn, sender, path, iface, prop):
    if prop == 'version':
        return GLib.Variant('u', 2)
    if prop == 'SupportedOptions':
        return GLib.Variant('a{sv}', {})
    return None


def on_bus(conn, name):
    if not filtered[0]:
        filtered[0] = True
        conn.add_filter(decoy_filter)
    if name != 'org.freedesktop.impl.portal.desktop.fake':
        return
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    for i in node.interfaces:
        for p in ('/org/freedesktop/portal/desktop', '/test/fake'):
            if (i.name == 'test.Fake') != (p == '/test/fake'):
                continue
            conn.register_object(p, i, method_call, get_prop, None)


loop = GLib.MainLoop()
Gio.bus_own_name(Gio.BusType.SESSION, 'org.freedesktop.impl.portal.desktop.fake', Gio.BusNameOwnerFlags.NONE, on_bus, lambda c, n: log('ready'), lambda c, n: loop.quit())
serve_notes()
for n in [d for d in DECOYS if d != NOTES] + STAND_INS:
    Gio.bus_own_name(Gio.BusType.SESSION, n, Gio.BusNameOwnerFlags.NONE, on_bus, None, None)
loop.run()
