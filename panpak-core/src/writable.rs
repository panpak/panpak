// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether Panpak can write where it has to, looked at before anything is changed (PANPAK-FORMAT.md section 6.11). A person is asked only when a yes can work: a folder of another account, a
//! read-only disk or one without room stops the command, and the message says which folder, why and what to do. Nothing is written to find out.
use crate::i18n::{fill, tr};
use crate::{messages as m, ErrorCode};
use anyhow::Result;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// The folders of the store. Another one in it (`lost+found` of a disk of its own) is not of Panpak.
const OURS: [&str; 15] = [
    "abi-cache",
    "apps",
    "bin",
    "blobs",
    "captured",
    "chunks",
    "farms",
    "locks",
    "packages",
    "pyc",
    "removing",
    "runtimes",
    "staging",
    "trees",
    "userdata",
];

/// Why nothing can be written in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// Of another account.
    NotYours,
    /// Something in the store is: a write failed there.
    Inside,
    /// Of this account, with rights that do not let it write.
    Rights,
    ReadOnly,
    /// A link in the place of a folder that only Panpak makes.
    Linked,
    Other(String),
}

/// What stops a write in the nearest folder of the path that is there. `notes`: a folder that only Panpak makes and writes, where a link is never followed (`owners`).
fn blocked(at: &Path, notes: bool) -> Option<Why> {
    // SAFETY: geteuid(2) cannot fail.
    let me = unsafe { libc::geteuid() };
    let meta = match fs::metadata(at) {
        Ok(m) if m.is_dir() => m,
        Ok(_) => {
            let e = std::io::Error::from_raw_os_error(libc::ENOTDIR);
            return Some(Why::Other(format!("{e}.")));
        }
        Err(e) => return Some(Why::Other(format!("{e}."))),
    };
    if notes && at.is_symlink() {
        return Some(Why::Linked);
    }
    if notes && meta.uid() != me {
        return Some(Why::NotYours);
    }
    let c = CString::new(at.as_os_str().as_bytes()).ok()?;
    // SAFETY: access(2) reads a path that ends in NUL.
    if unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK | libc::X_OK) } == 0 {
        return None;
    }
    let e = std::io::Error::last_os_error();
    Some(match e.raw_os_error() {
        Some(libc::EROFS) => Why::ReadOnly,
        _ if meta.uid() != me => Why::NotYours,
        _ if meta.mode() & 0o700 != 0o700 => Why::Rights,
        _ => Why::Other(format!("{e}.")),
    })
}

/// The account of the home: whose the apps are, whoever runs Panpak.
fn owner() -> Option<u32> {
    Some(fs::metadata(dirs::home_dir()?).ok()?.uid())
}

/// With `sudo` that keeps the home of a person, Panpak would leave files of root there: it stops before it writes anything. A root account with a home of its own is as good as any other.
pub fn refuse_sudo(store: &Path) -> Result<()> {
    // SAFETY: geteuid(2) cannot fail.
    let root = unsafe { libc::geteuid() } == 0;
    let of_another = |p: &Path| fs::metadata(p).is_ok_and(|m| m.uid() != 0);
    if root && (owner().is_some_and(|u| u != 0) || nearest(store).is_some_and(of_another)) {
        return Err(crate::coded(ErrorCode::E2000, tr(m::NO_SUDO).into_owned()));
    }
    Ok(())
}

fn nearest(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|d| fs::symlink_metadata(d).is_ok())
}

/// The first link in the path, below the home for a path in it (`/home` itself may be a link), and where it leads.
fn link_in(at: &Path) -> Option<(PathBuf, PathBuf)> {
    let home = dirs::home_dir().filter(|h| at.starts_with(h));
    let mut parts: Vec<&Path> = at
        .ancestors()
        .take_while(|d| Some(*d) != home.as_deref())
        .collect();
    parts.reverse();
    parts
        .into_iter()
        .find_map(|d| Some((d.to_path_buf(), fs::read_link(d).ok()?)))
}

/// The command that puts the folder right, to be copied: for that folder alone. With what is in it only in the store, which nobody else writes. None for a folder that is not of Panpak or below
/// the home, and for a path that a terminal or the system could read in another way. `-h`: a link that took the place of the folder meanwhile is not followed.
fn command(store: &Path, at: &Path, why: &Why) -> Option<String> {
    let in_store = at.starts_with(store);
    let below_home =
        dirs::home_dir().is_some_and(|h| h != Path::new("/") && at.starts_with(&h) && at != h);
    let plain = !at.components().any(|c| c == Component::ParentDir);
    let path = at
        .to_str()
        .filter(|p| plain && !p.chars().any(char::is_control))?;
    if !in_store && !below_home {
        return None;
    }
    let path = format!("'{}'", path.replace('\'', "'\\''"));
    let rights = format!("chmod u+rwx {path}");
    match why {
        Why::Rights => Some(rights),
        Why::NotYours | Why::Inside => {
            // Of the owner of the home already: it is this program that runs as somebody else.
            let who = owner()
                .filter(|u| *why == Why::Inside || fs::metadata(at).is_ok_and(|m| m.uid() != *u))?;
            let all = if in_store { "-hR" } else { "-h" };
            Some(format!("sudo chown {all} {who} {path} && {rights}"))
        }
        _ => None,
    }
}

fn error(store: &Path, at: &Path, why: &Why, code: ErrorCode, end: &'static str) -> anyhow::Error {
    let mut reason = match why {
        Why::NotYours => tr(m::WRITE_NOT_YOURS).into_owned(),
        Why::Inside => tr(m::WRITE_INSIDE).into_owned(),
        Why::Rights => tr(m::WRITE_RIGHTS).into_owned(),
        Why::ReadOnly => tr(m::WRITE_READ_ONLY).into_owned(),
        Why::Linked => String::new(),
        Why::Other(e) => e.clone(),
    };
    let link = link_in(at);
    if let Some((from, to)) = &link {
        let said = fill(
            &tr(m::WRITE_LINK),
            &[
                ("link", from.display().to_string()),
                ("target", to.display().to_string()),
            ],
        );
        reason = format!("{reason} {said}").trim().to_string();
    }
    let cannot = fill(
        &tr(m::WRITE_CANNOT),
        &[("path", at.display().to_string()), ("why", reason)],
    );
    let mut text = cannot;
    if !end.is_empty() {
        text = format!("{text} {}", tr(end));
    }
    if let Some(c) = command(store, at, why).filter(|_| link.is_none()) {
        text = format!("{text}\n{}\n  {c}", tr(m::WRITE_COMMAND));
    }
    crate::coded(code, text)
}

/// A folder of the files beside the data (`owners`), before a package file starts by itself. A disk that is read-only stops only a start that has something to write.
pub fn check_notes(store: &Path, dir: &Path) -> Result<()> {
    match blocked(dir, true) {
        None | Some(Why::ReadOnly) => Ok(()),
        Some(why) => Err(error(store, dir, &why, ErrorCode::E2013, m::NOTES_NOTHING)),
    }
}

/// The folders that an install writes in, from the outside in: the store and what is in it, then the launcher and the menu entry. Only the folders themselves are looked at.
pub fn check_install(store: &Path) -> Result<()> {
    let mut dirs = vec![(store.to_path_buf(), false)];
    dirs.extend(OURS.map(|d| (store.join(d), false)));
    dirs.extend(crate::owners::note_folders(store).map(|d| (d, true)));
    dirs.extend(dirs::home_dir().map(|h| (h.join(".local/bin"), false)));
    dirs.extend(dirs::data_dir().map(|d| (d.join("applications"), false)));
    for (dir, notes) in dirs {
        let Some(at) = nearest(&dir) else {
            continue;
        };
        if let Some(why) = blocked(at, notes && at == dir) {
            return Err(error(
                store,
                at,
                &why,
                ErrorCode::E2000,
                m::WRITE_NOT_INSTALLED,
            ));
        }
        room(at, 0, m::WRITE_NOT_INSTALLED)?;
    }
    Ok(())
}

/// The error of a command that writes in the store. A write that was denied, with something of another account in the store (what a `sudo` of before left), gets the message of a folder that is
/// not yours, for the whole store. Looked at only then.
pub fn explain(store: &Path, e: anyhow::Error) -> anyhow::Error {
    let denied = e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
    });
    // SAFETY: geteuid(2) cannot fail.
    let me = unsafe { libc::geteuid() };
    let foreign = |dir: PathBuf| {
        fs::read_dir(dir).is_ok_and(|l| {
            l.flatten()
                .any(|e| e.metadata().is_ok_and(|m| m.uid() != me))
        })
    };
    if denied && OURS.iter().any(|d| foreign(store.join(d))) {
        let first = crate::err_text(&e);
        let said = crate::err_text(&error(store, store, &Why::Inside, ErrorCode::E2000, ""));
        return crate::coded(ErrorCode::E2000, format!("{said}\n({first})"));
    }
    e
}

/// Space that is left for the folders, the links and the records that a tree needs besides the files that are new.
const RESERVE: u64 = 16 << 20;

/// Is there room below `dir` for `need` bytes of new files, and for what goes with them? With nothing new only a full disk is an error. A filesystem that does not say how much is free is trusted.
pub fn room(dir: &Path, need: u64, end: &'static str) -> Result<()> {
    let Some((at, c)) =
        nearest(dir).and_then(|d| Some((d, CString::new(d.as_os_str().as_bytes()).ok()?)))
    else {
        return Ok(());
    };
    // SAFETY: statvfs(3) reads a path that ends in NUL and writes in `v`, which is of this frame.
    let free = unsafe {
        let mut v: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut v) != 0 || v.f_blocks == 0 {
            return Ok(());
        }
        (v.f_bavail as u64).saturating_mul(v.f_frsize as u64)
    };
    let need = if need == 0 {
        1
    } else {
        need.saturating_add(RESERVE)
    };
    if free >= need {
        return Ok(());
    }
    let text = fill(
        &tr(m::WRITE_NO_ROOM),
        &[
            ("path", at.display().to_string()),
            ("need", need.div_ceil(1 << 20).to_string()),
            ("free", (free >> 20).to_string()),
        ],
    );
    Err(anyhow::Error::new(std::io::Error::new(
        std::io::ErrorKind::StorageFull,
        format!("{text} {}", tr(end)),
    )))
}

/// The bytes of the files of `entries` that the store does not have, each once.
pub fn new_bytes<'a>(
    store: &Path,
    chunks: &[crate::Chunk],
    entries: impl Iterator<Item = &'a crate::Entry>,
) -> u64 {
    let blobs = store.join("blobs");
    let mut seen = std::collections::HashSet::new();
    entries
        .filter_map(|e| match &e.kind {
            crate::Kind::File { chunks: ids } => Some((ids, e.mode)),
            _ => None,
        })
        .filter(|(ids, mode)| {
            let name = crate::blob_name(chunks, ids, *mode);
            fs::symlink_metadata(blobs.join(&name)).is_err() && seen.insert(name)
        })
        .flat_map(|(ids, _)| ids)
        .map(|&i| chunks[i as usize].raw as u64)
        .sum()
}
