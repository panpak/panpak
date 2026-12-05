// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writing the store so that a link is never on disk before what it leads to. PANPAK-FORMAT.md section 6.2.
//!
//! The rule: a link (`current`, a tree published by a rename, a blob named in `blobs/`, a record) is made only after the data and the
//! directory entries it leads to are written back. The many files and folders of a new tree are made durable together (`DurableBatch`): one
//! `syncfs` of their file system before the name that makes them visible, on the file systems where that is known to be enough, else an
//! `fsync` of each. Either way the kernel is asked to start the writeback of each file as it is written (`start_writeback`,
//! `sync_file_range`). `syncfs` also writes the data of the other programs on that file system, and waits for it: accepted
//! (PANPAK-FORMAT.md 6.2 gives the reason and the numbers). The few other links (records, `current`, `previous`) are synced one by one.
use anyhow::{Context, Result};
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::{fs::OpenOptionsExt, io::AsRawFd},
    path::{Path, PathBuf},
};

/// Ask the kernel to start writing the data of this file now, without waiting. Best effort: a file system that does not
/// support it just does nothing here, and the sync at the end still makes the file durable.
pub fn start_writeback(f: &File) {
    // SAFETY: sync_file_range(2) on a descriptor this function does not own beyond the call; the result is ignored on purpose.
    unsafe {
        libc::sync_file_range(f.as_raw_fd(), 0, 0, libc::SYNC_FILE_RANGE_WRITE);
    }
}

/// `fsync` of a file (opened for reading: it works for a file we cannot write, a blob mode 0444 for example).
pub fn fsync_file(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("sync {}", path.display()))
}

/// `fsync` of a folder: makes the entries made in it (files, links, renames) durable.
pub fn fsync_dir(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("sync folder {}", path.display()))
}

/// The many new files of one folder (the blobs of a work folder, or a whole tree), made durable together. Opened right after the folder is
/// made and before anything is written in it: the descriptor then holds the error state of the file system from that moment, so `syncfs`
/// reports every write error since then even when another program has already been told of it (the kernel keeps one error counter per file
/// system and samples it at open).
///
/// `syncfs` is used only where it is known to write back and commit everything, errors included: ext4, btrfs, xfs and f2fs, on Linux 5.17
/// or later (before 5.17 `syncfs` drops the error of the commit of the file system). Anywhere else (FUSE, NFS, SMB, eCryptfs, overlay,
/// tmpfs, an older kernel) the caller syncs each file and folder with `fsync`, as before.
pub struct DurableBatch {
    dir: File,
    whole_fs: bool,
}

impl DurableBatch {
    pub fn open(dir: &Path) -> Result<Self> {
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(dir)
            .with_context(|| format!("open {}", dir.display()))?;
        // SAFETY: fstatfs(2) on a descriptor owned by `f`, into a zeroed struct of the right type.
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        let f_type = if unsafe { libc::fstatfs(f.as_raw_fd(), &mut st) } == 0 {
            Some(st.f_type as u64 & 0xffff_ffff)
        } else {
            None
        };
        let release = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        // 0xEF53 is also the number of the old ext2 driver, whose `syncfs` does not flush the cache of the disk: there the driver must be ext4
        // (the mount says `ext4` or `ext3`; only ext4 registers `ext3`). Anything not found falls back to `fsync`.
        let driver = match f.metadata() {
            Ok(m) => fs::read_to_string("/proc/self/mountinfo")
                .ok()
                .and_then(|mi| mount_type(&mi, m.dev()))
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        let whole_fs = f_type.is_some_and(|t| syncfs_is_enough(t, &driver, &release));
        Ok(Self { dir: f, whole_fs })
    }

    /// True when one `sync_fs` makes the files of this folder durable; false when the caller must `fsync` each file and folder.
    pub fn uses_syncfs(&self) -> bool {
        self.whole_fs
    }

    /// `syncfs` of the file system of the folder: every file and folder written on it is on disk when it returns (the data of other programs
    /// too, which it waits for).
    pub fn sync_fs(&self) -> Result<()> {
        // SAFETY: syncfs(2) on a descriptor owned by `self.dir`.
        if unsafe { libc::syncfs(self.dir.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error())
                .context("sync the file system of the store");
        }
        Ok(())
    }
}

/// The file systems whose `syncfs` writes back the data, commits the metadata and flushes the cache of the disk, and reports an error of
/// any of these (their magic numbers, statfs(2); for 0xEF53 also the type of the mount, `driver`), and a kernel that returns the error of
/// the commit: 5.17 (the change is in 5.17-rc3, so the first two release candidates fall back).
fn syncfs_is_enough(f_type: u64, driver: &str, release: &str) -> bool {
    const EXT4: u64 = 0xEF53; // ext2, ext3 and ext4 share it
    const BTRFS: u64 = 0x9123_683E;
    const XFS: u64 = 0x5846_5342;
    const F2FS: u64 = 0xF2F5_2010;
    let release = release.trim();
    let mut parts = release.split(['.', '-']);
    let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let early_rc =
        (major, minor) == (5, 17) && (release.contains("-rc1") || release.contains("-rc2"));
    let fs_ok = match f_type {
        EXT4 => matches!(driver, "ext4" | "ext3"),
        BTRFS | XFS | F2FS => true,
        _ => false,
    };
    fs_ok && (major, minor) >= (5, 17) && !early_rc
}

/// The type of the file system mounted from the device `dev` (`st_dev`), from /proc/self/mountinfo: field 3 is `major:minor`, and the type
/// is the first field after ` - `. None when the device is not found.
fn mount_type(mountinfo: &str, dev: u64) -> Option<String> {
    let want = format!("{}:{}", libc::major(dev), libc::minor(dev));
    mountinfo.lines().find_map(|l| {
        if l.split(' ').nth(2)? != want {
            return None;
        }
        let (_, rest) = l.split_once(" - ")?;
        rest.split(' ').next().map(str::to_string)
    })
}

/// `fsync` of many files, `threads` at a time (the same reason as for folders: the syncs wait for the disk together).
pub fn fsync_files(files: &[PathBuf], threads: usize) -> Result<()> {
    fsync_many(files, threads, fsync_file)
}

/// `fsync` of many folders, `threads` at a time: syncs that wait for the disk together share the wait. Stops at the first error.
pub fn fsync_dirs(dirs: &[PathBuf], threads: usize) -> Result<()> {
    fsync_many(dirs, threads, fsync_dir)
}

fn fsync_many(paths: &[PathBuf], threads: usize, one: fn(&Path) -> Result<()>) -> Result<()> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(paths.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(d) = paths.get(i) else { break };
                if failed.lock().map(|f| f.is_some()).unwrap_or(true) {
                    break;
                }
                if let Err(e) = one(d) {
                    if let Ok(mut f) = failed.lock() {
                        f.get_or_insert(e);
                    }
                    break;
                }
            });
        }
    });
    match failed.into_inner().ok().flatten() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Write `data` to `path` so that it is whole or absent, never partial: a temporary file in the same folder, `fsync`, rename,
/// `fsync` of the folder.
pub fn write_file(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let dir = path.parent().context("path without a folder")?;
    let tmp = tmp_name(path);
    let _ = fs::remove_file(&tmp);
    let res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        crate::failpoint!("durable.file_written");
        fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))?;
        fsync_dir(dir)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// Point the link `link` at `target`, replacing what is there in one rename, and make the change durable. The link is never
/// missing and never partial.
///
/// A link of the store is written relative to its own folder when `target` is an absolute path (`../../packages/x.rec`), so that the store works
/// after it is copied or moved to another path. Read such a link with `resolve_link`.
pub fn replace_symlink(target: &Path, link: &Path) -> Result<()> {
    let dir = link.parent().context("link without a folder")?;
    let tmp = tmp_name(link);
    let _ = fs::remove_file(&tmp);
    let text = if target.is_absolute() && dir.is_absolute() {
        relative_to(target, dir)
    } else {
        target.to_path_buf()
    };
    std::os::unix::fs::symlink(&text, &tmp)
        .with_context(|| format!("make the link {}", tmp.display()))?;
    crate::failpoint!("durable.link_made");
    if let Err(e) = fs::rename(&tmp, link) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("rename to {}", link.display()));
    }
    fsync_dir(dir)
}

/// `target` as a path relative to the folder `dir` (both absolute and without `..`; the common prefix is dropped, then one `..` for each name left in `dir`).
pub fn relative_to(target: &Path, dir: &Path) -> PathBuf {
    let t: Vec<_> = target.components().collect();
    let d: Vec<_> = dir.components().collect();
    let common = t.iter().zip(&d).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..d.len() {
        out.push("..");
    }
    for c in &t[common..] {
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Where a link of the store points, as an absolute path: the relative text is taken from the folder of the link, and `..` and `.` are folded
/// lexically (the folders of the store are real folders). An absolute link is an error: the store writes none, and one is a store of an earlier version,
/// which is not read (reinstall the app).
pub fn resolve_link(link: &Path) -> std::io::Result<PathBuf> {
    let text = fs::read_link(link)?;
    if text.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the link {} is absolute: this store was made by an earlier version of panpak; reinstall the app", link.display()),
        ));
    }
    let mut out = link.parent().map(Path::to_path_buf).unwrap_or_default();
    for c in text.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    Ok(out)
}

fn tmp_name(path: &Path) -> PathBuf {
    let mut n = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    n.push(format!(".tmp{}", std::process::id()));
    path.with_file_name(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-durable-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn links_of_the_store_are_relative_and_read_back_whole() {
        assert_eq!(
            relative_to(Path::new("/s/packages/x.rec"), Path::new("/s/apps/a.b")),
            Path::new("../../packages/x.rec")
        );
        assert_eq!(
            relative_to(Path::new("/s/trees/r/lib/l.so"), Path::new("/s/farms/r")),
            Path::new("../../trees/r/lib/l.so")
        );
        assert_eq!(
            relative_to(Path::new("/s/a"), Path::new("/s")),
            Path::new("a")
        );
        assert_eq!(
            relative_to(Path::new("/s"), Path::new("/s")),
            Path::new(".")
        );
        let d = dir("rel");
        fs::create_dir_all(d.join("apps/a.b")).unwrap();
        fs::create_dir_all(d.join("packages")).unwrap();
        fs::write(d.join("packages/x.rec"), b"r").unwrap();
        let l = d.join("apps/a.b/current");
        replace_symlink(&d.join("packages/x.rec"), &l).unwrap();
        assert_eq!(
            fs::read_link(&l).unwrap(),
            Path::new("../../packages/x.rec")
        );
        assert_eq!(resolve_link(&l).unwrap(), d.join("packages/x.rec"));
        assert_eq!(fs::read(&l).unwrap(), b"r");
        // The store moved: the same link, now in another place, is still right.
        let moved =
            std::env::temp_dir().join(format!("panpak-durable-rel-moved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&moved);
        fs::rename(&d, &moved).unwrap();
        assert_eq!(
            resolve_link(&moved.join("apps/a.b/current")).unwrap(),
            moved.join("packages/x.rec")
        );
        assert_eq!(fs::read(moved.join("apps/a.b/current")).unwrap(), b"r");
        // An absolute link (a store of an earlier version) is refused, with a message that says what to do.
        std::os::unix::fs::symlink("/some/where", moved.join("abs")).unwrap();
        let err = resolve_link(&moved.join("abs")).unwrap_err();
        assert!(
            err.to_string().contains("is absolute") && err.to_string().contains("reinstall"),
            "{err}"
        );
        let _ = fs::remove_dir_all(&moved);
    }

    #[test]
    fn a_file_is_whole_or_absent_and_replaces_the_old_one() {
        let d = dir("file");
        let p = d.join("rec");
        write_file(&p, b"one", 0o644).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"one");
        write_file(&p, b"two", 0o644).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        // No temporary file is left, and the mode is the one asked.
        let names: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["rec"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_is_replaced_in_one_step_and_a_missing_folder_is_an_error() {
        let d = dir("link");
        let l = d.join("current");
        replace_symlink(Path::new("a"), &l).unwrap();
        replace_symlink(Path::new("b"), &l).unwrap();
        assert_eq!(fs::read_link(&l).unwrap(), Path::new("b"));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        assert!(replace_symlink(Path::new("a"), &d.join("no/such/current")).is_err());
        assert!(write_file(&d.join("no/such/file"), b"x", 0o644).is_err());
        // Syncing a file we cannot write, and a folder, works.
        fs::write(d.join("ro"), b"x").unwrap();
        fs::set_permissions(d.join("ro"), fs::Permissions::from_mode_for_test(0o444)).unwrap();
        fsync_file(&d.join("ro")).unwrap();
        fsync_dir(&d).unwrap();
        let f = File::open(d.join("ro")).unwrap();
        start_writeback(&f);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_batch_opens_a_folder_only_and_syncs_its_file_system() {
        let d = dir("batch");
        fs::write(d.join("f"), b"x").unwrap();
        let b = DurableBatch::open(&d).unwrap();
        b.sync_fs().unwrap();
        assert!(
            DurableBatch::open(&d.join("f")).is_err(),
            "a file is not a folder"
        );
        assert!(DurableBatch::open(&d.join("no/such")).is_err());
        std::os::unix::fs::symlink(&d, d.join("link")).unwrap();
        assert!(
            DurableBatch::open(&d.join("link")).is_err(),
            "a link is not followed"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn syncfs_only_on_the_known_file_systems_and_kernels() {
        for (t, d) in [
            (0xEF53, "ext4"),
            (0xEF53, "ext3"),
            (0x9123_683E, "btrfs"),
            (0x5846_5342, "xfs"),
            (0xF2F5_2010, "f2fs"),
        ] {
            assert!(syncfs_is_enough(t, d, "6.8.0-41-generic\n"));
            assert!(syncfs_is_enough(t, d, "5.17.0"));
            assert!(syncfs_is_enough(t, d, "5.17.0-rc3"));
            assert!(
                !syncfs_is_enough(t, d, "5.17.0-rc2"),
                "the change came in 5.17-rc3"
            );
            assert!(
                !syncfs_is_enough(t, d, "5.16.20"),
                "before 5.17 the error of the commit is dropped"
            );
            assert!(!syncfs_is_enough(t, d, ""));
        }
        // 0xEF53 from the old ext2 driver, or a mount not found: an fsync of each file.
        assert!(!syncfs_is_enough(0xEF53, "ext2", "7.0.0"));
        assert!(!syncfs_is_enough(0xEF53, "", "7.0.0"));
        // FUSE, NFS, eCryptfs, overlay, tmpfs: an fsync of each file.
        for t in [0x6573_5546, 0x6969, 0xF15F, 0x794C_7630, 0x0102_1994] {
            assert!(!syncfs_is_enough(t, "ext4", "7.0.0"), "{t:#x}");
        }
    }

    #[test]
    fn the_type_of_a_mount_is_read_by_its_device() {
        let mi = "22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
                  40 22 0:45 / /home rw shared:2 - btrfs /dev/sda1 rw,subvol=/home\n\
                  41 22 8:17 / /mnt rw shared:3 master:1 - ext2 /dev/sdb1 rw\n";
        assert_eq!(
            mount_type(mi, libc::makedev(259, 2)).as_deref(),
            Some("ext4")
        );
        assert_eq!(
            mount_type(mi, libc::makedev(8, 17)).as_deref(),
            Some("ext2")
        );
        assert_eq!(
            mount_type(mi, libc::makedev(0, 45)).as_deref(),
            Some("btrfs")
        );
        assert_eq!(mount_type(mi, libc::makedev(8, 1)), None);
    }

    trait FromModeForTest {
        fn from_mode_for_test(mode: u32) -> fs::Permissions;
    }
    impl FromModeForTest for fs::Permissions {
        fn from_mode_for_test(mode: u32) -> fs::Permissions {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(mode)
        }
    }
}
