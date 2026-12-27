// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sharing files of the user with an app through the document portal (docs/FILE-CHOOSER.md, sections 3.1, 3.5 and 4). This runs on the host side, in the
//! outer stub (or in `panpak remove`), never in the confined router: it opens each file itself, does not follow a final link, and gives the app only what
//! the user chose, as `read` and, when the user can write the file, `write`. `grant-permissions` and `delete` are never given.

use crate::dbus::{Connection, Value};
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

pub const DOCUMENTS: &str = "org.freedesktop.portal.Documents";
const DOCS_PATH: &str = "/org/freedesktop/portal/documents";
/// The same file gets the same document each time, and the grant outlives the session.
const REUSE: u32 = 1;
const PERSISTENT: u32 = 2;
const EXPORT_DIRECTORY: u32 = 8;

/// What the user sees when the file they chose is a link that is not followed (it may be one the app made).
pub const LINK_MESSAGE: &str = "the file you chose is a link: choose the original file";

/// The same, with the place the link points to, for a link that is the file itself.
pub fn link_message(link: &Path) -> String {
    match std::fs::read_link(link) {
        Ok(t)
            if t.as_os_str().len() <= 200
                && t.as_os_str()
                    .as_bytes()
                    .iter()
                    .all(|b| (0x20..=0x7e).contains(b)) =>
        {
            format!(
                "the file you chose is a link to {}: choose the original file",
                t.display()
            )
        }
        _ => LINK_MESSAGE.to_string(),
    }
}

/// Why a file that a link points to is not shared in its place, or `None`. The target of a link is a place the user did not see in the dialog, so it must be
/// an ordinary one: not a system place and not a hidden place of the home folder (settings, keys, startup files).
fn target_problem(real: &Path, home: Option<&Path>) -> Option<&'static str> {
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|p| real.starts_with(p))
    {
        return Some("it is a place of the system");
    }
    let home = home.and_then(|h| std::fs::canonicalize(h).ok())?;
    let rel = real.strip_prefix(&home).ok()?;
    let first = rel.components().next()?.as_os_str().as_bytes();
    first
        .first()
        .is_some_and(|b| *b == b'.')
        .then_some("it is in a hidden place of your home folder")
}

/// A link that the user chose, in a folder the app cannot write (so the app did not make it): the file it points to, when that is an ordinary file in an
/// ordinary place. Anything else is refused with the place the link points to.
fn open_link_target(link: &Path, writable_roots: &[PathBuf]) -> Result<Opened> {
    let refuse = |why: &str| Refused(format!("{} ({why})", link_message(link)));
    let holder = link.parent().and_then(|p| std::fs::canonicalize(p).ok());
    if holder.is_some_and(|p| {
        writable_roots
            .iter()
            .any(|r| p.starts_with(std::fs::canonicalize(r).unwrap_or_else(|_| r.clone())))
    }) {
        return Err(refuse("this app can write in that folder").into());
    }
    let real = std::fs::canonicalize(link).map_err(|_| refuse("it points to nothing"))?;
    if !std::fs::symlink_metadata(&real).is_ok_and(|m| m.file_type().is_file()) {
        return Err(refuse("it does not point to a file").into());
    }
    if let Some(why) = target_problem(&real, dirs::home_dir().as_deref()) {
        return Err(refuse(why).into());
    }
    // `real` has no link in it. If one appears now, the open below does not follow it and the check of the kind fails: nothing is shared.
    let (dir, name) = open_parent(&real, writable_roots)?;
    let fd = open_path_at(dir.as_raw_fd(), &name, libc::O_NOFOLLOW)
        .with_context(|| format!("cannot open {}", real.display()))?;
    ensure!(
        fstat(fd.as_raw_fd())?.st_mode & libc::S_IFMT == libc::S_IFREG,
        "{} is not a file",
        real.display()
    );
    reopen(fd, name, false)
}

/// A file or folder opened for sharing: an `O_PATH` descriptor, its name, and what the user may do with it.
#[derive(Debug)]
pub struct Opened {
    pub fd: OwnedFd,
    pub name: Vec<u8>,
    pub is_dir: bool,
    /// The user can write it (the portal decides again from the descriptor).
    pub writable: bool,
}

fn cstr(p: &[u8]) -> Result<CString> {
    CString::new(p).context("the path has a NUL byte")
}

fn open_path_at(dir: RawFd, name: &[u8], extra: libc::c_int) -> std::io::Result<OwnedFd> {
    let c = CString::new(name).map_err(|_| std::io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: a valid C string; the descriptor is taken over by OwnedFd only when it is not negative.
    let fd = unsafe { libc::openat(dir, c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC | extra) };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

fn fstat(fd: RawFd) -> std::io::Result<libc::stat> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: st is valid for writing; an O_PATH descriptor can be stat'ed.
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(st)
}

/// Why a path cannot be shared, in words for the user.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// The real path of something the user chose, when the app can already reach it: the folder part of `path` made canonical (so `/home` and `/var/home` are the same on both
/// sides) plus the name, if that is under a folder the app can write. Then nothing is shared: the app gets the path as it is, as Flatpak's portal does for what an app can see
/// (the flag `as-needed-by-app`), and the kernel (Landlock) judges every open, links included. `None` when the path is elsewhere (a document is made), has no name or no folder.
pub fn under_roots(path: &Path, writable_roots: &[PathBuf]) -> Option<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let full = std::fs::canonicalize(path.parent()?)
        .ok()?
        .join(path.file_name()?);
    writable_roots
        .iter()
        .any(|r| full.starts_with(std::fs::canonicalize(r).unwrap_or_else(|_| r.clone())))
        .then_some(full)
}

/// The `file:` address of a real path, as the dialog returns it.
pub fn real_uri(path: &Path) -> String {
    format!(
        "file://{}",
        crate::filechooser::percent_encode(path.as_os_str().as_bytes())
    )
}

// A seam for the tests: what a program that writes in the folder does between the look at the path and the open.
#[cfg(test)]
thread_local! {
    static HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn hook() {
    HOOK.with(|h| {
        if let Some(f) = h.borrow_mut().as_mut() {
            f();
        }
    });
}

#[cfg(not(test))]
fn hook() {}

/// Open the folder `parent` (`O_PATH`), walking it one name at a time with `O_NOFOLLOW` from `/`, and decide about every link on the way in the same step that
/// opens it: a link that lies in a folder the app can write (`writable_roots`) may be the app's doing and is refused; any other link (a setup of the user or of the
/// system, `/home -> /var/home`) is followed. The link is read from the descriptor that was opened, and the folder that holds it is the descriptor it was found in, so
/// swapping a folder for a link between a look and an open changes nothing: there is no second look (PP-05).
fn walk_folder(parent: &Path, writable_roots: &[PathBuf]) -> Result<OwnedFd> {
    let roots: Vec<PathBuf> = writable_roots
        .iter()
        .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
        .collect();
    let open_root = || -> Result<OwnedFd> {
        let fd = open_path_at(libc::AT_FDCWD, b"/", libc::O_DIRECTORY).context("cannot open /")?;
        Ok(fd)
    };
    let mut cur = open_root()?;
    let mut cur_path = PathBuf::from("/");
    let mut pending: std::collections::VecDeque<Vec<u8>> = std::collections::VecDeque::new();
    let push_components =
        |pending: &mut std::collections::VecDeque<Vec<u8>>, p: &Path| -> Result<()> {
            let mut front = Vec::new();
            for c in p.components() {
                match c {
                    Component::Normal(n) => front.push(n.as_bytes().to_vec()),
                    Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                    Component::ParentDir => bail!("the path has a `..`"),
                }
            }
            for n in front.into_iter().rev() {
                pending.push_front(n);
            }
            Ok(())
        };
    push_components(&mut pending, parent)?;
    let mut links = 0;
    while let Some(name) = pending.pop_front() {
        hook();
        let fd = open_path_at(cur.as_raw_fd(), &name, libc::O_NOFOLLOW)
            .with_context(|| format!("cannot open the folder {}", parent.display()))?;
        let kind = fstat(fd.as_raw_fd())?.st_mode & libc::S_IFMT;
        if kind == libc::S_IFDIR {
            cur_path.push(std::ffi::OsStr::from_bytes(&name));
            cur = fd;
        } else if kind == libc::S_IFLNK {
            if roots.iter().any(|r| cur_path.starts_with(r)) {
                return Err(Refused(LINK_MESSAGE.into()).into());
            }
            links += 1;
            ensure!(links <= 40, "too many links in the path");
            let mut buf = vec![0u8; 4097];
            // SAFETY: readlinkat(2) on an O_PATH descriptor of a link with an empty path; the buffer is valid for its length.
            let n = unsafe {
                libc::readlinkat(
                    fd.as_raw_fd(),
                    c"".as_ptr(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            ensure!(
                n > 0 && (n as usize) < buf.len(),
                "cannot read a link of the path"
            );
            buf.truncate(n as usize);
            let target = PathBuf::from(std::ffi::OsString::from(std::ffi::OsStr::from_bytes(&buf)));
            if target.is_absolute() {
                cur = open_root()?;
                cur_path = PathBuf::from("/");
            }
            push_components(&mut pending, &target)?;
        } else {
            bail!(
                "{} is not a folder",
                cur_path.join(std::ffi::OsStr::from_bytes(&name)).display()
            );
        }
    }
    Ok(cur)
}

/// Open the parent folder of `path` and return it with the final name.
pub fn open_parent(path: &Path, writable_roots: &[PathBuf]) -> Result<(OwnedFd, Vec<u8>)> {
    ensure!(path.is_absolute(), "the path is not absolute");
    let name = path
        .file_name()
        .context("the path has no file name")?
        .as_bytes()
        .to_vec();
    let parent = path.parent().context("the path has no folder")?;
    let walked = walk_folder(parent, writable_roots)?;
    // The document portal refuses a descriptor that was opened with `O_NOFOLLOW` ("Invalid fd passed", found with the real portal): the one that is given to it is a
    // second descriptor of the same folder, made from the first (no name is looked up again, so there is no race).
    let proc_path = cstr(format!("/proc/self/fd/{}", walked.as_raw_fd()).as_bytes())?;
    // SAFETY: a valid C string; the descriptor is taken over below.
    let again = unsafe {
        libc::open(
            proc_path.as_ptr(),
            libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if again < 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("cannot reopen the folder {}", parent.display()));
    }
    // SAFETY: again is a fresh descriptor.
    Ok((unsafe { OwnedFd::from_raw_fd(again) }, name))
}

/// Open an existing file or folder the way section 4 of the design says: the final component is not followed. A regular file or a folder only.
pub fn open_existing(path: &Path, writable_roots: &[PathBuf]) -> Result<Opened> {
    let (dir, name) = open_parent(path, writable_roots)?;
    let fd = match open_path_at(dir.as_raw_fd(), &name, libc::O_NOFOLLOW) {
        Ok(fd) => fd,
        Err(e) => return Err(e).with_context(|| format!("cannot open {}", path.display())),
    };
    let st = fstat(fd.as_raw_fd())?;
    let kind = st.st_mode & libc::S_IFMT;
    if kind == libc::S_IFLNK {
        drop(fd);
        return open_link_target(path, writable_roots);
    }
    ensure!(
        kind == libc::S_IFREG || kind == libc::S_IFDIR,
        "{} is not a file or a folder",
        path.display()
    );
    reopen(fd, name, kind == libc::S_IFDIR)
}

/// Why a path could not be opened with no link followed.
#[derive(Debug)]
pub enum NoLinks {
    /// A part of the path, or the file itself, is a link.
    Link,
    /// The file, or a folder on the way, is not there.
    Gone,
    Other(anyhow::Error),
}

/// Open an existing file or folder with no link followed at any step: each part of the path is opened with `O_NOFOLLOW` from the one before, so a
/// link anywhere stops it. A regular file or a folder only. For the files of a drag, whose paths come from the kernel (no link in them).
pub fn open_no_links(path: &Path) -> std::result::Result<Opened, NoLinks> {
    use std::path::Component;
    let other = |e: anyhow::Error| NoLinks::Other(e);
    let from_io = |e: std::io::Error| match e.raw_os_error() {
        Some(libc::ENOENT) | Some(libc::ENOTDIR) => NoLinks::Gone,
        Some(libc::ELOOP) => NoLinks::Link,
        _ => {
            NoLinks::Other(anyhow::Error::new(e).context(format!("cannot open {}", path.display())))
        }
    };
    if !path.is_absolute() {
        return Err(other(anyhow::anyhow!(
            "{} is not an absolute path",
            path.display()
        )));
    }
    let mut cur = open_path_at(libc::AT_FDCWD, b"/", libc::O_DIRECTORY).map_err(from_io)?;
    let mut name: Vec<u8> = b"/".to_vec();
    let mut kind = libc::S_IFDIR;
    for c in path.components() {
        match c {
            Component::RootDir => continue,
            Component::Normal(n) => {
                if kind != libc::S_IFDIR {
                    return Err(NoLinks::Gone);
                }
                let next = open_path_at(cur.as_raw_fd(), n.as_encoded_bytes(), libc::O_NOFOLLOW)
                    .map_err(from_io)?;
                let st = fstat(next.as_raw_fd()).map_err(from_io)?;
                kind = st.st_mode & libc::S_IFMT;
                if kind == libc::S_IFLNK {
                    return Err(NoLinks::Link);
                }
                cur = next;
                name = n.as_encoded_bytes().to_vec();
            }
            _ => {
                return Err(other(anyhow::anyhow!(
                    "{} is not a plain path",
                    path.display()
                )))
            }
        }
    }
    if kind != libc::S_IFREG && kind != libc::S_IFDIR {
        return Err(other(anyhow::anyhow!(
            "{} is not a file or a folder",
            path.display()
        )));
    }
    reopen(cur, name, kind == libc::S_IFDIR).map_err(other)
}

/// The device of an open descriptor.
pub fn device(fd: RawFd) -> Result<u64> {
    Ok(fstat(fd).context("cannot read a dragged file")?.st_dev)
}

/// The real path of a file of the document portal's own tree: the extended attribute `user.document-portal.host-path` that the portal sets on its
/// nodes (xdg-desktop-portal 1.19.0, for files inside folder documents 1.19.3), computed by the portal from its own descriptor; the app cannot set
/// it. `None` when the portal does not give it (older portals) or gives something that is not an absolute path.
pub fn document_host_path(fd: &OwnedFd) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    const MAX: usize = 4096;
    let proc_path = cstr(format!("/proc/self/fd/{}", fd.as_raw_fd()).as_bytes()).ok()?;
    let attr = CString::new("user.document-portal.host-path").ok()?;
    let mut buf = vec![0u8; MAX + 1];
    // SAFETY: valid C strings and a buffer valid for writing its length. The magic link of an O_PATH descriptor leads to the node itself.
    let n = unsafe {
        libc::getxattr(
            proc_path.as_ptr(),
            attr.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if n <= 0 || n as usize > MAX {
        return None;
    }
    buf.truncate(n as usize);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    if buf.is_empty() || buf.contains(&0) || buf[0] != b'/' {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf)))
}

/// The descriptor that is handed to the portal, made from the one that was checked (no name is looked up again, so there is no race).
fn reopen(fd: OwnedFd, name: Vec<u8>, is_dir: bool) -> Result<Opened> {
    let proc_path = cstr(format!("/proc/self/fd/{}", fd.as_raw_fd()).as_bytes())?;
    // SAFETY: a valid C string. The magic link of an O_PATH descriptor leads to the file itself.
    let writable = unsafe { libc::access(proc_path.as_ptr(), libc::W_OK) == 0 };
    // The document portal refuses a descriptor opened with O_NOFOLLOW ("Invalid fd passed", found with the real portal). The file was checked above, so the
    // descriptor given to the portal is a second one to the same file, made from the first (no name is looked up again, so there is no race).
    // SAFETY: a valid C string; the descriptor is taken over below.
    let again = unsafe { libc::open(proc_path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if again < 0 {
        return Err(std::io::Error::last_os_error()).context("cannot reopen the file");
    }
    // SAFETY: again is a fresh descriptor.
    let fd = unsafe { OwnedFd::from_raw_fd(again) };
    Ok(Opened {
        fd,
        name,
        is_dir,
        writable,
    })
}

fn permissions(write: bool) -> Value {
    let mut p = vec![Value::str("read")];
    if write {
        p.push(Value::str("write"));
    }
    Value::Array("s".into(), p)
}

/// A document id: letters, digits, `-` and `_` (the portal of Fedora 44 gives ids such as `TvwaFlW6_A0CggRmMl_s2g`; older ones give hex), used as a
/// folder name under `doc/`, so nothing else is accepted.
fn doc_id(v: Option<&Value>) -> Result<String> {
    match v {
        Some(Value::Str(id))
            if !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
        {
            Ok(id.clone())
        }
        _ => bail!("the document portal gave an id that is not one"),
    }
}

/// The version of the document portal, or an error when it is not there.
pub fn documents_version(conn: &mut Connection) -> Result<u32> {
    let r = conn.call(
        DOCUMENTS,
        DOCS_PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        vec![Value::str(DOCUMENTS), Value::str("version")],
        vec![],
    )?;
    match r.body.first() {
        Some(Value::Variant(v)) => match **v {
            Value::U32(n) => Ok(n),
            _ => bail!("the version of the document portal is not a number"),
        },
        _ => bail!("the version of the document portal was not given"),
    }
}

/// Descriptors in one call of the document portal: GTK sends 16, to stay below the limit of the bus for one message.
const FDS_PER_CALL: usize = 16;

/// Room for `n` more descriptors: the soft limit of this process is raised towards its hard limit when it is lower than what `n`
/// files hold open at once (an O_PATH descriptor for each, while all are checked). Best effort: when it cannot be raised, an open fails with
/// an error and nothing is given.
pub fn ensure_descriptors(n: usize) {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct given.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return;
    }
    let want = (n as libc::rlim_t).saturating_add(256);
    if lim.rlim_cur < want {
        lim.rlim_cur = want.min(lim.rlim_max);
        // SAFETY: setrlimit reads the struct given; a soft limit at most the hard one is always allowed.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) };
    }
}

/// `ensure_descriptors` until it is dropped: then the soft limit is what it was.
pub struct Room(Option<libc::rlimit>);

impl Room {
    pub fn new(n: usize) -> Room {
        let mut was = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into the struct given.
        let known = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut was) } == 0;
        ensure_descriptors(n);
        Room(known.then_some(was))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if let Some(was) = self.0 {
            // SAFETY: setrlimit reads the struct given; the soft limit goes back to a lower or the same value.
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &was) };
        }
    }
}

/// The calls to the document portal for one app.
pub struct Docs<'a> {
    pub conn: &'a mut Connection,
    pub version: u32,
    /// `panpak.<id>`: the identity the portals know the app by.
    pub app_id: &'a str,
}

impl Docs<'_> {
    /// Share files and folders that exist. `want_write`: also give `write` where the user can write (the app may lower this, never raise it).
    /// Returns the document id of each, in the order given.
    pub fn share_existing(&mut self, items: &[Opened], want_write: bool) -> Result<Vec<String>> {
        self.share_existing_flags(items, want_write, REUSE | PERSISTENT)
    }

    /// Share the files of a drag for the session, as the document portal does for a sandboxed app (`REUSE` without `PERSISTENT`), with `write` where
    /// the user can write. The portal does not tell a host caller whether the transfer was opened for writing (GTK and Qt 6.12 open it so; Chromium and KDE Frameworks do not),
    /// so this follows the file dialog (THREAT-MODEL.md, the files of a drag).
    pub fn share_dropped(&mut self, items: &[Opened]) -> Result<Vec<String>> {
        self.share_existing_flags(items, true, REUSE)
    }

    fn share_existing_flags(
        &mut self,
        items: &[Opened],
        want_write: bool,
        base: u32,
    ) -> Result<Vec<String>> {
        ensure!(
            self.version >= 2,
            "the document portal is too old (version {}): AddFull needs 2",
            self.version
        );
        if items.iter().any(|i| i.is_dir) {
            ensure!(
                self.version >= 4,
                "the document portal is too old (version {}) to share a folder: it needs 4",
                self.version
            );
        }
        let mut ids = vec![String::new(); items.len()];
        // One call for each kind of grant: the permissions and the flags are the same for all the descriptors of a call.
        for dir in [false, true] {
            for write in [false, true] {
                let group: Vec<usize> = (0..items.len())
                    .filter(|&i| {
                        items[i].is_dir == dir && (want_write && items[i].writable) == write
                    })
                    .collect();
                if group.is_empty() {
                    continue;
                }
                let flags = base | if dir { EXPORT_DIRECTORY } else { 0 };
                // A few at a time: the descriptors of one call stay below the limit of the bus.
                for group in group.chunks(FDS_PER_CALL) {
                    let fds: Vec<RawFd> = group.iter().map(|&i| items[i].fd.as_raw_fd()).collect();
                    let args = vec![
                        Value::Array("h".into(), (0..fds.len() as u32).map(Value::Fd).collect()),
                        Value::U32(flags),
                        Value::str(self.app_id),
                        permissions(write),
                    ];
                    let r = self
                        .conn
                        .call(DOCUMENTS, DOCS_PATH, DOCUMENTS, "AddFull", args, fds)
                        .context("AddFull")?;
                    let Some(Value::Array(_, got)) = r.body.first() else {
                        bail!("AddFull: unexpected reply")
                    };
                    ensure!(
                        got.len() == group.len(),
                        "AddFull gave {} ids for {} files",
                        got.len(),
                        group.len()
                    );
                    for (k, &i) in group.iter().enumerate() {
                        ids[i] = doc_id(got.get(k))?;
                    }
                }
            }
        }
        Ok(ids)
    }

    /// Share a name in a folder that may not have the file yet (a file to save): the app creates it with its first write.
    pub fn share_new(&mut self, parent: &OwnedFd, name: &[u8]) -> Result<String> {
        ensure!(
            self.version >= 3,
            "the document portal is too old (version {}): AddNamedFull needs 3",
            self.version
        );
        ensure!(
            !name.is_empty() && name.len() <= 255 && !name.contains(&b'/') && !name.contains(&0),
            "the name is not a file name"
        );
        let mut bytes: Vec<Value> = name.iter().map(|b| Value::Byte(*b)).collect();
        bytes.push(Value::Byte(0));
        let args = vec![
            Value::Fd(0),
            Value::Array("y".into(), bytes),
            Value::U32(REUSE | PERSISTENT),
            Value::str(self.app_id),
            permissions(true),
        ];
        let r = self
            .conn
            .call(
                DOCUMENTS,
                DOCS_PATH,
                DOCUMENTS,
                "AddNamedFull",
                args,
                vec![parent.as_raw_fd()],
            )
            .context("AddNamedFull")?;
        doc_id(r.body.first())
    }
}

/// The answer to `List`: a document stays with an app until it is removed, and one dialog can give thousands, so the list can be long.
fn list(conn: &mut Connection, app_id: &str) -> Result<Vec<Value>> {
    conn.allow_long_lists();
    let mut r = conn.call(
        DOCUMENTS,
        DOCS_PATH,
        DOCUMENTS,
        "List",
        vec![Value::str(app_id)],
        vec![],
    )?;
    match r.body.pop() {
        Some(Value::Array(_, entries)) if r.body.is_empty() => Ok(entries),
        _ => bail!("List: unexpected reply"),
    }
}

/// The documents the portal holds for an app: their ids.
pub fn list_documents(conn: &mut Connection, app_id: &str) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for e in &list(conn, app_id)? {
        if let Value::Entry(k, _) = e {
            ids.push(doc_id(Some(k))?);
        }
    }
    Ok(ids)
}

/// The folders that the user gave `app_id` through the portal with write permission: the app writes in them (through the document), so a link found in one of
/// them may be its doing, as in the folders of its own sandbox. Read from the portal each time (`List` for the paths, the permission store for the rights), because
/// a grant outlives the session and a new one can come at any time. An error is an error: with no answer, the caller must not follow links.
pub fn granted_dirs(conn: &mut Connection, app_id: &str) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in &list(conn, app_id)? {
        let Value::Entry(k, v) = e else { continue };
        let (Value::Str(id), Value::Array(_, bytes)) = (&**k, &**v) else {
            continue;
        };
        let raw: Vec<u8> = bytes
            .iter()
            .filter_map(|b| {
                if let Value::Byte(b) = b {
                    Some(*b)
                } else {
                    None
                }
            })
            .take_while(|b| *b != 0)
            .collect();
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&raw));
        if !path.is_absolute() || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let perms = match conn.call(
            "org.freedesktop.impl.portal.PermissionStore",
            "/org/freedesktop/impl/portal/PermissionStore",
            "org.freedesktop.impl.portal.PermissionStore",
            "Lookup",
            vec![Value::str("documents"), Value::str(id)],
            vec![],
        ) {
            Ok(p) => p,
            // A document for the session only (the files of a drag): the portal keeps its permissions in memory, not in the store. Counted as one the
            // app can write, so a link in it is never followed.
            Err(e)
                if e.downcast_ref::<crate::dbus::DbusError>()
                    .is_some_and(|d| d.name == "org.freedesktop.portal.Error.NotFound") =>
            {
                out.push(std::fs::canonicalize(&path).unwrap_or(path));
                continue;
            }
            Err(e) => return Err(e),
        };
        let Some(Value::Array(_, apps)) = perms.body.first() else {
            bail!("Lookup: unexpected reply")
        };
        let writes = apps.iter().any(|a| {
            matches!(a, Value::Entry(k, v) if matches!(&**k, Value::Str(x) if x == app_id)
                && matches!(&**v, Value::Array(_, p) if p.iter().any(|x| matches!(x, Value::Str(s) if s == "write"))))
        });
        if writes {
            out.push(std::fs::canonicalize(&path).unwrap_or(path));
        }
    }
    Ok(out)
}

/// Take every permission of `app_id` away from a document.
pub fn revoke(conn: &mut Connection, id: &str, app_id: &str) -> Result<()> {
    let all = Value::Array(
        "s".into(),
        ["read", "write", "grant-permissions", "delete"]
            .iter()
            .map(|p| Value::str(p))
            .collect(),
    );
    conn.call(
        DOCUMENTS,
        DOCS_PATH,
        DOCUMENTS,
        "RevokePermissions",
        vec![Value::str(id), Value::str(app_id), all],
        vec![],
    )?;
    Ok(())
}

/// True if an app other than `app_id` holds a permission on the document (read from the permission store).
pub fn held_by_others(conn: &mut Connection, id: &str, app_id: &str) -> Result<bool> {
    let r = conn.call(
        "org.freedesktop.impl.portal.PermissionStore",
        "/org/freedesktop/impl/portal/PermissionStore",
        "org.freedesktop.impl.portal.PermissionStore",
        "Lookup",
        vec![Value::str("documents"), Value::str(id)],
        vec![],
    )?;
    let Some(Value::Array(_, entries)) = r.body.first() else {
        bail!("Lookup: unexpected reply")
    };
    Ok(entries.iter().any(|e| matches!(e, Value::Entry(k, v) if matches!(&**k, Value::Str(a) if a != app_id) && matches!(&**v, Value::Array(_, p) if !p.is_empty()))))
}

/// Delete a document from the store (host callers have the right).
pub fn delete(conn: &mut Connection, id: &str) -> Result<()> {
    conn.call(
        DOCUMENTS,
        DOCS_PATH,
        DOCUMENTS,
        "Delete",
        vec![Value::str(id)],
        vec![],
    )?;
    Ok(())
}

/// For `panpak remove`: revoke every document of the app; with `purge`, delete those that no other app holds. Returns the number revoked.
pub fn revoke_app(conn: &mut Connection, app_id: &str, purge: bool) -> Result<usize> {
    let ids = list_documents(conn, app_id)?;
    for id in &ids {
        revoke(conn, id, app_id).with_context(|| format!("cannot revoke document {id}"))?;
        if purge && !held_by_others(conn, id, app_id).unwrap_or(true) {
            delete(conn, id).with_context(|| format!("cannot delete document {id}"))?;
        }
    }
    Ok(ids.len())
}

/// A name for the log: lossy, no control characters.
pub fn shown(name: &[u8]) -> String {
    String::from_utf8_lossy(name)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn document_ids_of_both_kinds_are_accepted_and_anything_that_is_a_path_is_not() {
        for ok in ["0a1b2c3d", "TvwaFlW6_A0CggRmMl_s2g", "a-b"] {
            assert_eq!(doc_id(Some(&Value::str(ok))).unwrap(), ok);
        }
        for bad in ["", "..", "a/b", "a.b", "a b", "a\n", &"x".repeat(65)] {
            assert!(doc_id(Some(&Value::str(bad))).is_err(), "{bad:?}");
        }
        assert!(doc_id(None).is_err());
    }

    fn scratch(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-docshare-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_drag_is_opened_with_no_link_on_the_way() {
        let d = std::fs::canonicalize(scratch("nolinks")).unwrap();
        std::fs::create_dir_all(d.join("real/Music")).unwrap();
        std::fs::write(d.join("real/Music/song.ogg"), "x").unwrap();
        std::fs::write(d.join("other.txt"), "y").unwrap();
        // A main folder that is a link to another disk: the portal gives the path through the real disk, with no link, and it opens.
        symlink(d.join("real/Music"), d.join("Music")).unwrap();
        let it = open_no_links(&d.join("real/Music/song.ogg")).unwrap();
        assert!(!it.is_dir && it.name == b"song.ogg");
        assert!(open_no_links(&d.join("real/Music")).unwrap().is_dir);
        // The same file through the link, a file swapped for a link, a folder on the way swapped for a link: refused.
        assert!(matches!(
            open_no_links(&d.join("Music/song.ogg")),
            Err(NoLinks::Link)
        ));
        symlink(d.join("other.txt"), d.join("swapped.txt")).unwrap();
        assert!(matches!(
            open_no_links(&d.join("swapped.txt")),
            Err(NoLinks::Link)
        ));
        assert!(matches!(
            open_no_links(&d.join("Music")),
            Err(NoLinks::Link)
        ));
        // Gone, and not a plain path.
        assert!(matches!(
            open_no_links(&d.join("missing.txt")),
            Err(NoLinks::Gone)
        ));
        assert!(matches!(
            open_no_links(&d.join("other.txt/x")),
            Err(NoLinks::Gone)
        ));
        assert!(matches!(
            open_no_links(&d.join("real/../other.txt")),
            Err(NoLinks::Other(_))
        ));
        assert!(matches!(
            open_no_links(Path::new("relative.txt")),
            Err(NoLinks::Other(_))
        ));
        // A file that is not a document of the portal has no host path.
        let f = open_no_links(&d.join("other.txt")).unwrap();
        assert_eq!(document_host_path(&f.fd), None);
        assert_eq!(
            device(f.fd.as_raw_fd()).unwrap(),
            std::fs::metadata(&d)
                .map(|m| std::os::unix::fs::MetadataExt::dev(&m))
                .unwrap()
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_a_folder_and_a_missing_name() {
        let d = scratch("open");
        std::fs::write(d.join("a.txt"), "x").unwrap();
        std::fs::create_dir(d.join("sub")).unwrap();
        let f = open_existing(&d.join("a.txt"), &[]).unwrap();
        assert!(!f.is_dir && f.writable && f.name == b"a.txt");
        let s = open_existing(&d.join("sub"), &[]).unwrap();
        assert!(s.is_dir);
        assert!(open_existing(&d.join("missing"), &[]).is_err());
        let (parent, name) = open_parent(&d.join("new.txt"), &[]).unwrap();
        assert_eq!(name, b"new.txt");
        assert!(fstat(parent.as_raw_fd()).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_final_link_is_followed_only_when_the_app_could_not_have_made_it() {
        let d = scratch("link");
        std::fs::write(d.join("real.txt"), "x").unwrap();
        symlink(d.join("real.txt"), d.join("notes.txt")).unwrap();
        symlink("real.txt", d.join("relative.txt")).unwrap();
        symlink(&d, d.join("loop")).unwrap();
        symlink("nowhere.txt", d.join("dangling")).unwrap();
        symlink("/proc/self/status", d.join("system")).unwrap();
        let mine = std::slice::from_ref(&d);
        // In a folder the app can write: refused, with the place it points to.
        let e = open_existing(&d.join("notes.txt"), mine).unwrap_err();
        assert_eq!(e.to_string(), format!("the file you chose is a link to {}: choose the original file (this app can write in that folder)", d.join("real.txt").display()));
        // In a folder it cannot write: the file it points to, as a plain file under its own name (also with a relative link).
        for l in ["notes.txt", "relative.txt"] {
            let o = open_existing(&d.join(l), &[]).unwrap_or_else(|e| panic!("{l}: {e:#}"));
            assert_eq!(
                (o.name.as_slice(), o.is_dir),
                (&b"real.txt"[..], false),
                "{l}"
            );
        }
        // A link to a folder, to nothing, or to a place of the system is refused with the reason.
        for (l, why) in [
            ("loop", "it does not point to a file"),
            ("dangling", "it points to nothing"),
            ("system", "it is a place of the system"),
        ] {
            let e = open_existing(&d.join(l), &[]).unwrap_err();
            assert!(
                e.to_string()
                    .starts_with("the file you chose is a link to ")
                    && e.to_string().ends_with(&format!("({why})")),
                "{l}: {e}"
            );
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_is_under_a_folder_the_app_can_write_is_given_as_a_real_path() {
        let d = scratch("roots");
        std::fs::create_dir_all(d.join("rw/sub")).unwrap();
        std::fs::create_dir_all(d.join("ro")).unwrap();
        std::fs::write(d.join("rw/sub/a.txt"), "x").unwrap();
        // The folder of the app is reached through a link of the system (like /home -> /var/home): both sides agree after `canonicalize`.
        symlink(d.join("rw"), d.join("via")).unwrap();
        let roots = vec![d.join("rw")];
        let real = std::fs::canonicalize(d.join("rw")).unwrap();
        assert_eq!(
            under_roots(&d.join("rw/sub/a.txt"), &roots),
            Some(real.join("sub/a.txt"))
        );
        assert_eq!(
            under_roots(&d.join("via/sub/a.txt"), &roots),
            Some(real.join("sub/a.txt"))
        );
        assert_eq!(
            under_roots(&d.join("rw/sub/not-yet.txt"), &roots),
            Some(real.join("sub/not-yet.txt")),
            "a name to create"
        );
        assert_eq!(
            under_roots(&d.join("rw/sub"), &roots),
            Some(real.join("sub")),
            "a folder"
        );
        // Elsewhere, under a folder the app cannot write, a missing folder, a path with `..`, a relative path: a document is made.
        assert_eq!(under_roots(&d.join("ro/x.txt"), &roots), None);
        assert_eq!(under_roots(&d.join("rw/missing/x.txt"), &roots), None);
        assert_eq!(under_roots(&d.join("rw/../ro/x.txt"), &roots), None);
        assert_eq!(under_roots(Path::new("rw/sub/a.txt"), &roots), None);
        assert_eq!(under_roots(&d.join("rw/sub/a.txt"), &[]), None);
        assert_eq!(
            real_uri(Path::new("/a b/\u{e9}.txt")),
            "file:///a%20b/%C3%A9.txt"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_link_to_a_hidden_place_of_the_home_folder_is_refused() {
        let home = scratch("home");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "k").unwrap();
        std::fs::create_dir_all(home.join("docs")).unwrap();
        std::fs::write(home.join("docs/a.txt"), "x").unwrap();
        let real = |p: &str| std::fs::canonicalize(home.join(p)).unwrap();
        assert_eq!(
            target_problem(&real(".ssh/id_ed25519"), Some(&home)),
            Some("it is in a hidden place of your home folder")
        );
        assert_eq!(target_problem(&real("docs/a.txt"), Some(&home)), None);
        assert_eq!(
            target_problem(Path::new("/proc/1/mem"), Some(&home)),
            Some("it is a place of the system")
        );
        assert_eq!(target_problem(Path::new("/srv/x.txt"), Some(&home)), None);
        assert_eq!(target_problem(&real("docs/a.txt"), None), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_link_in_a_parent_folder_is_accepted_unless_the_app_can_write_there() {
        let d = scratch("parent");
        std::fs::create_dir(d.join("real")).unwrap();
        std::fs::write(d.join("real/f.txt"), "x").unwrap();
        symlink(d.join("real"), d.join("via")).unwrap();
        // The link is in a folder the app cannot write: fine (a system or user setup, such as ~/Documents -> /data/docs).
        assert!(open_existing(&d.join("via/f.txt"), &[]).is_ok());
        assert!(open_existing(&d.join("via/f.txt"), &[PathBuf::from("/nonexistent")]).is_ok());
        // The app can write in the folder that holds the link: refused.
        let e = open_existing(&d.join("via/f.txt"), std::slice::from_ref(&d)).unwrap_err();
        assert_eq!(e.to_string(), LINK_MESSAGE);
        // A link made in a folder the app cannot write is not its doing.
        assert!(open_existing(&d.join("real/f.txt"), std::slice::from_ref(&d)).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_is_not_a_file_or_a_folder_is_refused() {
        let e = open_existing(Path::new("/dev/null"), &[]).unwrap_err();
        assert!(e.to_string().contains("not a file or a folder"), "{e}");
        assert!(open_existing(Path::new("relative"), &[]).is_err());
        assert!(open_existing(Path::new("/"), &[]).is_err());
    }

    /// PP-05: the check for links and the open were two looks at one name. A folder swapped for a link in between was followed.
    #[test]
    fn a_folder_swapped_for_a_link_between_the_check_and_the_open_is_not_followed() {
        let d = scratch("race");
        let (w, secret) = (d.join("w"), d.join("secret"));
        std::fs::create_dir_all(w.join("sub")).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(w.join("sub/f.txt"), "mine").unwrap();
        std::fs::write(secret.join("f.txt"), "stolen").unwrap();
        let swap = {
            let (w, secret) = (w.clone(), secret.clone());
            let mut done = false;
            move || {
                if !done {
                    done = true;
                    std::fs::rename(w.join("sub"), w.join("sub.orig")).unwrap();
                    symlink(&secret, w.join("sub")).unwrap();
                }
            }
        };
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(swap)));
        let r = open_existing(&w.join("sub/f.txt"), std::slice::from_ref(&w));
        HOOK.with(|h| *h.borrow_mut() = None);
        if let Ok(o) = r {
            let real = std::fs::read_link(format!("/proc/self/fd/{}", o.fd.as_raw_fd())).unwrap();
            assert!(
                !real.starts_with(&secret),
                "the file of the other folder was opened: {}",
                real.display()
            );
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
