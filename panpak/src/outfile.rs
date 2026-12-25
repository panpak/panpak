// SPDX-License-Identifier: MIT OR Apache-2.0
//! A file that is there whole or not at all, and work folders that nobody leaves behind.
//!
//! `OutFile`: a package is written to a file with no name (`O_TMPFILE`), which gets its name when it is complete and on the disk. A stop at any moment (Ctrl+C, a kill, a
//! power cut) leaves no file, and the package that was there before is untouched. Where the file system has no nameless files (FAT, some network folders) the file has a name
//! of its own beside the result, `.<name>.panpak-partial-XXXXXX`, locked by the one who writes it; the next run for the same result takes away the ones that nobody holds.
//!
//! `HeldDir`: a work folder that its process holds with a lock on the folder itself. The kernel lets the lock go when the process ends, however it ends, so a folder of ours
//! that nobody holds is abandoned: a process number would not say it, since another process can have it by then.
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
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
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
        let kind = if folders { libc::O_DIRECTORY } else { 0 };
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | kind;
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
        if !ours || !try_lock(&f).unwrap_or(false) || !still_there(&f, &path) {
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
/// Of a folder that could not be locked (some network folders): never taken for abandoned.
const NOT_HELD: &str = "work-";

impl HeldDir {
    pub fn new_in(base: &Path) -> Result<HeldDir> {
        for prefix in [HELD, HELD, HELD, NOT_HELD] {
            let mut template = base
                .join(format!("{prefix}XXXXXX"))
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
            let guard = interrupt::on_interrupt(&path);
            if prefix == NOT_HELD {
                return Ok(HeldDir {
                    path,
                    _lock: None,
                    _guard: guard,
                });
            }
            let f = File::open(&path).with_context(|| format!("open {}", path.display()))?;
            if try_lock(&f).unwrap_or(false) && still_there(&f, &path) {
                return Ok(HeldDir {
                    path,
                    _lock: Some(f),
                    _guard: guard,
                });
            }
            // No lock here, or a collection took the new folder in between: again.
            let _ = std::fs::remove_dir(&path);
        }
        unreachable!("the last name needs no lock")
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

fn partial_prefix(dest: &Path) -> OsString {
    let mut n = OsString::from(".");
    // A name has at most 255 bytes: the end of a long one is left out.
    let full = dest.file_name().unwrap_or_default().as_bytes();
    n.push(OsStr::from_bytes(&full[..full.len().min(200)]));
    n.push(".panpak-partial-");
    n
}

impl OutFile {
    pub fn create(dest: &Path) -> Result<OutFile> {
        // A link to the result stays a link: the file that it names is the one replaced.
        let dest = match std::fs::symlink_metadata(dest) {
            Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(dest)
                .with_context(|| format!("follow the link {}", dest.display()))?,
            _ => dest.to_path_buf(),
        };
        let direct = |dest: PathBuf| -> Result<OutFile> {
            let file = File::create(&dest).with_context(|| format!("create {}", dest.display()))?;
            Ok(OutFile {
                file,
                dest,
                name: Name::Direct,
            })
        };
        let there = std::fs::metadata(&dest).ok();
        if let Some(m) = &there {
            let t = m.file_type();
            if t.is_char_device() || t.is_block_device() || t.is_fifo() || t.is_socket() {
                return direct(dest);
            }
            // A file that the person may not write is not replaced, though its folder would allow it; a folder is said as such.
            File::options()
                .write(true)
                .open(&dest)
                .with_context(|| format!("create {}", dest.display()))?;
        }
        let dir = match dest.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        sweep(&dir, &partial_prefix(&dest), false, false);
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
        match partial(&dir, &dest) {
            Ok((file, path, guard)) => Ok(OutFile {
                file,
                dest,
                name: Name::Partial(path, guard),
            }),
            // A folder that takes no new file, with a result in it that can be written.
            Err(_) if there.is_some() => direct(dest),
            Err(e) => Err(e).with_context(|| format!("create {}", dest.display())),
        }
    }

    /// The file is whole: on the disk first, then its name. `mode` is what the file gets, when it is not the usual one.
    pub fn finish(self, mode: Option<u32>) -> Result<()> {
        let said = format!("write {}", self.dest.display());
        self.place(mode).with_context(|| said)
    }

    fn place(mut self, mode: Option<u32>) -> io::Result<()> {
        self.file.flush()?;
        if let Some(m) = mode {
            self.file.set_permissions(PermissionsExt::from_mode(m))?;
        }
        let dir = self
            .dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        match std::mem::replace(&mut self.name, Name::Direct) {
            Name::Direct => return Ok(()),
            Name::None => {
                self.file.sync_all()?;
                if let Err(e) = give_name(&self.file, &self.dest) {
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                    // A name is not taken from another file in one step: a name beside it first, then the rename, which is one step. A stop between the two leaves the
                    // earlier result, and a file that the next run takes away.
                    try_lock(&self.file)?;
                    let beside = loop {
                        let p = dir.join(beside_name(&self.dest)?);
                        match give_name(&self.file, &p) {
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                            r => break r.map(|()| p)?,
                        }
                    };
                    let _guard = interrupt::on_interrupt(&beside);
                    std::fs::rename(&beside, &self.dest).inspect_err(|_| {
                        let _ = std::fs::remove_file(&beside);
                    })?;
                }
            }
            Name::Partial(path, _guard) => {
                self.file
                    .sync_all()
                    .and_then(|()| std::fs::rename(&path, &self.dest))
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

fn beside_name(dest: &Path) -> io::Result<OsString> {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut r = [0u8; 6];
    // SAFETY: getrandom(2) fills at most the length of the buffer that is passed.
    if unsafe { libc::getrandom(r.as_mut_ptr().cast(), r.len(), 0) } != r.len() as isize {
        return Err(io::Error::last_os_error());
    }
    let mut n = partial_prefix(dest);
    let end: Vec<u8> = r.iter().map(|b| LETTERS[*b as usize % 36]).collect();
    n.push(OsStr::from_bytes(&end));
    Ok(n)
}

/// A new file with a name beside the result, locked by this process.
fn partial(dir: &Path, dest: &Path) -> io::Result<(File, PathBuf, interrupt::Guard)> {
    loop {
        let path = dir.join(beside_name(dest)?);
        let f = match File::options().write(true).create_new(true).open(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        };
        let guard = interrupt::on_interrupt(&path);
        // Without locks (some network folders) nobody can take the lock to sweep it either: it stays until the person removes it.
        if !matches!(try_lock(&f), Ok(false)) && still_there(&f, &path) {
            return Ok((f, path, guard));
        }
    }
}

/// What to take away when the person or the system asks the program to end.
pub mod interrupt {
    use std::{
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, AtomicI32, Ordering},
            Mutex, Once,
        },
    };

    static PATHS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static PIPE: AtomicI32 = AtomicI32::new(-1);
    static ASKED: AtomicBool = AtomicBool::new(false);
    static START: Once = Once::new();
    const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    /// While it lives, its path goes at an interrupt.
    pub struct Guard(PathBuf);

    impl Drop for Guard {
        fn drop(&mut self) {
            if let Ok(mut p) = PATHS.lock() {
                p.retain(|x| *x != self.0);
            }
        }
    }

    pub fn on_interrupt(path: &Path) -> Guard {
        START.call_once(start);
        // From here on the folder of the process may change: the whole path.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(mut p) = PATHS.lock() {
            p.push(path.clone());
        }
        Guard(path)
    }

    /// The program is being ended: an error that comes from what is taken away under its feet is not one to print. Does not return then.
    pub fn wait_if_asked() {
        while ASKED.load(Ordering::SeqCst) {
            std::thread::park();
        }
    }

    extern "C" fn told(signal: libc::c_int) {
        // Only what a handler may do: one byte into the pipe. A second signal finds the default action and ends the program at once.
        let b = signal as u8;
        // SAFETY: signal(2) and write(2) are async-signal-safe; the byte is on the stack.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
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
                ASKED.store(true, Ordering::SeqCst);
                let paths = PATHS.lock().map(|p| p.clone()).unwrap_or_default();
                for p in paths {
                    // The program may still be writing there: a few tries, until nothing comes back.
                    for _ in 0..100 {
                        let r = match std::fs::symlink_metadata(&p) {
                            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&p),
                            Ok(_) => std::fs::remove_file(&p),
                            Err(_) => break,
                        };
                        if r.is_err() {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                    }
                }
                // End as the signal would have ended it, so that who started it knows.
                // SAFETY: the default action of a signal that ends a process.
                unsafe {
                    libc::signal(b as libc::c_int, libc::SIG_DFL);
                    libc::kill(libc::getpid(), b as libc::c_int);
                }
            })
            .is_ok();
        if !ok {
            return;
        }
        for s in SIGNALS {
            // SAFETY: a handler that only does what is allowed in one. A signal that is ignored (nohup) stays ignored.
            unsafe {
                if libc::signal(s, libc::SIG_IGN) != libc::SIG_IGN {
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
        let (file, path, guard) = partial(d.path(), &out).unwrap();
        let mut f = OutFile {
            file,
            dest: out.clone(),
            name: Name::Partial(path.clone(), guard),
        };
        f.write_all(b"half").unwrap();
        let prefix = partial_prefix(&out);
        assert!(
            sweep(d.path(), &prefix, false, false).is_empty(),
            "somebody holds it"
        );
        f.finish(Some(0o755)).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "half");
        assert_eq!(names(d.path()), ["a.panpak"]);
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
        assert_eq!(HeldDir::abandoned(d.path(), true), [left.clone()]);
        assert!(left.exists(), "a dry run takes nothing");
        assert_eq!(HeldDir::abandoned(d.path(), false), [left.clone()]);
        assert!(!left.exists() && h.path().join("x").exists());
        let p = h.path().to_path_buf();
        drop(h);
        assert!(!p.exists());
        assert_eq!(names(d.path()).len(), 4);
    }
}
