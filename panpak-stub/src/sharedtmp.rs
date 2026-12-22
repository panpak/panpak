// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folders of an app in the isolated view that its copies share: `/dev/shm` (a folder in the system's `/dev/shm`, or
//! in `$XDG_RUNTIME_DIR/panpak/<h>/` (`app_runtime_dir`) when that cannot be used), `/tmp` (a folder in the system's `/dev/shm`; when that
//! cannot be used each copy keeps a tmpfs of its own with a size cap, never a folder of the runtime folder, which is small
//! and holds the sockets of the session) and the folder for large temporary files, `TMPDIR` (`~/.cache/panpak/.tmp/<id>` on
//! disk, outside the cache of the app; `/var/tmp` in the view). The copies of the same app that run at the same time share them (their lock files, local
//! sockets and shared memory names meet), no other app does.
//! A lock file tells whether a copy is alive: the first copy to start, when none is alive, empties
//! the folders (files left by a copy that was killed), and the last copy to end empties `/tmp` and the disk folder.
//! Rules: PANPAK-FORMAT.md §9.4.
use anyhow::{Context, Result};
use panpak_core::safefs::{is_left_of, Dir, Kind, LEFT};
use panpak_core::space::Space;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How long each wait of a start for the shared lock of its app lasts at most. The exclusive lock is held by the first copy while it empties
/// the folders, by `update`, `gc` and the work after a copy ends, by `repair` while it downloads and makes the tree again, by `remove` while
/// it takes the app away (with `--purge-data`, also while it asks), and for its whole life by a copy whose folders could not be emptied: a start
/// that waits longer is given up, and the caller says why and what to do (`PANPAK-E2012`) instead of a start that never comes.
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

/// The shared lock of the app was still held exclusively after `LOCK_WAIT`.
#[derive(Debug)]
pub struct LockBusy;

impl std::fmt::Display for LockBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the lock of the app is still held after {} seconds",
            LOCK_WAIT.as_secs()
        )
    }
}

impl std::error::Error for LockBusy {}

/// Take the shared lock of `lock`, waiting at most `wait` (`LockBusy` then).
fn shared_within(lock: &File, wait: Duration) -> Result<()> {
    let end = Instant::now() + wait;
    loop {
        if flock(lock, libc::LOCK_SH | libc::LOCK_NB) {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EWOULDBLOCK | libc::EINTR)) {
            return Err(e.into());
        }
        if Instant::now() >= end {
            return Err(LockBusy.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The three folders, and the lock that says this copy is alive. The lock goes with the process.
pub struct Shared {
    /// The folder for large temporary files, on disk, outside the cache of the app (`AppDirs::view_tmp`; the app's `TMPDIR`, `/var/tmp` in the view).
    pub disk_tmp: PathBuf,
    pub shm: PathBuf,
    /// The `/tmp` of the view, in memory; None: each copy has a tmpfs of its own.
    pub mem_tmp: Option<PathBuf>,
    /// No other copy of the app was alive when this one started (it holds the exclusive lock first) and the
    /// last run left its mark "in use": it did not end normally, so its lock files may be stale.
    pub stale: bool,
    /// No other copy was alive when this one started.
    pub alone: bool,
    marker: PathBuf,
    lock: File,
    /// The lock of the copies of older runtimes (`stalelocks::old_copies_lock_path`), held shared while this copy runs, when the file is
    /// there: a copy of such a runtime that ends then is not the last, so it does not remove the lock files of the private folders (which
    /// this copy uses too) nor the mark "in use"; and a start of such a runtime does not empty the shared `/dev/shm`. The folder for large
    /// temporary files is not shared with them: older runtimes use another one.
    old: std::cell::Cell<Option<File>>,
    old_path: Option<PathBuf>,
}

fn flock(f: &File, op: libc::c_int) -> bool {
    // SAFETY: plain flock(2) on a descriptor this process owns.
    unsafe { libc::flock(f.as_raw_fd(), op) == 0 }
}

fn private_dir(p: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .with_context(|| format!("create {}", p.display()))
}

/// The folder of this app in the system's `/dev/shm` for the `/dev/shm` of its view (`/dev/shm/panpak-<uid>/<space>`), so
/// that the app sees the file system of the system with its size, and not a part of the runtime folder, which is small and
/// holds the sockets of the session. None when `/dev/shm` is not there or the folder is not ours (another user made it first).
pub fn system_shm(space: &Space) -> Option<PathBuf> {
    in_system_shm("", space.name())
}

/// The folder of this app in the system's `/dev/shm` for the `/tmp` of its view (`/dev/shm/panpak-<uid>-tmp/<space>`): in
/// memory, as a tmpfs of the view would be, and beside the other folder, not inside it (inside, it would show at
/// `/dev/shm/tmp` of the view too). None as for `system_shm`.
pub fn system_tmp(space: &Space) -> Option<PathBuf> {
    in_system_shm("-tmp", space.name())
}

fn in_system_shm(suffix: &str, app_id: &str) -> Option<PathBuf> {
    // SAFETY: geteuid(2) cannot fail.
    in_system_shm_at(
        Path::new("/dev/shm"),
        unsafe { libc::geteuid() },
        suffix,
        app_id,
    )
}

/// `<root>/panpak-<uid><suffix>/<app id>`, made 0700 if it is not there, through descriptors: no link is followed, and both
/// folders must be folders of `uid` that nobody else can enter. Otherwise None (another user made the top folder first).
fn in_system_shm_at(root: &Path, uid: u32, suffix: &str, app_id: &str) -> Option<PathBuf> {
    let top_name = format!("panpak-{uid}{suffix}");
    let ours = |d: &Dir| {
        d.fstat()
            .is_ok_and(|s| s.kind == Kind::Dir && s.uid == uid && s.mode & 0o077 == 0)
    };
    let top = Dir::open_path(root)
        .ok()?
        .create_dir(OsStr::new(&top_name))
        .ok()?;
    if !ours(&top) {
        return None;
    }
    let dir = top.create_dir(OsStr::new(app_id)).ok()?;
    ours(&dir).then(|| root.join(top_name).join(app_id))
}

/// Empty a folder and make sure it exists (0700), through a descriptor of the folder above it: a link in its place, or one that
/// replaces it while it is emptied, is removed and never followed (an app without the view can write in the system's `/dev/shm`).
/// What cannot be removed is never used again as a shared folder: it is moved aside (`LEFT`), a new empty one takes its place, and the
/// next call tries again to remove what was moved aside (a tree deeper than the remover goes stays until a restart, or on disk). If
/// `MAX_LEFT` folders are already aside, or the move fails, the call fails and the copy keeps folders of its own.
fn reset(p: &Path) -> Result<()> {
    let (above, name) = above(p)?;
    let left = remove_left(&above, name);
    let r = above
        .remove_all(name)
        .with_context(|| format!("empty {}", p.display()))?;
    if r.failed > 0 {
        for f in &r.failures {
            eprintln!("panpak: cannot remove in {}: {f}", p.display());
        }
        anyhow::ensure!(
            left < MAX_LEFT,
            "{} could not be emptied, and {left} folders that could not be emptied before are still there",
            p.display()
        );
        let mut aside = OsString::from(LEFT);
        aside.push(std::process::id().to_string());
        aside.push("-");
        aside.push(name);
        above
            .rename_to(name, &above, &aside)
            .with_context(|| format!("move {} aside after a partial removal", p.display()))?;
    }
    above
        .create_dir(name)
        .with_context(|| format!("create {}", p.display()))?;
    Ok(())
}

/// The most folders moved aside for one name: past it the copies keep folders of their own. It bounds the count that `reset` makes, not
/// what a program of the person outside the sandbox can put under such names in the folders above (walked at the starts of the app only).
const MAX_LEFT: usize = 4;

/// Remove what `reset` moved aside for `name` earlier; returns how many are still there (not shared).
fn remove_left(above: &Dir, name: &OsStr) -> usize {
    let Ok(entries) = above.list() else {
        return MAX_LEFT;
    };
    entries
        .iter()
        .filter(|e| is_left_of(e, name))
        .filter(|e| !above.remove_all(e).is_ok_and(|r| r.failed == 0))
        .count()
}

/// Make sure a folder exists (0700), without following a link in its place.
fn ensure(p: &Path) -> Result<()> {
    let (above, name) = above(p)?;
    above
        .create_dir(name)
        .with_context(|| format!("create {}", p.display()))?;
    Ok(())
}

/// The folder above `p` (made if it is not there), opened without following a link in its own place, and the name of `p` in it.
fn above(p: &Path) -> Result<(Dir, &OsStr)> {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        anyhow::bail!("no folder above {}", p.display());
    };
    if fs::symlink_metadata(parent).is_err() {
        private_dir(parent)?;
    }
    let d = Dir::open_path(parent).with_context(|| format!("open {}", parent.display()))?;
    Ok((d, name))
}

/// The shared lock of an installed app, taken before anything of the app is read from the store. `panpak remove`
/// holds the exclusive lock while it takes the app away: a start that comes in that moment waits here (at most `LOCK_WAIT`), and then
/// finds (the caller checks) that the app is gone. The lock goes with the returned file and with the copies of its
/// descriptor; `prepare` takes it over.
pub fn early_lock(runtime_dir: &Path, space: &Space) -> Result<File> {
    let base = panpak_core::stalelocks::app_runtime_dir(runtime_dir, space);
    private_dir(&base)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(base.join("lock"))
        .context("open the lock file")?;
    shared_within(&lock, LOCK_WAIT).context("take the shared lock of the app")?;
    Ok(lock)
}

/// Prepare `disk_tmp`, `shm` and `mem_tmp` (if any), take the lock and, when no other copy holds it, empty them. `early`
/// is the lock from `early_lock` if there is one. `old_lock`: where runtimes before the short folder name put the lock of the copies; while
/// a copy of such a runtime holds it this copy is not alone, so nothing is emptied and no stale lock file is searched, and this copy
/// holds it too when the file is there (see `Shared::old`).
pub fn prepare(
    base: &Path,
    disk_tmp: &Path,
    shm: &Path,
    mem_tmp: Option<&Path>,
    marker: &Path,
    early: Option<File>,
    old_lock: Option<&Path>,
) -> Result<Shared> {
    private_dir(base)?;
    let lock = match early {
        Some(f) => f,
        None => OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(base.join("lock"))
            .context("open the lock file")?,
    };
    let (tmp, shm, mem_tmp) = (
        disk_tmp.to_path_buf(),
        shm.to_path_buf(),
        mem_tmp.map(Path::to_path_buf),
    );
    let (older_copy, old) = old_lock.map_or((false, None), hold_shared);
    // Alone: the exclusive lock is ours, nobody else is in the folders, so empty them. The others
    // wait on the shared lock below until this is done (at most `LOCK_WAIT`).
    let alone = !older_copy && flock(&lock, libc::LOCK_EX | libc::LOCK_NB);
    // A conversion that fails drops the shared lock that this open file held (flock(2): the existing lock is removed first): taken again at
    // once, so that a copy that is not alone holds it on every path below.
    if !alone {
        shared_within(&lock, LOCK_WAIT).context("take the shared lock of the app again")?;
    }
    let stale = alone && fs::symlink_metadata(marker).is_ok();
    // Alone, an error leaves the lock exclusive until this copy ends (for an installed app the start keeps the lock), so that no other
    // copy shares a folder that could not be emptied: the other starts of the app wait for it, and give up after `LOCK_WAIT` (`PANPAK-E2012`).
    for dir in [Some(&tmp), Some(&shm), mem_tmp.as_ref()]
        .into_iter()
        .flatten()
    {
        if alone {
            reset(dir)?;
        } else {
            ensure(dir)?;
        }
    }
    anyhow::ensure!(flock(&lock, libc::LOCK_SH), "cannot take the shared lock");
    // The mark is made after the shared lock, so that a copy that is leaving cannot remove it afterwards.
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(marker)
        .with_context(|| format!("create {}", marker.display()))?;
    Ok(Shared {
        disk_tmp: tmp,
        shm,
        mem_tmp,
        stale,
        alone,
        marker: marker.to_path_buf(),
        lock,
        old: std::cell::Cell::new(old),
        old_path: old_lock.map(Path::to_path_buf),
    })
}

/// The lock of older runtimes, by one open: whether a copy of such a runtime is alive (another process holds the lock), and the lock
/// held shared, when the file is there. Not followed if it is a link, a FIFO does not block, and anything but a plain file counts as a
/// copy alive. Without waiting: a copy of an older runtime that holds it exclusively is starting or ending, and is alive.
fn hold_shared(p: &Path) -> (bool, Option<File>) {
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (false, None),
        Err(_) => return (true, None),
    };
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return (true, None);
    }
    let alive = !flock(&f, libc::LOCK_EX | libc::LOCK_NB);
    let held = flock(&f, libc::LOCK_SH | libc::LOCK_NB);
    (alive, held.then_some(f))
}

impl Shared {
    /// The app ended and this might be the last copy: it is, if the exclusive lock can be taken, which fails while another
    /// copy holds the shared one. Then nobody is alive, so the stale lock files that this copy may have left are searched in
    /// `roots` (the private folders) and removed *before* the mark "in use" goes: an app that stops on a signal, or with status
    /// 0, does not always remove its own lock file (a Qt `QLockFile`), and the next start would take it for a live copy. The
    /// mark is removed only after a normal end (`clean`); after any other end it stays and the next start searches too.
    /// Returns the files removed, and whether this was the last copy.
    pub fn ended(&self, clean: bool, roots: &[&Path]) -> (Vec<PathBuf>, bool) {
        if !flock(&self.lock, libc::LOCK_EX | libc::LOCK_NB) {
            return (Vec::new(), false);
        }
        // No copy of this runtime is alive; a copy of an older one may be (it holds only its own lock): then this is not the last.
        drop(self.old.take());
        if let Some(p) = &self.old_path {
            if panpak_core::stalelocks::copy_alive(p).unwrap_or(true) {
                return (Vec::new(), false);
            }
        }
        let gone = panpak_core::stalelocks::remove(roots);
        // Nobody is alive: what the copies left in `/tmp` and in the folder for large temporary files goes now, not at the
        // next start (`/tmp` is memory).
        for dir in [self.mem_tmp.as_ref(), Some(&self.disk_tmp)]
            .into_iter()
            .flatten()
        {
            if let Err(e) = reset(dir) {
                eprintln!(
                    "panpak: cannot empty {}: {}",
                    dir.display(),
                    panpak_core::err_text(&e)
                );
            }
        }
        if clean {
            let _ = fs::remove_file(&self.marker);
        }
        (gone, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lock belongs to the open file description, and a process forked by another test keeps a copy of
    /// it until it execs (the descriptor is close-on-exec, but only at the exec). The check "no copy is
    /// alive" must not see that, so the scenario runs in a process of its own, where no other test forks.
    #[test]
    fn the_first_copy_empties_the_folders_and_later_ones_leave_them() {
        if std::env::var_os("PANPAK_SHAREDTMP_ALONE").is_some() {
            return scenario();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sharedtmp::tests::the_first_copy_empties_the_folders_and_later_ones_leave_them",
                "--test-threads=1",
            ])
            .env("PANPAK_SHAREDTMP_ALONE", "1")
            .output()
            .unwrap();
        // A name that matches no test runs none and exits with success: the child must say that it ran one.
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains(" 1 passed"),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn scenario() {
        let base = std::env::temp_dir().join(format!("panpak-shared-{}", std::process::id()));
        // The folder for large temporary files is on disk, outside the cache of the app: not below the runtime folder.
        let disk = std::env::temp_dir().join(format!("panpak-shared-disk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&disk);
        let _ = fs::remove_dir_all(&base);
        private_dir(&disk.join("sub")).unwrap();
        fs::write(disk.join("qipc_stale"), b"x").unwrap();
        fs::write(disk.join("sub/f"), b"x").unwrap();
        private_dir(&base.join("shm")).unwrap();
        fs::write(base.join("shm/old"), b"x").unwrap();
        private_dir(&base.join("tmp")).unwrap();
        fs::write(base.join("tmp/.X0-lock"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc", disk.join("link")).unwrap();
        let mark = base.with_extension("in-use");
        let a = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(!a.stale, "no mark: the last run ended normally");
        assert!(
            !a.disk_tmp.join("qipc_stale").exists()
                && !a.disk_tmp.join("sub").exists()
                && !a.shm.join("old").exists()
                && !base.join("tmp/.X0-lock").exists()
        );
        assert!(
            Path::new("/etc/passwd").exists(),
            "a link in the folder is removed, not followed"
        );
        fs::write(a.disk_tmp.join("qipc_live"), b"x").unwrap();
        fs::write(base.join("tmp/OSL_PIPE_1000_SingleOfficeIPC"), b"x").unwrap();
        // A second copy (another open file description, so a real second holder) keeps the files, and meets the first in `/tmp`.
        let b = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(b.disk_tmp.join("qipc_live").exists());
        assert!(
            b.mem_tmp == Some(base.join("tmp"))
                && base.join("tmp/OSL_PIPE_1000_SingleOfficeIPC").exists()
        );
        assert!(!b.stale);
        assert_eq!(a.disk_tmp, b.disk_tmp);
        drop(a);
        // One copy is still alive: nothing is emptied.
        let c = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(c.disk_tmp.join("qipc_live").exists());
        drop((b, c));
        // Nobody is alive any more: the next start empties the folders.
        let d = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(!d.disk_tmp.join("qipc_live").exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&d.disk_tmp).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&base).unwrap().permissions().mode() & 0o777,
            0o700
        );
        drop(d);
        fs::remove_dir_all(&base).unwrap();
        // The mark: made at every start; a normal end removes it only for the last copy; a start with none alive
        // that finds it reports a stale run, and one that does not find it does not.
        let _ = fs::remove_file(&mark);
        let x = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(mark.exists() && !x.stale);
        let y = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        let locks = base.with_extension("locks");
        let _ = fs::remove_dir_all(&locks);
        fs::create_dir_all(&locks).unwrap();
        let lockfile = locks.join("lockfile");
        // A Qt QLockFile that the app left behind: a process id (which a new view reuses), the name and the host.
        fs::write(&lockfile, b"2\nqbittorrent\nhost\n\n0123-4567\n").unwrap();
        assert_eq!(
            x.ended(true, &[locks.as_path()]),
            (vec![], false),
            "another copy is alive: nothing is touched"
        );
        assert!(
            mark.exists() && lockfile.exists(),
            "another copy is alive: the mark and its lock files stay"
        );
        // The large temporary files of the copies are on disk: they stay while a copy is alive and go when the last one ends.
        fs::write(x.disk_tmp.join("big.tmp"), b"x").unwrap();
        assert!(!x.ended(true, &[locks.as_path()]).1);
        assert!(
            y.disk_tmp.join("big.tmp").exists(),
            "another copy is alive: its temporary files stay"
        );
        fs::write(base.join("tmp/small.tmp"), b"x").unwrap();
        let (gone, last) = y.ended(true, &[locks.as_path()]);
        assert!(
            !y.disk_tmp.join("big.tmp").exists() && y.disk_tmp.is_dir(),
            "the last copy ends: the folder is empty and still there"
        );
        assert!(
            !base.join("tmp/small.tmp").exists() && base.join("tmp").is_dir(),
            "the last copy ends: /tmp is empty and still there"
        );
        assert!(
            last && gone == [lockfile.clone()],
            "the last copy removes the lock file it left: {gone:?}"
        );
        assert!(
            !lockfile.exists() && !mark.exists(),
            "the last copy ended normally: no lock file, no mark"
        );
        drop((x, y));
        // An end that is not normal (the app crashed, the runtime saw no clean status) still clears the lock files, and keeps the mark.
        let (p, q) = (
            prepare(
                &base,
                &disk,
                &base.join("shm"),
                Some(&base.join("tmp")),
                &mark,
                None,
                None,
            )
            .unwrap(),
            prepare(
                &base,
                &disk,
                &base.join("shm"),
                Some(&base.join("tmp")),
                &mark,
                None,
                None,
            )
            .unwrap(),
        );
        fs::write(&lockfile, b"2\nqbittorrent\nhost\n\n0123-4567\n").unwrap();
        fs::write(locks.join("notes.txt"), b"2\nmy notes\nabout locks\n").unwrap();
        drop(p);
        let (gone, last) = q.ended(false, &[locks.as_path()]);
        assert!(last && gone == [lockfile.clone()], "{gone:?}");
        assert!(mark.exists(), "not a normal end: the mark stays");
        assert!(
            locks.join("notes.txt").exists(),
            "a file that does not look like a lock is not touched"
        );
        drop(q);
        let _ = fs::remove_file(&mark);
        let _ = fs::remove_dir_all(&locks);
        let z = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(!z.stale);
        drop(z); // killed: nothing removed the mark
        let w = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(w.stale, "the mark was left: the run did not end normally");
        drop(w);
        let v = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            None,
        )
        .unwrap();
        assert!(v.stale);
        drop(v);
        // A copy of an older runtime holds only the lock of that time (another path).
        let old_dir = base.with_extension("old");
        let _ = fs::remove_dir_all(&old_dir);
        fs::create_dir_all(&old_dir).unwrap();
        let old_lock = old_dir.join("lock");
        let older = File::create(&old_lock).unwrap();
        assert!(flock(&older, libc::LOCK_SH));
        fs::write(disk.join("of-the-older-copy"), b"x").unwrap();
        let n = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            Some(&old_lock),
        )
        .unwrap();
        assert!(
            !n.alone && n.disk_tmp.join("of-the-older-copy").exists(),
            "a copy of an older runtime is alive: nothing is emptied at the start"
        );
        assert_eq!(
            n.ended(true, &[]),
            (vec![], false),
            "a copy of an older runtime is alive: this is not the last copy"
        );
        assert!(n.disk_tmp.join("of-the-older-copy").exists());
        drop(n);
        let n = prepare(
            &base,
            &disk,
            &base.join("shm"),
            Some(&base.join("tmp")),
            &mark,
            None,
            Some(&old_lock),
        )
        .unwrap();
        drop(older);
        let other = File::open(&old_lock).unwrap();
        assert!(
            !flock(&other, libc::LOCK_EX | libc::LOCK_NB),
            "this copy holds the lock of older runtimes: a copy of such a runtime that ends is not the last"
        );
        drop(other);
        let (_, last) = n.ended(true, &[]);
        assert!(
            last && !n.disk_tmp.join("of-the-older-copy").exists(),
            "no copy of any runtime is alive: the last one empties the folder"
        );
        drop(n);
        fs::remove_dir_all(&old_dir).unwrap();
        let _ = fs::remove_file(&mark);
        fs::remove_dir_all(&base).unwrap();
        let _ = fs::remove_dir_all(&disk);
    }

    #[test]
    fn a_start_gives_up_when_the_lock_stays_exclusive() {
        let d = scratch("lockwait");
        let open = |p: &Path| {
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(p)
                .unwrap()
        };
        let held = open(&d.join("lock"));
        assert!(flock(&held, libc::LOCK_EX | libc::LOCK_NB));
        let other = open(&d.join("lock"));
        let t = Instant::now();
        let e = shared_within(&other, Duration::from_millis(300)).unwrap_err();
        assert!(e.is::<LockBusy>(), "{e:#}");
        assert!(t.elapsed() >= Duration::from_millis(300));
        // A lock that nobody holds exclusively is taken at once.
        let free = open(&d.join("free"));
        shared_within(&free, Duration::from_millis(300)).unwrap();
        drop((held, other, free));
        let _ = fs::remove_dir_all(&d);
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-sharedtmp-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        private_dir(&d).unwrap();
        d
    }

    #[test]
    fn a_link_in_place_of_the_folder_is_removed_and_never_followed() {
        let d = scratch("link");
        let target = d.join("target");
        private_dir(&target).unwrap();
        fs::write(target.join("keep"), b"x").unwrap();
        let p = d.join("tmp");
        std::os::unix::fs::symlink(&target, &p).unwrap();
        reset(&p).unwrap();
        assert!(
            fs::symlink_metadata(&p).unwrap().is_dir(),
            "a real folder now"
        );
        assert_eq!(fs::read_dir(&p).unwrap().count(), 0);
        assert!(
            target.join("keep").exists(),
            "the target of the link is not emptied"
        );
        // A later copy does not follow one either: it refuses.
        fs::remove_dir(&p).unwrap();
        std::os::unix::fs::symlink(&target, &p).unwrap();
        assert!(ensure(&p).is_err());
        assert!(target.join("keep").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_cannot_be_removed_is_moved_aside_and_never_shared_again() {
        let d = scratch("left");
        let p = d.join("tmp");
        // A chain deeper than the remover goes: it is left in place.
        let mut deep = p.clone();
        for _ in 0..=panpak_core::safefs::MAX_DEPTH {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        reset(&p).unwrap();
        assert_eq!(fs::read_dir(&p).unwrap().count(), 0, "a new empty folder");
        let left: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with(LEFT))
            .collect();
        assert_eq!(left, [format!("{LEFT}{}-tmp", std::process::id())]);
        let aside = d.join(&left[0]);
        assert!(aside.join("d").exists(), "what was left is kept aside");
        // Once it can be removed, the next reset takes it away; what was moved aside for another folder stays.
        let mut cut = aside.clone();
        for _ in 0..8 {
            cut.push("d");
        }
        fs::remove_dir_all(&cut).unwrap();
        let other = d.join(format!("{LEFT}1-tmp2"));
        private_dir(&other).unwrap();
        let not_a_pid = d.join(format!("{LEFT}x-tmp"));
        private_dir(&not_a_pid).unwrap();
        reset(&p).unwrap();
        assert!(!aside.exists());
        assert!(other.exists() && not_a_pid.exists());
        // Past `MAX_LEFT` folders that cannot be removed, a folder that cannot be emptied gives an error: the copy keeps folders of its own.
        let deep = |at: &Path| {
            let mut x = at.to_path_buf();
            for _ in 0..=panpak_core::safefs::MAX_DEPTH {
                x.push("d");
            }
            fs::create_dir_all(&x).unwrap();
        };
        // With one fewer aside the folder is still moved aside, and then the cap is reached.
        for i in 0..MAX_LEFT - 1 {
            deep(&d.join(format!("{LEFT}{}-tmp", 100 + i)));
        }
        deep(&p);
        reset(&p).unwrap();
        assert_eq!(fs::read_dir(&p).unwrap().count(), 0);
        deep(&p);
        assert!(reset(&p).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    /// In a process of its own too, for the reason above: a copy of the lock in a child of another test would hide the regression.
    #[test]
    fn a_copy_that_is_not_alone_keeps_its_shared_lock_when_the_preparation_fails() {
        if std::env::var_os("PANPAK_SHAREDTMP_ALONE").is_some() {
            return keeps_its_lock();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sharedtmp::tests::a_copy_that_is_not_alone_keeps_its_shared_lock_when_the_preparation_fails",
                "--test-threads=1",
            ])
            .env("PANPAK_SHAREDTMP_ALONE", "1")
            .output()
            .unwrap();
        // A name that matches no test runs none and exits with success: the child must say that it ran one.
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains(" 1 passed"),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn keeps_its_lock() {
        let d = scratch("lockerr");
        let base = d.join("rt");
        private_dir(&base).unwrap();
        let lock = base.join("lock");
        let open = || {
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&lock)
                .unwrap()
        };
        // Another copy runs; this one holds the shared lock from its start, as `early_lock` gives it.
        let running = open();
        assert!(flock(&running, libc::LOCK_SH));
        let ours = open();
        assert!(flock(&ours, libc::LOCK_SH));
        // The folder on disk is a link: a copy that is not alone refuses it, and the preparation fails.
        let target = d.join("target");
        private_dir(&target).unwrap();
        let disk = d.join("tmp");
        std::os::unix::fs::symlink(&target, &disk).unwrap();
        let r = prepare(
            &base,
            &disk,
            &d.join("shm"),
            None,
            &base.join("in-use"),
            Some(ours.try_clone().unwrap()),
            None,
        );
        assert!(r.is_err());
        // The other copy ends: the lock is still held by this one (a failed conversion drops it, and it is taken again).
        drop(running);
        let probe = open();
        assert!(
            !flock(&probe, libc::LOCK_EX | libc::LOCK_NB),
            "the copy still holds its shared lock"
        );
        drop(ours);
        assert!(flock(&probe, libc::LOCK_EX | libc::LOCK_NB));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_folders_in_the_system_shm_must_be_private_folders_of_the_user() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let root = scratch("shm");
        let uid = fs::metadata(&root).unwrap().uid();
        let dir = in_system_shm_at(&root, uid, "-tmp", "org.example.app").unwrap();
        assert_eq!(dir, root.join(format!("panpak-{uid}-tmp/org.example.app")));
        for p in [dir.parent().unwrap(), dir.as_path()] {
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // Another owner: refused.
        assert!(in_system_shm_at(&root, uid + 1, "-tmp", "org.example.app").is_none());
        // A top folder that others can enter: refused.
        let top = root.join(format!("panpak-{uid}-tmp"));
        fs::set_permissions(&top, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(in_system_shm_at(&root, uid, "-tmp", "org.example.app").is_none());
        fs::set_permissions(&top, fs::Permissions::from_mode(0o700)).unwrap();
        // The folder of the app open to others: refused.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(in_system_shm_at(&root, uid, "-tmp", "org.example.app").is_none());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        // A link in place of the folder of the app, or of the top folder: refused, and nothing is made where it points.
        let elsewhere = root.join("elsewhere");
        private_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, top.join("org.example.other")).unwrap();
        assert!(in_system_shm_at(&root, uid, "-tmp", "org.example.other").is_none());
        std::os::unix::fs::symlink(&top, root.join(format!("panpak-{uid}-x"))).unwrap();
        assert!(in_system_shm_at(&root, uid, "-x", "org.example.app2").is_none());
        assert!(
            !top.join("org.example.app2").exists()
                && fs::read_dir(&elsewhere).unwrap().count() == 0
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
