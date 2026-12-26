// SPDX-License-Identifier: MIT OR Apache-2.0
//! The permissions that the portals keep by the id of an app (notifications, camera, background, screenshot, screen cast...), in the permission store of the session.
//!
//! They are of the app that had the id when the person gave them. Before the name of an app on the desktop goes to another owner they go away: else that one would have them without a
//! question (PANPAK-FORMAT.md 6.11). They stay at a removal, as the data do.
use crate::dbus::{Connection, DbusError, Value};
use anyhow::Result;

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

/// The entries that the portals make with a name that is always the same.
const FIXED: [(&str, &str); 11] = [
    ("notifications", "notification"),
    ("background", "background"),
    ("devices", "camera"),
    ("devices", "microphone"),
    ("devices", "speakers"),
    ("location", "location"),
    ("screenshot", "screenshot"),
    ("wallpaper", "wallpaper"),
    ("inhibit", "inhibit"),
    ("gamemode", "gamemode"),
    ("realtime", "realtime"),
];
/// The tables whose entries have names of their own (a session of a screen cast, a kind of address).
const LISTED: [&str; 4] = [
    "screencast",
    "remote-desktop",
    "desktop-used-apps",
    "clipboard",
];

fn call(conn: &mut Connection, method: &str, args: Vec<Value>) -> Result<Vec<Value>> {
    conn.call(STORE, PATH, STORE, method, args, vec![])
        .map(|r| r.body)
}

fn named(e: &anyhow::Error, ends: &[&str]) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<DbusError>()
            .is_some_and(|d| ends.iter().any(|n| d.name.ends_with(n)))
    })
}

/// The files where the permission store keeps its tables: `$XDG_DATA_HOME/flatpak/db/`, with every name of an app written out.
fn mentioned(app: &str) -> bool {
    let Some(dir) = dirs::data_dir().map(|d| d.join("flatpak").join("db")) else {
        return true;
    };
    let list = match std::fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
        Ok(l) => l,
    };
    // Every string ends with a zero byte there. What is before the name says nothing: a type letter, a length, the end of a value. A longer name with the same end counts too: then
    // the store is asked, and has nothing to take away.
    let mut name = app.as_bytes().to_vec();
    name.push(0);
    list.into_iter().any(|e| {
        let Ok(bytes) = e.and_then(|e| std::fs::read(e.path())) else {
            return true;
        };
        bytes.windows(name.len()).any(|w| w == name)
    })
}

/// Take away every permission of `app` (`panpak.<id>`), when the store has any. An error when it has and they cannot be taken away, also because there is no session bus: they are on
/// the disk, and would be there at the next session.
pub fn clear(app: &str) -> Result<()> {
    if !mentioned(app) {
        return Ok(());
    }
    let mut conn = Connection::session(std::time::Duration::from_secs(10))?;
    crate::docshare::revoke_app(&mut conn, app, false).or_else(|e| {
        if named(&e, &["ServiceUnknown", "NameHasNoOwner"]) {
            Ok(0)
        } else {
            Err(e)
        }
    })?;
    forget(&mut conn, app)
}

fn forget(conn: &mut Connection, app: &str) -> Result<()> {
    let mut entries: Vec<(String, String)> = FIXED
        .iter()
        .map(|(t, i)| (t.to_string(), i.to_string()))
        .collect();
    for table in LISTED {
        match call(conn, "List", vec![Value::str(table)]) {
            Ok(body) => {
                if let Some(Value::Array(_, ids)) = body.first() {
                    entries.extend(ids.iter().filter_map(|v| match v {
                        Value::Str(s) => Some((table.to_string(), s.to_string())),
                        _ => None,
                    }));
                }
            }
            // No such table, or a permission store from before the method: these entries hold a token of a session, not a yes that another app could use.
            Err(e) if named(&e, &["NotFound", "UnknownMethod"]) => {}
            Err(e) => return Err(e),
        }
    }
    for (table, id) in entries {
        match call(
            conn,
            "DeletePermission",
            vec![Value::str(&table), Value::str(&id), Value::str(app)],
        ) {
            Ok(_) => {}
            Err(e) if named(&e, &["NotFound"]) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
