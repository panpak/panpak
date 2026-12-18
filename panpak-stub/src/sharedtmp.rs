// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folders of an app in the isolated view that its copies share: `/dev/shm` (a folder in
//! `$XDG_RUNTIME_DIR/panpak/<h>/` (`app_runtime_dir`)) and the folder for large temporary files, `TMPDIR`
//! (`~/.cache/panpak/.tmp/<id>` on disk, outside the cache of the app; `/var/tmp` in the view). The copies of the same app that
//! run at the same time share them (their lock files, local sockets and shared memory names meet), no
//! other app does. `/tmp` itself is not shared: each copy has a tmpfs with a size cap.
//! A lock file tells whether a copy is alive: the first copy to start, when none is alive, empties
//! both folders (files left by a copy that was killed), and the last copy to end empties the disk folder.
//! Rules: PANPAK-FORMAT.md §9.4.
use anyhow::{Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

/// The two folders, and the lock that says this copy is alive. The lock goes with the process.
pub struct Shared {
    /// The folder for large temporary files, on disk, in the cache of the app (the app's `TMPDIR`).
    pub disk_tmp: PathBuf,
    pub shm: PathBuf,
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

/// The folder of this app in the system's `/dev/shm` (`/dev/shm/panpak-<uid>/<app id>`), so that the app sees the
/// file system of the system with its size, and not a part of the runtime folder, which is small and holds the sockets
/// of the session. None when `/dev/shm` is not there or the folder is not ours (another user made it first).
pub fn system_shm(app_id: &str) -> Option<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let top = Path::new("/dev/shm").join(format!("panpak-{uid}"));
    let dir = top.join(app_id);
    private_dir(&dir).ok()?;
    let ours = |p: &Path| {
        fs::symlink_metadata(p)
            .map(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
            .unwrap_or(false)
    };
    (ours(&top) && ours(&dir)).then_some(dir)
}

/// Empty a folder without following links, and make sure it exists (0700).
fn reset(p: &Path) -> Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            for e in fs::read_dir(p)?.flatten() {
                let path = e.path();
                let r = if e.file_type().is_ok_and(|t| t.is_dir()) {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
                if let Err(err) = r {
                    eprintln!("panpak: cannot remove {}: {err}", path.display());
                }
            }
        }
        Ok(_) => {
            fs::remove_file(p).with_context(|| format!("remove {}", p.display()))?;
        }
        // Not there (or not readable): `private_dir` creates it and reports any failure.
        Err(_) => {}
    }
    private_dir(p)
}

/// The shared lock of an installed app, taken before anything of the app is read from the store. `panpak remove`
/// holds the exclusive lock while it takes the app away: a start that comes in that moment waits here, and then
/// finds (the caller checks) that the app is gone. The lock goes with the returned file and with the copies of its
/// descriptor; `prepare` takes it over.
pub fn early_lock(runtime_dir: &Path, app_id: &str) -> Result<File> {
    let base = panpak_core::stalelocks::app_runtime_dir(runtime_dir, app_id);
    private_dir(&base)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(base.join("lock"))
        .context("open the lock file")?;
    loop {
        if flock(&lock, libc::LOCK_SH) {
            return Ok(lock);
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e).context("take the shared lock of the app");
        }
    }
}

/// Prepare `disk_tmp` and `shm`, take the lock and, when no other copy holds it, empty them. `early` is the
/// lock from `early_lock` if there is one. `old_lock`: where runtimes before the short folder name put the lock of the copies; while
/// a copy of such a runtime holds it this copy is not alone, so nothing is emptied and no stale lock file is searched, and this copy
/// holds it too when the file is there (see `Shared::old`).
pub fn prepare(
    base: &Path,
    disk_tmp: &Path,
    shm: &Path,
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
    let (tmp, shm) = (disk_tmp.to_path_buf(), shm.to_path_buf());
    let (older_copy, old) = old_lock.map_or((false, None), hold_shared);
    // Alone: the exclusive lock is ours, nobody else is in the folders, so empty them. The others
    // wait on the shared lock below until this is done.
    let alone = !older_copy && flock(&lock, libc::LOCK_EX | libc::LOCK_NB);
    let stale = alone && fs::symlink_metadata(marker).is_ok();
    if alone {
        reset(&tmp)?;
        reset(&shm)?;
    } else {
        private_dir(&tmp)?;
        private_dir(&shm)?;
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
        // Nobody is alive: what the copies left in the folder for large temporary files goes now, not at the next start.
        if let Err(e) = reset(&self.disk_tmp) {
            eprintln!(
                "panpak: cannot empty {}: {}",
                self.disk_tmp.display(),
                panpak_core::err_text(&e)
            );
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
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn scenario() {
        let base = std::env::temp_dir().join(format!("panpak-shared-{}", std::process::id()));
        // The folder for large temporary files is on disk, in the cache of the app: not below the runtime folder.
        let disk = std::env::temp_dir().join(format!("panpak-shared-disk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&disk);
        let _ = fs::remove_dir_all(&base);
        private_dir(&disk.join("sub")).unwrap();
        fs::write(disk.join("qipc_stale"), b"x").unwrap();
        fs::write(disk.join("sub/f"), b"x").unwrap();
        private_dir(&base.join("shm")).unwrap();
        fs::write(base.join("shm/old"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc", disk.join("link")).unwrap();
        let mark = base.with_extension("in-use");
        let a = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(!a.stale, "no mark: the last run ended normally");
        assert!(
            !a.disk_tmp.join("qipc_stale").exists()
                && !a.disk_tmp.join("sub").exists()
                && !a.shm.join("old").exists()
        );
        assert!(
            Path::new("/etc/passwd").exists(),
            "a link in the folder is removed, not followed"
        );
        fs::write(a.disk_tmp.join("qipc_live"), b"x").unwrap();
        // A second copy (another open file description, so a real second holder) keeps the files.
        let b = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(b.disk_tmp.join("qipc_live").exists());
        assert!(!b.stale);
        assert_eq!(a.disk_tmp, b.disk_tmp);
        drop(a);
        // One copy is still alive: nothing is emptied.
        let c = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(c.disk_tmp.join("qipc_live").exists());
        drop((b, c));
        // Nobody is alive any more: the next start empties the folders.
        let d = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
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
        let x = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(mark.exists() && !x.stale);
        let y = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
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
        let (gone, last) = y.ended(true, &[locks.as_path()]);
        assert!(
            !y.disk_tmp.join("big.tmp").exists() && y.disk_tmp.is_dir(),
            "the last copy ends: the folder is empty and still there"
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
            prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap(),
            prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap(),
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
        let z = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(!z.stale);
        drop(z); // killed: nothing removed the mark
        let w = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
        assert!(w.stale, "the mark was left: the run did not end normally");
        drop(w);
        let v = prepare(&base, &disk, &base.join("shm"), &mark, None, None).unwrap();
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
            &mark,
            None,
            Some(&old_lock),
        )
        .unwrap();
        drop(older);
        let other = File::open(&old_lock).unwrap();
        assert!(
            !flock(&other, libc::LOCK_EX | libc::LOCK_NB),
            "this copy holds the lock of older runtimes: a copy of such a runtime that ends does not empty the folders"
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
}
