// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the desktop keeps by the id of an app (notifications, camera, screen cast, shortcuts...), in the permission store of the session.
//!
//! It is of the app that had the id when the person gave it. Before the name of an app on the desktop goes to another owner it goes away: else that one would have it without a
//! question (PANPAK-FORMAT.md 6.11). A removal takes it back too, also when the data stay ([`take_back`]): an app that is installed again asks again.
//!
//! The tables are those that are there, never a list of our own: the portals and the desktops add new ones.
use crate::dbus::{Connection, DbusError, Value};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";
const DOCUMENTS: &str = "org.freedesktop.portal.Documents";

fn call(conn: &mut Connection, method: &str, args: Vec<Value>) -> Result<Vec<Value>> {
    conn.call(STORE, PATH, STORE, method, args, vec![])
        .map(|r| r.body)
}

/// The tables of the permission store in `dir` whose file names one of `names`; one that cannot be read counts. Each table is a file, with every name of an app written out.
fn tables(dir: &Path, names: &[String]) -> Result<Vec<String>> {
    let list = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r.with_context(|| format!("read {}", dir.display()))?,
    };
    // Every string ends with a zero byte there. What is before the name says nothing: a type letter, a length, the end of a value. A longer name with the same end counts too: then
    // the store is asked, and has nothing to take away.
    let ends: Vec<Vec<u8>> = names
        .iter()
        .map(|n| [n.as_bytes(), b"\0"].concat())
        .collect();
    let mut found = Vec::new();
    for e in list {
        let e = e.with_context(|| format!("read {}", dir.display()))?;
        // A name with a dot in front is a file that was never finished, not a table.
        let Some(table) = e
            .file_name()
            .to_str()
            .filter(|n| !n.starts_with('.'))
            .map(String::from)
        else {
            continue;
        };
        // Only a file can be a table; one that is there and cannot be read may name the app.
        match std::fs::metadata(e.path()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) if !m.is_file() => continue,
            _ => {}
        }
        let bytes = std::fs::read(e.path());
        if bytes.map_or(true, |b| {
            ends.iter().any(|n| b.windows(n.len()).any(|w| w == n))
        }) {
            found.push(table);
        }
    }
    found.sort();
    Ok(found)
}

/// Take away everything that the desktop keeps for `app` (`panpak.<id>`), and look again. An error when something is left or the store cannot say, also because there is no session bus:
/// it is on the disk, and would be there at the next session.
pub fn clear(app: &str) -> Result<()> {
    let (dir, names) = (folder()?, names(app));
    let tables = tables(&dir, &names)?;
    let mut conn = match Connection::session(std::time::Duration::from_secs(10)) {
        Err(_) if tables.is_empty() => return Ok(()),
        r => r?,
    };
    conn.allow_long_lists();
    // The document portal has its own copy of its table, and the documents of a drag, which are on no disk: they end with it. One that does not run has none.
    let bus = "org.freedesktop.DBus";
    let ask = vec![Value::str(DOCUMENTS)];
    let runs = conn.call(
        bus,
        "/org/freedesktop/DBus",
        bus,
        "NameHasOwner",
        ask,
        vec![],
    )?;
    if runs.body == [Value::Bool(true)] {
        // When the table of this data folder does not name the app, only what is in no table: the rest is of an app with this name in another data folder.
        let all = tables.iter().any(|t| t == "documents");
        for left in [false, true] {
            for id in crate::docshare::list_documents(&mut conn, app)? {
                let entry = vec![Value::str("documents"), Value::str(&id)];
                if all || held(&mut conn, entry, &names[..1])?.is_empty() {
                    ensure!(!left, "{app} still has the document {id}");
                    crate::docshare::revoke(&mut conn, &id, app)?;
                }
            }
        }
    }
    for t in &tables {
        // The document portal is given the plain name; the other one there is another app.
        let names = if t == "documents" {
            &names[..1]
        } else {
            &names[..]
        };
        forget(&mut conn, t, names).with_context(|| format!("the permissions `{t}`"))?;
    }
    Ok(())
}

fn folder() -> Result<std::path::PathBuf> {
    Ok(dirs::data_dir()
        .context("no data folder")?
        .join("flatpak/db"))
}

/// GNOME writes the name of the file of the menu entry (its table `gnome`: who may take the shortcuts of the desktop).
fn names(app: &str) -> [String; 2] {
    [app.to_string(), format!("{app}.desktop")]
}

/// At a removal: everything but the documents, which are taken back by [`crate::docshare::revoke_app`] just before (the document portal does not wait for the store, so the file of its table may still name the app).
/// Every table is tried, then the trouble is said. Whether something was taken away.
pub fn take_back(app: &str) -> Result<bool> {
    let names = names(app);
    let mut tables = tables(&folder()?, &names)?;
    tables.retain(|t| t != "documents");
    if tables.is_empty() {
        return Ok(false);
    }
    let mut conn = Connection::session(std::time::Duration::from_secs(10))?;
    conn.allow_long_lists();
    let (mut some, mut trouble) = (false, Vec::new());
    for t in &tables {
        match forget(&mut conn, t, &names) {
            Ok(w) => some |= w,
            Err(e) => trouble.push(format!("`{t}`: {e:#}")),
        }
    }
    ensure!(trouble.is_empty(), "{}", trouble.join("; "));
    Ok(some)
}

/// Take `names` out of every entry of a table whose file has one of them. The store answers a deletion once its file is written, with an error when it could not write it, but it
/// remembers the deletion all the same: so it is told to delete also when it says that nothing is there. Whether it had something.
fn forget(conn: &mut Connection, table: &str, names: &[String]) -> Result<bool> {
    let body = call(conn, "List", vec![Value::str(table)])?;
    let Some(Value::Array(_, ids)) = body.first() else {
        bail!("List: unexpected reply")
    };
    let entry = |id: &Value| vec![Value::str(table), id.clone()];
    let mut written = false;
    for id in ids {
        for n in held(conn, entry(id), names)? {
            delete(conn, entry(id), &n)?;
            written = true;
        }
    }
    if !written {
        let first = ids
            .first()
            .context("the file names the app but the store does not list it; log out and in again, then retry")?;
        delete(conn, entry(first), &names[0])?;
    }
    for id in ids {
        if let Some(n) = held(conn, entry(id), names)?.first() {
            bail!("{n} is still there after it was taken away");
        }
    }
    Ok(written)
}

fn delete(conn: &mut Connection, mut entry: Vec<Value>, name: &str) -> Result<()> {
    entry.push(Value::str(name));
    call(conn, "DeletePermission", entry).map(|_| ())
}

/// Which of `names` an entry gives something to. A name with an empty list, which the document portal leaves, is not shown by the store and is nothing.
fn held(conn: &mut Connection, entry: Vec<Value>, names: &[String]) -> Result<Vec<String>> {
    let body = match call(conn, "Lookup", entry) {
        Err(e) if gone(&e) => return Ok(Vec::new()),
        r => r?,
    };
    let Some(Value::Array(_, apps)) = body.first() else {
        bail!("Lookup: unexpected reply")
    };
    let has = |n: &&String| {
        apps.iter()
            .any(|a| matches!(a, Value::Entry(k, _) if **k == Value::str(n)))
    };
    Ok(names.iter().filter(has).cloned().collect())
}

/// The entry is not there (any more).
fn gone(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<DbusError>()
            .is_some_and(|d| d.name == "org.freedesktop.portal.Error.NotFound")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_those_that_are_there() {
        let d = std::env::temp_dir().join(format!("panpak-permstore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let names = [
            "panpak.org.a.B".to_string(),
            "panpak.org.a.B.desktop".into(),
        ];
        assert!(tables(&d, &names).unwrap().is_empty(), "no folder");
        // Not a table: a folder of a person who keeps a copy there, a link to nothing.
        std::fs::create_dir_all(d.join("backup")).unwrap();
        std::os::unix::fs::symlink("nothing", d.join("link")).unwrap();
        for (table, text) in [
            ("notifications", "xpanpak.org.a.B\0"),
            ("gnome", "panpak.org.a.B.desktop\0"),
            ("made-tomorrow", "1panpak.org.a.B\0yes"),
            ("other", "panpak.org.a.Bc\0panpak.org.a.B/x\0"),
            (".goutputstream-1", "panpak.org.a.B\0"),
        ] {
            std::fs::write(d.join(table), text).unwrap();
        }
        let all = ["gnome", "made-tomorrow", "notifications"];
        assert_eq!(tables(&d, &names).unwrap(), all);
        std::fs::write(d.join("file"), "").unwrap();
        assert!(tables(&d.join("file"), &names).is_err(), "not a folder");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
