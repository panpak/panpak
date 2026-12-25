// SPDX-License-Identifier: MIT OR Apache-2.0
//! A file that is there whole or not at all, and work folders that nobody leaves behind.
//!
//! `OutFile`: a package is written to a file with no name (`O_TMPFILE`), which gets its name when it is complete and on the disk. A stop at any moment (Ctrl+C, a kill, a
//! power cut) leaves no file, and the package that was there before is untouched. Where the file system has no nameless files (FAT, some network folders) the file has a name
//! of its own beside the result, `.<name>.panpak-partial-XXXXXX`, locked by the one who writes it; on a disk of this computer the next run for the same result takes away the
//! ones that nobody holds.
//!
//! `HeldDir`: a work folder that its process holds with a lock on the folder itself. The kernel lets the lock go when the process ends, however it ends, so a folder of ours
//! that nobody holds is abandoned: a process number would not say it, since another process can have it by then. A lock tells only of this computer, so on a network folder
//! nothing is ever taken for abandoned.
//!
//! Ctrl+C, the end of the session and a polite kill take the named things away at once (`interrupt`).

use anyhow::{ensure, Context, Result};
use std::{
    ffi::{CString, OsStr, OsString},
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
};

fn cstr(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// Take the lock of an open file or folder without waiting. `Ok(false)`: somebody holds it.
fn try_lock(f: &File) -> io::Result<bool> {
    // SAFETY: flock on a descriptor that `f` owns.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    match io::Error::last_os_error() {
        e if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        e => Err(e),
    }
}

/// Is the file or folder on a disk of this computer? On a network folder, or behind a program (FUSE), a lock can be of this computer alone, and whoever works from another
/// one is not seen. Anything that is not known is taken for one of those.
fn is_local(f: &File) -> bool {
    // ext2/3/4, btrfs, xfs, f2fs, bcachefs, zfs, tmpfs, overlayfs, FAT, exFAT, NTFS (the driver of the kernel).
    const LOCAL: [u64; 11] = [
        0xef53,
        0x9123_683e,
        0x5846_5342,
        0xf2f5_2010,
        0xca45_1a4e,
        0x2fc1_2fc1,
        0x0102_1994,
        0x794c_7630,
        0x4d44,
        0x2011_bab0,
        0x7366_746e,
    ];
    // SAFETY: fstatfs(2) on a descriptor that `f` owns, into a zeroed struct of the right type.
    unsafe {
        let mut st: libc::statfs = std::mem::zeroed();
        libc::fstatfs(f.as_raw_fd(), &mut st) == 0
            && LOCAL.contains(&(st.f_type as u64 & 0xffff_ffff))
    }
}

/// Open a path only to look at what it is: the kernel follows links by its rules, and nothing waits or changes. (Not with `custom_flags`: for musl `O_PATH` is an access mode,
/// which the standard library takes out of them without a word.)
fn look_at(path: &Path) -> io::Result<File> {
    let c = cstr(path)?;
    // SAFETY: open(2) with a NUL-terminated path.
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a descriptor that was just opened, owned by nobody else.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Is the thing at `path` still the one that `f` has open? (Between the making of a name and its lock, somebody could have taken it for abandoned.)
fn still_there(f: &File, path: &Path) -> bool {
    match (f.metadata(), std::fs::symlink_metadata(path)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// `name` is `prefix` and six letters or digits, as `mkstemp` and `mkdtemp` make them.
fn is_made_from(name: &OsStr, prefix: &OsStr) -> bool {
    name.as_bytes()
        .strip_prefix(prefix.as_bytes())
        .is_some_and(|r| r.len() == 6 && r.iter().all(u8::is_ascii_alphanumeric))
}

/// Take away the things in `dir` with a name made from `prefix` that are ours (a file or a folder of this user, never a link) and that nobody holds. Returns their paths.
fn sweep(dir: &Path, prefix: &OsStr, folders: bool, dry_run: bool) -> Vec<PathBuf> {
    let mut gone = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return gone;
    };
    for e in rd.flatten() {
        if !is_made_from(&e.file_name(), prefix) {
            continue;
        }
        let path = e.path();
        let kind = if folders {
            libc::O_DIRECTORY
        } else {
            libc::O_RDWR
        };
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | kind;
        let Ok(c) = cstr(&path) else { continue };
        // SAFETY: open(2) with a NUL-terminated path.
        let fd = unsafe { libc::open(c.as_ptr(), flags) };
        if fd < 0 {
            continue;
        }
        // SAFETY: a descriptor that was just opened, owned by nobody else.
        let f = unsafe { File::from_raw_fd(fd) };
        // SAFETY: geteuid has no conditions.
        let ours = f.metadata().is_ok_and(|m| {
            m.uid() == unsafe { libc::geteuid() }
                && (if folders { m.is_dir() } else { m.is_file() })
        });
        // The lock stays held while the thing goes, so that two runs do not take it together.
        if !ours || !is_local(&f) || !try_lock(&f).unwrap_or(false) || !still_there(&f, &path) {
            continue;
        }
        let done = dry_run
            || if folders {
                std::fs::remove_dir_all(&path).is_ok()
            } else {
                std::fs::remove_file(&path).is_ok()
            };
        if done {
            gone.push(path);
        }
    }
    gone
}

/// A private folder (0700) that this process holds: it goes when the value is dropped, at a Ctrl+C, or, when the process was killed, with the next `abandoned`.
pub struct HeldDir {
    path: PathBuf,
    _lock: Option<File>,
    _guard: interrupt::Guard,
}

/// The beginning of the name of a held folder. The folders of an earlier panpak (`unpack-XXXXXX`) have another one: nothing says whether their process lives.
const HELD: &str = "held-";
/// Of a folder that is not on a disk of this computer, or that could not be locked: never taken for abandoned, only named by the collection.
pub const NOT_HELD: &str = "work-";

impl HeldDir {
    pub fn new_in(base: &Path) -> Result<HeldDir> {
        // Asked before the name: the computer that shares the folder sees it as one of its own disks.
        let local = look_at(base).is_ok_and(|f| is_local(&f));
        for _ in 0..16 {
            let mut template = base
                .join(format!("{}XXXXXX", if local { HELD } else { NOT_HELD }))
                .into_os_string()
                .into_vec();
            template.push(0);
            // SAFETY: mkdtemp(3) rewrites the XXXXXX of a NUL-terminated buffer that this function owns.
            let r = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
            ensure!(
                !r.is_null(),
                "cannot make a temporary folder: {}",
                io::Error::last_os_error()
            );
            template.pop();
            let path = PathBuf::from(OsString::from_vec(template));
            // Until it is locked, another run may take the new folder for abandoned: then one more is made.
            let f = match File::open(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                r => r.with_context(|| format!("open {}", path.display()))?,
            };
            let guard = interrupt::on_interrupt(&path, &f);
            // A lock says something only where every user of the folder asks the same kernel: on a network folder another computer may be at work.
            if !local {
                return Ok(HeldDir {
                    path,
                    _lock: None,
                    _guard: guard,
                });
            }
            match try_lock(&f) {
                Ok(true) if still_there(&f, &path) => {
                    return Ok(HeldDir {
                        path,
                        _lock: Some(f),
                        _guard: guard,
                    })
                }
                Ok(_) => continue,
                // No locks here: a name that is never taken for abandoned.
                Err(_) => {
                    let end =
                        path.file_name().unwrap_or_default().as_bytes()[HELD.len()..].to_vec();
                    let mut name = OsString::from(NOT_HELD);
                    name.push(OsStr::from_bytes(&end));
                    let to = base.join(name);
                    std::fs::rename(&path, &to).context("name the work folder")?;
                    return Ok(HeldDir {
                        _guard: interrupt::on_interrupt(&to, &f),
                        path: to,
                        _lock: None,
                    });
                }
            }
        }
        anyhow::bail!(
            "another program takes every new folder of {}",
            base.display()
        )
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Take away (or with `dry_run` only name) the held folders in `base` whose process is gone.
    pub fn abandoned(base: &Path, dry_run: bool) -> Vec<PathBuf> {
        sweep(base, OsStr::new(HELD), true, dry_run)
    }
}

impl Drop for HeldDir {
    fn drop(&mut self) {
        // Does not follow links. The lock goes after it, with the field.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

enum Name {
    /// No name yet.
    None,
    /// A name beside the result, which goes if the file is not finished.
    Partial(PathBuf, interrupt::Guard),
    /// Not a regular file (`/dev/stdout`), or a folder that takes no new file: written as it is, as any program does.
    Direct,
}

/// A file that gets its name when it is whole.
pub struct OutFile {
    file: File,
    dest: PathBuf,
    name: Name,
}

fn folder_of(dest: &Path) -> PathBuf {
    match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Can `dest` be the name of a file? Asked before the work, since the name is given after it.
pub fn check_name(dest: &Path) -> io::Result<()> {
    let bytes = dest.as_os_str().as_bytes();
    if bytes.ends_with(b"/") || dest.file_name().is_none() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if dest.file_name().is_some_and(|n| n.len() > 255) {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    Ok(())
}

/// The beginning of the name of a partial file for `dest`; `swept`: of the kind that the next run takes away when nobody holds it.
fn partial_prefix(dest: &Path, swept: bool) -> OsString {
    let mut n = OsString::from(".");
    // A name has at most 255 bytes: the end of a long one is left out.
    let full = dest.file_name().unwrap_or_default().as_bytes();
    n.push(OsStr::from_bytes(&full[..full.len().min(200)]));
    n.push(if swept {
        ".panpak-partial-"
    } else {
        ".panpak-part-"
    });
    n
}

impl OutFile {
    pub fn create(dest: &Path) -> Result<OutFile> {
        let said = format!("create {}", dest.display());
        // Whatever the kernel says of the path as it was given comes first: in a folder that everybody writes it refuses to follow the link of another user, and a path
        // resolved here would go round that. Only a look: it waits for nobody at a named pipe, and has no effect on one.
        let old = match look_at(dest) {
            Ok(f) => Some(f.metadata().with_context(|| said.clone())?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e).context(said),
        };
        let mut dest = dest.to_path_buf();
        let is_link = std::fs::symlink_metadata(&dest).is_ok_and(|m| m.is_symlink());
        // SAFETY: geteuid has no conditions.
        let me = unsafe { libc::geteuid() };
        match &old {
            // `/dev/stdout`, a pipe of the shell, a device: nothing to replace. The file of another user that this one may write: it stays theirs. Written as any program does.
            Some(m) if !m.is_file() || m.uid() != me => return Self::direct(dest).context(said),
            Some(m) => {
                // A file that the person may not write is not replaced, though its folder would allow it.
                let f = {
                    use std::os::unix::fs::OpenOptionsExt;
                    File::options()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&dest)
                        .with_context(|| said.clone())?
                };
                // A link stays a link: the file that it names is the one replaced, when it is still the one that was looked at.
                if is_link {
                    dest = std::fs::canonicalize(&dest).with_context(|| said.clone())?;
                }
                let now = std::fs::symlink_metadata(&dest).with_context(|| said.clone())?;
                let opened = f.metadata().with_context(|| said.clone())?;
                let id = |m: &std::fs::Metadata| (m.dev(), m.ino());
                ensure!(
                    id(&now) == id(m) && id(&opened) == id(m),
                    "{said}: the file changed meanwhile"
                );
            }
            // A link that leads to nothing yet: the kernel makes the file, or refuses.
            None if is_link => return Self::direct(dest).context(said),
            None => {}
        }
        check_name(&dest).with_context(|| said.clone())?;
        let dir = folder_of(&dest);
        let local = look_at(&dir).is_ok_and(|f| is_local(&f));
        if local {
            sweep(&dir, &partial_prefix(&dest, true), false, false);
        }
        // The name is given through /proc: without it there is no use in a nameless file.
        if Path::new("/proc/self/fd").is_dir() {
            if let Ok(file) = nameless(&dir) {
                return Ok(OutFile {
                    file,
                    dest,
                    name: Name::None,
                });
            }
        }
        match partial(&dir, &dest, local) {
            Ok((file, path, guard)) => Ok(OutFile {
                file,
                dest,
                name: Name::Partial(path, guard),
            }),
            // A result that can be written, in a folder where nothing new can be made: the only way is to write over it. Any other trouble (no space, too many open files)
            // leaves it as it is.
            Err(e) if old.is_some() && e.kind() == io::ErrorKind::PermissionDenied => {
                Self::direct(dest).context(said)
            }
            Err(e) => Err(e).context(said),
        }
    }

    /// Opened once: whoever reads from a named pipe takes the first close for the end.
    fn direct(dest: PathBuf) -> io::Result<OutFile> {
        Ok(OutFile {
            file: File::create(&dest)?,
            dest,
            name: Name::Direct,
        })
    }

    /// The file is whole: on the disk first, then its name. `mode` is what the file gets, when it is not the usual one.
    pub fn finish(self, mode: Option<u32>) -> Result<()> {
        let said = format!("write {}", self.dest.display());
        self.place(mode).with_context(|| said)
    }

    fn place(mut self, mode: Option<u32>) -> io::Result<()> {
        self.file.flush()?;
        if let Some(m) = mode.filter(|_| self.file.metadata().is_ok_and(|m| m.is_file())) {
            self.file.set_permissions(PermissionsExt::from_mode(m))?;
        }
        let dir = folder_of(&self.dest);
        match std::mem::replace(&mut self.name, Name::Direct) {
            Name::Direct => return Ok(()),
            Name::None => {
                self.file.sync_all()?;
                // Asked to end meanwhile: what this file was made from may be half gone, and the earlier result stays.
                interrupt::wait_if_asked();
                if let Err(e) = give_name(&self.file, &self.dest) {
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                    // A name is not taken from another file in one step: a name beside it first, then the rename, which is one step. A stop between the two leaves the
                    // earlier result, and a file that the next run takes away.
                    let _ = try_lock(&self.file);
                    let local = is_local(&self.file);
                    let beside = loop {
                        let p = dir.join(beside_name(&self.dest, local)?);
                        match give_name(&self.file, &p) {
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                            r => break r.map(|()| p)?,
                        }
                    };
                    let _guard = interrupt::on_interrupt(&beside, &self.file);
                    interrupt::wait_if_asked();
                    std::fs::rename(&beside, &self.dest).inspect_err(|_| {
                        let _ = std::fs::remove_file(&beside);
                    })?;
                }
            }
            Name::Partial(path, _guard) => {
                self.file
                    .sync_all()
                    .and_then(|()| {
                        interrupt::wait_if_asked();
                        std::fs::rename(&path, &self.dest)
                    })
                    .inspect_err(|_| {
                        let _ = std::fs::remove_file(&path);
                    })?;
            }
        }
        // The name reaches the disk too. Some file systems do not sync a folder: the file is whole all the same.
        let _ = File::open(&dir).and_then(|d| d.sync_all());
        Ok(())
    }
}

impl Write for OutFile {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.file.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Drop for OutFile {
    fn drop(&mut self) {
        if let Name::Partial(path, _) = &self.name {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn nameless(dir: &Path) -> io::Result<File> {
    let c = cstr(dir)?;
    let flags = libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC;
    // SAFETY: open(2) with a NUL-terminated path; with O_TMPFILE the mode is read.
    let fd = unsafe { libc::open(c.as_ptr(), flags, 0o666 as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a descriptor that was just opened, owned by nobody else.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Give a name to a nameless file; an error when the name is taken.
fn give_name(f: &File, path: &Path) -> io::Result<()> {
    let from = cstr(Path::new(&format!("/proc/self/fd/{}", f.as_raw_fd())))?;
    let to = cstr(path)?;
    // SAFETY: linkat(2) with two NUL-terminated paths.
    let r = unsafe {
        libc::linkat(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn beside_name(dest: &Path, swept: bool) -> io::Result<OsString> {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut r = [0u8; 6];
    // SAFETY: getrandom(2) fills at most the length of the buffer that is passed.
    if unsafe { libc::getrandom(r.as_mut_ptr().cast(), r.len(), 0) } != r.len() as isize {
        return Err(io::Error::last_os_error());
    }
    let mut n = partial_prefix(dest, swept);
    let end: Vec<u8> = r.iter().map(|b| LETTERS[*b as usize % 36]).collect();
    n.push(OsStr::from_bytes(&end));
    Ok(n)
}

/// A new file with a name beside the result, locked by this process. `local`: in a folder of a disk of this computer.
fn partial(dir: &Path, dest: &Path, local: bool) -> io::Result<(File, PathBuf, interrupt::Guard)> {
    for _ in 0..16 {
        let path = dir.join(beside_name(dest, local)?);
        let f = match File::options().write(true).create_new(true).open(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        };
        let guard = interrupt::on_interrupt(&path, &f);
        // Where there are no locks nobody can take it for abandoned either.
        if !matches!(try_lock(&f), Ok(false)) && still_there(&f, &path) {
            return Ok((f, path, guard));
        }
        let _ = std::fs::remove_file(&path);
    }
    Err(io::Error::other(
        "another program takes every new file of this folder",
    ))
}

/// What to take away when the person or the system asks the program to end.
pub mod interrupt {
    use std::{
        fs::File,
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, AtomicI32, Ordering},
            Mutex, Once,
        },
        time::Duration,
    };

    static THINGS: Mutex<Vec<Thing>> = Mutex::new(Vec::new());
    static PIPE: AtomicI32 = AtomicI32::new(-1);
    static ASKED: AtomicBool = AtomicBool::new(false);
    static START: Once = Once::new();
    const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    /// A file or a folder of this process, known by what it is and not only by its path: somebody who writes in the same folder can put another thing there.
    #[derive(Clone, PartialEq)]
    pub(super) struct Thing {
        path: PathBuf,
        is_dir: bool,
        id: (u64, u64),
    }

    impl Thing {
        pub(super) fn new(path: &Path, f: &File) -> Option<Thing> {
            let m = f.metadata().ok()?;
            Some(Thing {
                // The whole path: the folder of the process may change.
                path: std::path::absolute(path).ok()?,
                is_dir: m.is_dir(),
                id: (m.dev(), m.ino()),
            })
        }

        /// Take it away; a few tries, since the program may still be writing in it.
        pub(super) fn take_away(&self) {
            for _ in 0..100 {
                let same = std::fs::symlink_metadata(&self.path)
                    .is_ok_and(|m| m.is_dir() == self.is_dir && (m.dev(), m.ino()) == self.id);
                if !same {
                    return;
                }
                let r = if self.is_dir {
                    std::fs::remove_dir_all(&self.path)
                } else {
                    std::fs::remove_file(&self.path)
                };
                if r.is_err() {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }

    /// While it lives, its thing goes at an interrupt.
    pub struct Guard(Option<Thing>);

    impl Drop for Guard {
        fn drop(&mut self) {
            if let (Ok(mut t), Some(mine)) = (THINGS.lock(), &self.0) {
                t.retain(|x| x != mine);
            }
        }
    }

    /// `f` is the thing at `path`, open.
    pub fn on_interrupt(path: &Path, f: &File) -> Guard {
        START.call_once(start);
        let thing = Thing::new(path, f);
        if let (Ok(mut t), Some(mine)) = (THINGS.lock(), &thing) {
            t.push(mine.clone());
        }
        Guard(thing)
    }

    /// The program is being ended: an error that comes from what is taken away under its feet is not one to print, and nothing more gets its name. Does not return then.
    pub fn wait_if_asked() {
        while ASKED.load(Ordering::SeqCst) {
            std::thread::park();
        }
    }

    extern "C" fn told(signal: libc::c_int) {
        ASKED.store(true, Ordering::SeqCst);
        let b = signal as u8;
        // Only what a handler may do: one byte into the pipe. A second Ctrl+C or kill finds the default action and ends the program at once. The hang-up is ignored from here:
        // the end of a session sends it right after the request to end, and a terminal that is closed can send it twice.
        // SAFETY: signal(2) and write(2) are async-signal-safe; the byte is on the stack.
        unsafe {
            for s in SIGNALS {
                let hup = s == libc::SIGHUP;
                libc::signal(s, if hup { libc::SIG_IGN } else { libc::SIG_DFL });
            }
            libc::write(PIPE.load(Ordering::SeqCst), (&b as *const u8).cast(), 1);
        }
    }

    fn start() {
        let mut fds = [-1i32; 2];
        // SAFETY: pipe2(2) fills the two descriptors.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return;
        }
        PIPE.store(fds[1], Ordering::SeqCst);
        let read_end = fds[0];
        let ok = std::thread::Builder::new()
            .name("interrupt".into())
            .spawn(move || {
                let mut b = 0u8;
                // SAFETY: read(2) of one byte into a variable of this thread.
                while unsafe { libc::read(read_end, (&mut b as *mut u8).cast(), 1) } != 1 {}
                let things = THINGS.lock().map(|t| t.clone()).unwrap_or_default();
                for t in things {
                    t.take_away();
                }
                // End as the signal would have ended it, so that who started it knows. The first process of a container gets no signal that way: it ends by itself.
                // SAFETY: a signal to this process, with its default action, then the end of the process.
                unsafe {
                    libc::signal(b as libc::c_int, libc::SIG_DFL);
                    libc::kill(libc::getpid(), b as libc::c_int);
                    std::thread::sleep(Duration::from_millis(200));
                    libc::_exit(128 + b as libc::c_int);
                }
            })
            .is_ok();
        if !ok {
            return;
        }
        for s in SIGNALS {
            // SAFETY: a handler that only does what is allowed in one. A signal that is ignored (nohup) stays ignored.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(s, std::ptr::null(), &mut old);
                if old.sa_sigaction != libc::SIG_IGN {
                    libc::signal(s, told as extern "C" fn(libc::c_int) as libc::sighandler_t);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::treewriter::TempTree;

    fn dir() -> TempTree {
        TempTree::new("panpak-outfile").unwrap()
    }
    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_file_has_its_name_only_when_it_is_whole() {
        let d = dir();
        let out = d.path().join("a.panpak");
        let mut f = OutFile::create(&out).unwrap();
        f.write_all(b"half").unwrap();
        assert!(names(d.path())
            .iter()
            .all(|n| n.contains("panpak-partial-")));
        drop(f);
        assert!(names(d.path()).is_empty(), "nothing is left");
        for (text, mode) in [("one", Some(0o755)), ("two", Some(0o755)), ("three", None)] {
            let mut f = OutFile::create(&out).unwrap();
            f.write_all(text.as_bytes()).unwrap();
            f.finish(mode).unwrap();
            assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
            assert_eq!(names(d.path()), ["a.panpak"]);
            let got = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
            assert!(mode.is_none_or(|m| got == m) && (mode.is_some() || got & 0o111 == 0));
        }
    }

    #[test]
    fn without_nameless_files_the_partial_one_is_beside_the_result_and_locked() {
        let d = dir();
        let out = d.path().join("a.panpak");
        std::fs::write(&out, "before").unwrap();
        let (file, path, guard) = partial(d.path(), &out, true).unwrap();
        let mut f = OutFile {
            file,
            dest: out.clone(),
            name: Name::Partial(path.clone(), guard),
        };
        f.write_all(b"half").unwrap();
        let prefix = partial_prefix(&out, true);
        assert!(
            sweep(d.path(), &prefix, false, false).is_empty(),
            "somebody holds it"
        );
        f.finish(Some(0o755)).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "half");
        assert_eq!(names(d.path()), ["a.panpak"]);
        // On a network folder it has a name that no run takes away, on whatever computer.
        let (_file, path, guard) = partial(d.path(), &out, false).unwrap();
        assert!(is_made_from(
            path.file_name().unwrap(),
            &partial_prefix(&out, false)
        ));
        assert!(!is_made_from(path.file_name().unwrap(), &prefix));
        std::fs::remove_file(&path).unwrap();
        drop(guard);
        // One that nobody holds goes at the next run; the ones of another result, a link and a name that is not ours stay.
        let left = d.path().join(".a.panpak.panpak-partial-abc123");
        std::fs::write(&left, "x").unwrap();
        let others = [
            ".a.panpak.panpak-partial-abc12",
            ".a.panpak.panpak-partial-abc-23",
            ".b.panpak.panpak-partial-abc123",
        ];
        for o in others {
            std::fs::write(d.path().join(o), "x").unwrap();
        }
        std::os::unix::fs::symlink(&out, d.path().join(".a.panpak.panpak-partial-link00")).unwrap();
        assert_eq!(sweep(d.path(), &prefix, false, false), [left]);
        assert_eq!(names(d.path()).len(), 5);
    }

    #[test]
    fn a_link_stays_a_link_and_a_device_is_written_as_it_is() {
        let d = dir();
        let (real, link) = (d.path().join("real"), d.path().join("link"));
        std::fs::write(&real, "before").unwrap();
        std::os::unix::fs::symlink("real", &link).unwrap();
        let mut f = OutFile::create(&link).unwrap();
        f.write_all(b"after").unwrap();
        f.finish(None).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "after");
        let mut f = OutFile::create(Path::new("/dev/null")).unwrap();
        f.write_all(b"x").unwrap();
        f.finish(None).unwrap();
        assert!(OutFile::create(d.path()).is_err(), "a folder");
        assert!(OutFile::create(&d.path().join("new/")).is_err(), "a folder");
        // A link that leads to nothing yet: its file is made. A pipe of the shell is a link to something that has no path.
        std::os::unix::fs::symlink("not-yet", d.path().join("link2")).unwrap();
        let mut f = OutFile::create(&d.path().join("link2")).unwrap();
        f.write_all(b"new").unwrap();
        f.finish(None).unwrap();
        assert_eq!(std::fs::read(d.path().join("not-yet")).unwrap(), b"new");
        let mut fds = [0i32; 2];
        // SAFETY: pipe2(2) fills the two descriptors, which the files below own.
        let (mut r, w) = unsafe {
            assert_eq!(libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC), 0);
            (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1]))
        };
        let mut f =
            OutFile::create(Path::new(&format!("/proc/self/fd/{}", w.as_raw_fd()))).unwrap();
        f.write_all(b"piped").unwrap();
        f.finish(None).unwrap();
        drop(w);
        // A named pipe with one reader, which takes the first close for the end.
        let fifo = d.path().join("fifo");
        // SAFETY: mkfifo(3) with a NUL-terminated path.
        assert_eq!(
            unsafe { libc::mkfifo(cstr(&fifo).unwrap().as_ptr(), 0o600) },
            0
        );
        let reader = {
            let fifo = fifo.clone();
            std::thread::spawn(move || std::fs::read_to_string(fifo).unwrap())
        };
        let mut f = OutFile::create(&fifo).unwrap();
        f.write_all(b"through").unwrap();
        f.finish(Some(0o755)).unwrap();
        assert_eq!(reader.join().unwrap(), "through");
        let mut got = String::new();
        io::Read::read_to_string(&mut r, &mut got).unwrap();
        assert_eq!(got, "piped");
    }

    #[test]
    fn a_long_name_is_said_at_once_and_a_folder_that_takes_nothing_new_is_written_in_place() {
        let d = dir();
        let long = d.path().join("n".repeat(255));
        let mut f = OutFile::create(&long).unwrap();
        f.write_all(b"x").unwrap();
        f.finish(None).unwrap();
        let mut f = OutFile::create(&long).unwrap();
        f.write_all(b"y").unwrap();
        f.finish(None).unwrap();
        assert_eq!(std::fs::read(&long).unwrap(), b"y");
        assert!(OutFile::create(&d.path().join("n".repeat(256))).is_err());
        assert_eq!(names(d.path()).len(), 1);
        // A folder that takes nothing new (root writes everywhere): an existing result is written over, a new one is an error.
        // SAFETY: geteuid has no conditions.
        let root = unsafe { libc::geteuid() } == 0;
        let set = |m| std::fs::set_permissions(d.path(), PermissionsExt::from_mode(m)).unwrap();
        set(0o500);
        let old = OutFile::create(&long).map(|mut f| {
            f.write_all(b"z").unwrap();
            f.finish(None).unwrap();
        });
        let new = OutFile::create(&d.path().join("new"));
        set(0o700);
        assert!(old.is_ok() && (root || new.is_err()));
        assert_eq!(std::fs::read(&long).unwrap(), b"z");
    }

    #[test]
    fn at_an_interrupt_only_the_thing_itself_goes() {
        let d = dir();
        let (p, theirs) = (d.path().join("p"), d.path().join("theirs"));
        std::fs::create_dir(&theirs).unwrap();
        std::fs::write(theirs.join("kept"), "x").unwrap();
        let f = File::create(&p).unwrap();
        let thing = interrupt::Thing::new(&p, &f).unwrap();
        // Somebody puts a folder, then another file, where the file was.
        std::fs::rename(&p, d.path().join("away")).unwrap();
        std::fs::rename(&theirs, &p).unwrap();
        thing.take_away();
        assert!(p.join("kept").exists());
        std::fs::rename(&p, &theirs).unwrap();
        std::fs::write(&p, "another").unwrap();
        thing.take_away();
        assert!(p.exists());
        std::fs::rename(d.path().join("away"), &p).unwrap();
        thing.take_away();
        assert!(!p.exists() && theirs.join("kept").exists());
    }

    #[test]
    fn a_held_folder_is_abandoned_only_when_its_process_let_it_go() {
        let d = dir();
        let h = HeldDir::new_in(d.path()).unwrap();
        std::fs::write(h.path().join("x"), "x").unwrap();
        // Of an earlier panpak, a link, and names that are not ours: nobody holds them, and they stay.
        std::fs::create_dir(d.path().join("unpack-abc123")).unwrap();
        std::fs::create_dir(d.path().join("held-abc")).unwrap();
        std::fs::write(d.path().join("held-file00"), "x").unwrap();
        std::os::unix::fs::symlink("/", d.path().join("held-link00")).unwrap();
        assert!(HeldDir::abandoned(d.path(), false).is_empty());
        let left = d.path().join("held-abc123");
        std::fs::create_dir_all(left.join("sub")).unwrap();
        assert_eq!(
            HeldDir::abandoned(d.path(), true),
            std::slice::from_ref(&left)
        );
        assert!(left.exists(), "a dry run takes nothing");
        assert_eq!(
            HeldDir::abandoned(d.path(), false),
            std::slice::from_ref(&left)
        );
        assert!(!left.exists() && h.path().join("x").exists());
        let p = h.path().to_path_buf();
        drop(h);
        assert!(!p.exists());
        assert_eq!(names(d.path()).len(), 4);
    }
}
