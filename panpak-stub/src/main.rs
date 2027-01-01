// SPDX-License-Identifier: MIT OR Apache-2.0
// Panpak stub: verify (spec §5) -> materialize -> Landlock sandbox -> exec.
// Build: cargo build --release --target x86_64-unknown-linux-musl
#[cfg(test)]
#[path = "../../testsupport/skip.rs"]
mod skip;
#[cfg(test)]
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
use anyhow::{bail, ensure, Context, Result};
#[cfg(test)]
use panpak_core::read_footer;
use panpak_core::space::Space;
use panpak_core::{bail_code, coded, ensure_code, ErrorCode};
use panpak_core::{hex, parse_index, verify, Chunk, ChunkDecoder, Entry, Kind};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(target_arch = "x86_64")]
mod busrouter;
mod camera;
mod chooser;
mod dbus_layer;
mod direct;
mod envprobe;
mod homelinks;
mod leftover;
mod opener;
mod probe;
mod pyccache;
mod receiver;
#[cfg(test)]
mod seccomp_test;
mod sharedtmp;
mod soundfilter;
#[cfg(test)]
mod testutil;
mod view;
mod window;
mod wxhint;

/// A file that is past this size is written by several threads at once, each a part of it (the others are one piece of work).
const MAX_ASSEMBLE: u64 = 8 << 20;

/// Create `base/rel` one level at a time, refusing symlinks or non-dirs
/// in prefixes: `create_dir_all` would follow them (tmp escape).
fn mkdir_secure(base: &Path, rel: &Path) -> Result<()> {
    let mut cur = base.to_path_buf();
    for c in rel.components() {
        cur.push(c);
        match fs::symlink_metadata(&cur) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur)?;
            }
            Err(e) => return Err(e.into()),
            Ok(m) => {
                ensure!(!m.file_type().is_symlink(), "unexpected symlink in path");
                ensure!(m.is_dir(), "non-directory prefix");
            }
        }
    }
    Ok(())
}

/// Run `f` on every item, on `threads` threads, stopping at the first error.
fn par_each<T: Sync>(
    items: &[T],
    threads: usize,
    f: &(dyn Fn(&T) -> Result<()> + Sync),
) -> Result<()> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                if failed.lock().map(|e| e.is_some()).unwrap_or(true) {
                    break;
                }
                if let Err(e) = f(item) {
                    if let Ok(mut slot) = failed.lock() {
                        slot.get_or_insert(e);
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

/// Where the bytes of a chunk come from when a tree is made: the package itself (`install`, a start of a package file), or what an update
/// downloaded together with the files of the tree it replaces (`prepare --chunks`). Shared by the threads that make the files: it holds no
/// state that changes (a package is read with `pread`), and every thread brings its own decoder and buffer.
trait ChunkSource: Sync {
    /// The raw bytes of chunk `c`, checked against its hash.
    fn raw<'a>(
        &self,
        c: &Chunk,
        dec: &mut ChunkDecoder,
        scratch: &'a mut Vec<u8>,
    ) -> Result<&'a [u8]>;
    /// Is chunk `c` here already (in the files of the installed version or in the download)? A package has all of them.
    fn has(&self, _c: &Chunk) -> bool {
        true
    }
    /// Where a patch is read from and which tree it starts from, when the source has them (an update).
    fn patches(&self) -> Option<PatchSource<'_>> {
        None
    }
}

/// What an update has for rebuilding a file by a patch: the folder of the downloaded patches (a file for each, named by its hash) and the tree of the
/// installed version, which holds the file that the patch starts from.
struct PatchSource<'a> {
    dir: &'a Path,
    old_tree: &'a panpak_core::treefs::Tree,
    /// The files of the installed version, and its shared libraries by their name without version (where a renamed library's patch starts from).
    old_files: &'a std::collections::HashSet<PathBuf>,
    old_names: &'a std::collections::HashMap<String, Vec<PathBuf>>,
}

/// The chunks of an open package file.
struct PackageChunks<'f> {
    f: &'f File,
}

impl ChunkSource for PackageChunks<'_> {
    fn raw<'a>(
        &self,
        c: &Chunk,
        dec: &mut ChunkDecoder,
        scratch: &'a mut Vec<u8>,
    ) -> Result<&'a [u8]> {
        use std::os::unix::fs::FileExt;
        let mut comp = vec![0u8; c.comp as usize];
        self.f.read_exact_at(&mut comp, c.off)?;
        // Cap = declared raw (validated by the parser: <= 1 MiB).
        dec.decode(&comp, c.raw as u64, scratch)?;
        panpak_core::verify_chunk(c, scratch)?;
        Ok(scratch)
    }
}

/// The chunks of an update: the ones that were downloaded (a file `<hash in hex>` of the folder, the compressed chunk as it is in the
/// package) and the ones that the files of an installed tree already hold (found by the index of that version). A chunk is checked against
/// its hash wherever it comes from; one that is in neither is an error that says which.
struct StagedChunks {
    dir: Option<PathBuf>,
    /// The tree of the installed version (the files that patches start from), read so that no link leads out of it.
    old_tree: Option<panpak_core::treefs::Tree>,
    old_files: std::collections::HashSet<PathBuf>,
    old_names: std::collections::HashMap<String, Vec<PathBuf>>,
    /// hash -> (file of the old tree, relative to it, offset in it, raw length)
    old: std::collections::HashMap<[u8; 32], (PathBuf, u64, u32)>,
}

impl StagedChunks {
    /// `old_tree` and the index of its version (`old_chunks`, `old_entries`): where each of its chunks is in its files.
    /// Nothing of the old tree is used when it cannot be opened.
    fn new(dir: Option<PathBuf>, old: Option<(&Path, &[Chunk], &[Entry])>) -> Self {
        let old_tree = old.and_then(|(t, _, _)| panpak_core::treefs::Tree::open(t).ok());
        let old = old.filter(|_| old_tree.is_some());
        let mut map = std::collections::HashMap::new();
        if let Some((_, chunks, entries)) = old {
            for e in entries {
                let Kind::File { chunks: ids } = &e.kind else {
                    continue;
                };
                let mut off = 0u64;
                for &id in ids {
                    let c = &chunks[id as usize];
                    map.entry(c.hash)
                        .or_insert_with(|| (e.path.clone(), off, c.raw));
                    off += c.raw as u64;
                }
            }
        }
        let old_files: std::collections::HashSet<PathBuf> = old
            .map(|(_, _, es)| {
                es.iter()
                    .filter(|e| matches!(e.kind, Kind::File { .. }))
                    .map(|e| e.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        let old_names =
            panpak_core::patch::libraries_by_name(old_files.iter().map(|p| p.as_path()));
        Self {
            dir,
            old_tree,
            old_files,
            old_names,
            old: map,
        }
    }
}

impl ChunkSource for StagedChunks {
    fn has(&self, c: &Chunk) -> bool {
        self.old
            .get(&c.hash)
            .is_some_and(|(_, _, len)| *len == c.raw)
            || self.dir.as_ref().is_some_and(|d| {
                fs::metadata(d.join(hex(&c.hash))).is_ok_and(|m| m.len() == c.comp as u64)
            })
    }

    fn patches(&self) -> Option<PatchSource<'_>> {
        Some(PatchSource {
            dir: self.dir.as_deref()?,
            old_tree: self.old_tree.as_ref()?,
            old_files: &self.old_files,
            old_names: &self.old_names,
        })
    }

    fn raw<'a>(
        &self,
        c: &Chunk,
        dec: &mut ChunkDecoder,
        scratch: &'a mut Vec<u8>,
    ) -> Result<&'a [u8]> {
        use std::os::unix::fs::FileExt;
        if let (Some((path, off, len)), Some(tree)) = (self.old.get(&c.hash), &self.old_tree) {
            if *len == c.raw {
                // A damaged file of the old tree is not an error here: the chunk is looked for in the download next.
                let mut bytes = vec![0u8; *len as usize];
                if tree
                    .open_regular(path)
                    .and_then(|f| f.read_exact_at(&mut bytes, *off))
                    .is_ok()
                    && panpak_core::verify_chunk(c, &bytes).is_ok()
                {
                    scratch.clear();
                    scratch.extend_from_slice(&bytes);
                    return Ok(scratch);
                }
            }
        }
        let dir = self.dir.as_ref().with_context(|| {
            format!(
                "chunk {} is not in the files of the installed version and no download was given",
                hex(&c.hash)
            )
        })?;
        let file = dir.join(hex(&c.hash));
        let comp = fs::read(&file).with_context(|| {
            format!(
                "chunk {} is neither in the installed files nor in {}",
                hex(&c.hash),
                dir.display()
            )
        })?;
        ensure!(
            comp.len() == c.comp as usize,
            "chunk {}: the downloaded file has {} bytes, the index says {}",
            hex(&c.hash),
            comp.len(),
            c.comp
        );
        dec.decode(&comp, c.raw as u64, scratch)?;
        panpak_core::verify_chunk(c, scratch)?;
        Ok(scratch)
    }
}

/// Write the shared blob (atomic) and link it with a hardlink;
/// fallback to copy if the fs does not support hardlinks. A copy is synced at once (`fsync`), whichever way the tree is made durable
/// afterwards: copies are rare, and so the rule of PANPAK-FORMAT.md 6.2 holds for them on every file system.
fn link_or_copy(blob: &Path, dst: &Path, buf: Option<&[u8]>, mode: u32) -> Result<()> {
    if fs::hard_link(blob, dst).is_ok() {
        return Ok(());
    }
    let data = match buf {
        Some(b) => b.to_vec(),
        None => fs::read(blob)?,
    };
    let mut f = File::create(dst).with_context(|| format!("make {}", dst.display()))?;
    f.write_all(&data)
        .with_context(|| format!("write {}", dst.display()))?;
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.sync_all()
        .with_context(|| format!("sync {}", dst.display()))?;
    Ok(())
}

/// Strip write bits from files and dirs (symlinks excluded: they have no
/// permissions of their own and set_permissions would follow them). Defense in depth beyond Landlock.
fn strip_write_bits(root: &Path) -> Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(p) = stack.pop() {
        let m = fs::symlink_metadata(&p)?;
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            for e in fs::read_dir(&p)? {
                stack.push(e?.path());
            }
        }
        let mode = m.permissions().mode();
        if mode & 0o222 != 0 {
            fs::set_permissions(&p, fs::Permissions::from_mode(mode & !0o222))?;
        }
    }
    Ok(())
}

/// Make an already materialized tree non-writable (idempotent).
/// The marker is a *sibling* file of the tree: nothing can be created inside,
/// the tree is already a-w.
fn ensure_tree_readonly(tree: &Path) -> Result<()> {
    let marker = tree.with_extension("readonly");
    if marker.exists() {
        return Ok(());
    }
    strip_write_bits(tree)?;
    File::create(&marker)?;
    Ok(())
}

/// The modification time of every folder and link of a tree in the store, and the earliest of a file: 2000-01-01T00:00:00Z. A package does not carry times, and the
/// time at which the store happened to create each entry is of no use: it made a cache file older than the folder that holds it (a folder gets a new time whenever an
/// entry is created in it, and `icon-theme.cache` comes before the folders that sort after it), and Qt ignores an icon cache that is older than its folder.
/// A cache file that describes a folder (`icon-theme.cache`) takes the latest time of that folder and of the folders below it (`tree_times`), so it is never older than what it describes.
pub const TREE_MTIME: i64 = 946_684_800;

/// How far above `TREE_MTIME` the time of a file can be: 2^25 seconds, a little more than a year.
const FILE_TIME_SPAN: u64 = 1 << 25;

/// The modification time of a file, from its content: `TREE_MTIME` and a number of seconds made of the first bytes of the name of its blob (the hash of its chunks and
/// its mode). The same content has the same time in every tree and every version, and another content has another time (but for a chance of one in 33 million), so a
/// program that keeps what it learned about a file by the time of the file (GIMP: the plug-ins that it has queried) asks again for the files that changed and for no other.
/// Files that are shared between trees (hard links of the blobs) have one time, since it is the time of the inode.
pub fn content_mtime(blob: &str) -> i64 {
    let n = blob
        .get(..8)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or(0) as u64;
    TREE_MTIME + (n % FILE_TIME_SPAN) as i64
}

/// The time of every file and folder of a tree, made from what the package says and from nothing else (a store, a machine and a version give the same times):
/// a file has the time of its content (`content_mtime` of its blob); a folder has the time of its list, a number of seconds made like that of a file from the hash of
/// the names and the contents of its entries (a name, what it is, and the name of the blob, the target of the link or nothing for a folder), so a folder whose list changes has another
/// time, and a folder whose list is the same has the same one in every version. A link has `TREE_MTIME`. A cache that says it describes a folder (a file named
/// `icon-theme.cache`) is given the latest time of its folder and of the folders below, because GTK and Qt drop it when it is older than any of them.
fn tree_times(entries: &[Entry], chunks: &[Chunk]) -> std::collections::HashMap<PathBuf, i64> {
    use std::collections::{BTreeMap, HashMap};
    let mut list: BTreeMap<PathBuf, BTreeMap<Vec<u8>, Vec<u8>>> = BTreeMap::new();
    let mut times: HashMap<PathBuf, i64> = HashMap::new();
    for e in entries {
        let what: Vec<u8> = match &e.kind {
            Kind::File { chunks: ids } => {
                let name = blob_name(chunks, ids, e.mode);
                times.insert(e.path.clone(), content_mtime(&name));
                [b"f:".as_slice(), name.as_bytes()].concat()
            }
            Kind::Link(t) => [b"l:".as_slice(), t.as_bytes()].concat(),
            Kind::Dir => b"d:".to_vec(),
        };
        let mut child = e.path.clone();
        while let Some(parent) = child.parent() {
            use std::os::unix::ffi::OsStrExt;
            let name = child
                .file_name()
                .map(|n| n.as_bytes().to_vec())
                .unwrap_or_default();
            let w = if child == e.path {
                what.clone()
            } else {
                b"d:".to_vec()
            };
            list.entry(parent.to_path_buf())
                .or_default()
                .insert(name, w);
            child = parent.to_path_buf();
            if child.as_os_str().is_empty() {
                break;
            }
        }
    }
    for (dir, items) in &list {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let mut h = blake3::Hasher::new();
        h.update(b"panpak-folder-v1");
        for (name, what) in items {
            h.update(&(name.len() as u32).to_le_bytes());
            h.update(name);
            h.update(&(what.len() as u32).to_le_bytes());
            h.update(what);
        }
        times.insert(dir.clone(), content_mtime(&hex(h.finalize().as_bytes())));
    }
    // Folders without entries are the ones that the package lists as folders: the time of an empty list.
    for e in entries {
        if matches!(e.kind, Kind::Dir) {
            times.entry(e.path.clone()).or_insert_with(|| {
                content_mtime(&hex(blake3::Hasher::new()
                    .update(b"panpak-folder-v1")
                    .finalize()
                    .as_bytes()))
            });
        }
    }
    let caches: Vec<PathBuf> = entries
        .iter()
        .filter(|e| {
            matches!(e.kind, Kind::File { .. })
                && e.path.file_name().is_some_and(|n| n == "icon-theme.cache")
        })
        .map(|e| e.path.clone())
        .collect();
    let folders: Vec<&PathBuf> = list
        .keys()
        .filter(|p| !p.as_os_str().is_empty())
        .chain(
            entries
                .iter()
                .filter(|e| matches!(e.kind, Kind::Dir))
                .map(|e| &e.path),
        )
        .collect();
    for c in caches {
        let dir = c.parent().map(Path::to_path_buf).unwrap_or_default();
        let latest = folders
            .iter()
            .filter(|p| p.starts_with(&dir))
            .filter_map(|p| times.get(*p))
            .copied()
            .max()
            .unwrap_or(TREE_MTIME);
        times.insert(c, latest);
    }
    times
}

/// Give every entry of a tree the one time (`TREE_MTIME`) and take the write bits from the files and folders (a link has neither). The entries are
/// the ones that were made (the folders, the files and the links), so nothing is walked, and the work is shared between threads: it is a few thousand system calls on different inodes.
fn finalize_tree(
    root: &Path,
    paths: &[PathBuf],
    times: &std::collections::HashMap<PathBuf, i64>,
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    fn one(p: &Path, sec: i64) -> Result<()> {
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).context("path with a NUL")?;
        let t = libc::timespec {
            tv_sec: sec,
            tv_nsec: 0,
        };
        // SAFETY: utimensat(2) with a NUL-terminated path and two valid timespecs; the link itself is changed, never what it points to.
        unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                c.as_ptr(),
                [t, t].as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        let m = fs::symlink_metadata(p)?;
        if !m.file_type().is_symlink() {
            let mode = m.permissions().mode();
            if mode & 0o222 != 0 {
                fs::set_permissions(p, fs::Permissions::from_mode(mode & !0o222))?;
            }
        }
        Ok(())
    }
    let threads = work_threads().min(paths.len().max(1));
    let per = paths.len().div_ceil(threads.max(1)).max(1);
    let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
    std::thread::scope(|s| {
        for part in paths.chunks(per) {
            let failed = &failed;
            s.spawn(move || {
                for rel in part {
                    if let Err(err) = one(
                        &root.join(rel),
                        times.get(rel).copied().unwrap_or(TREE_MTIME),
                    ) {
                        if let Ok(mut f) = failed.lock() {
                            f.get_or_insert(err);
                        }
                        return;
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().ok().flatten() {
        return Err(e);
    }
    // The mark and the root last: they are not entries of the index (and a folder's own time does not change when its entries do not).
    one(&root.join(".complete"), TREE_MTIME)?;
    one(root, TREE_MTIME)
}

/// One file of a tree to make: where, from which chunks of the index, with which mode.
struct FileJob<'a> {
    dst: PathBuf,
    ids: &'a [u32],
    mode: u32,
    /// The path in the tree, and the patch that the index gives for the file, if any.
    rel: &'a Path,
    patch: Option<panpak_core::patch::PatchRef>,
}

struct Made {
    decode: std::time::Duration,
    write: std::time::Duration,
    threads: usize,
    /// How many blobs were written now (the others of the tree were in the store).
    blobs_written: usize,
}

/// How many threads make the files of a tree and sync them: the cores, at most 8 (the work is decoding, which uses a core each, and system
/// calls on different files).
fn sync_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 8)
        * 2
}

use panpak_core::work_threads;

use panpak_core::blob_name;

/// Does the blob hold the chunks that the index lists for the file: every chunk, read from the blob, has the hash of the index?
fn blob_matches(blob: &Path, chunks: &[Chunk], ids: &[u32]) -> bool {
    use std::io::Read;
    let Ok(mut f) = File::open(blob) else {
        return false;
    };
    let mut buf: Vec<u8> = Vec::new();
    for &id in ids {
        let c = &chunks[id as usize];
        // One read of the whole chunk (`read_to_end` on a `take` asks for a few bytes at a time and costs five calls for each chunk).
        buf.resize(c.raw as usize, 0);
        if f.read_exact(&mut buf).is_err() || panpak_core::verify_chunk(c, &buf).is_err() {
            return false;
        }
    }
    // Nothing after the last chunk.
    let mut extra = [0u8; 1];
    matches!(f.read(&mut extra), Ok(0))
}

/// The work folders that starts which were killed left in `blobs/` (`.work-<pid>-<time>`): the ones whose process is gone are removed. A folder whose
/// process still runs (an install at the same time) is left alone, and so is one whose number a later process has taken: that only costs space until
/// that process ends.
fn remove_stale_work_dirs(blobs: &Path) {
    let Ok(rd) = fs::read_dir(blobs) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(".work-") else {
            continue;
        };
        let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<i32>().ok()) else {
            continue;
        };
        if pid == std::process::id() as i32 {
            continue;
        }
        // SAFETY: kill(2) with signal 0 only asks whether the process exists.
        let gone = unsafe { libc::kill(pid, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            let _ = remove_partial_tree(&e.path());
        }
    }
}

/// One piece of work for the threads that make the files.
enum Work {
    /// A blob that is not in `blobs/` (or is there but is not what the index says): decoded and written into the work folder.
    Blob(usize),
    /// Chunks `from..to` of a large file, written at `off` (the file was made and sized beforehand): its chunks are decoded and written by
    /// several threads at once.
    Part {
        job: usize,
        from: usize,
        to: usize,
        off: u64,
    },
}

/// The chunks of a large file that one piece of work takes.
const PART_CHUNKS: usize = 16;

/// Is there room in the store for the files that are new? They are known from the index (every file that has no blob in the store yet, once),
/// so a start that cannot finish stops before it writes anything.
fn ensure_room(blobs: &Path, need: u64) -> Result<()> {
    if need == 0 {
        return Ok(());
    }
    panpak_core::writable::room(
        blobs.parent().unwrap_or(blobs),
        need,
        panpak_core::messages::NOTES_NOTHING,
    )
}

/// Rebuild a file from its patch and the same file of the installed version, writing it to `out`. Only data with a signed hash reaches the decompressor: the patch
/// is checked against the hash in the index, and so is the file it starts from; the result is then checked chunk by chunk against the index, as any file is.
fn rebuild_by_patch(
    ps: &PatchSource,
    p: &panpak_core::patch::PatchRef,
    job: &FileJob,
    chunks: &[Chunk],
    out: &mut File,
) -> Result<()> {
    use panpak_core::patch;
    use std::io::Write;
    let size: u64 = job
        .ids
        .iter()
        .map(|&id| chunks[id as usize].raw as u64)
        .sum();
    let base_rel = patch::locate_base(job.rel, &|q| ps.old_files.contains(q), ps.old_names)
        .context("no file of the installed version for the patch to start from")?;
    let meta = ps
        .old_tree
        .symlink_metadata(&base_rel)
        .context("the file of the installed version")?;
    ensure!(
        meta.file_type().is_file(),
        "the file of the installed version is not a file"
    );
    ensure!(
        patch::window_log(meta.len(), size).is_some(),
        "the files are too large for a patch"
    );
    ensure!(
        patch::enough_memory(meta.len(), size, patch::available_memory()),
        "not enough free memory for a patch"
    );
    let base = ps
        .old_tree
        .read(&base_rel)
        .context("read the file of the installed version")?;
    ensure!(
        blake3::hash(&base).as_bytes() == &p.base,
        "the installed file is not the one the patch starts from"
    );
    let comp = fs::read(ps.dir.join("patches").join(hex(&p.hash)))
        .context("the patch was not downloaded")?;
    ensure!(
        comp.len() == p.len as usize && blake3::hash(&comp).as_bytes() == &p.hash,
        "the patch does not match its hash in the index"
    );
    let mut at = 0usize;
    let mut pending: Vec<u8> = Vec::new();
    patch::apply(&base, &comp, size, &mut |piece| {
        pending.extend_from_slice(piece);
        let mut used = 0usize;
        while at < job.ids.len() {
            let c = &chunks[job.ids[at] as usize];
            let n = c.raw as usize;
            if pending.len() - used < n {
                break;
            }
            let raw = &pending[used..used + n];
            panpak_core::verify_chunk(c, raw)?;
            out.write_all(raw)?;
            used += n;
            at += 1;
        }
        pending.drain(..used);
        Ok(())
    })?;
    ensure!(
        at == job.ids.len() && pending.is_empty(),
        "the patch does not end at the end of the file"
    );
    Ok(())
}

/// Make the files of a tree. Every file, large or small, goes the same way: it is a blob of the store, named by the hashes of its chunks, and the
/// file of the tree is a link to it. A blob that is in the store is checked against the index (every chunk, read from the blob, has the hash that
/// the index gives) before it is linked, because the file of the tree is that very file. A blob that is not there is written into a work folder
/// (a large one by several threads, each a part of it), made durable, and only then named.
fn make_files(
    src: &dyn ChunkSource,
    chunks: &[Chunk],
    jobs: &[FileJob],
    blobs: &Path,
) -> Result<Made> {
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let total_of = |job: &FileJob| -> u64 {
        job.ids
            .iter()
            .map(|&id| chunks[id as usize].raw as u64)
            .sum()
    };
    // The names, and which blobs have to be made (once each): their size is the space that this start needs.
    let names: Vec<String> = jobs
        .iter()
        .map(|job| blob_name(chunks, job.ids, job.mode))
        .collect();
    let mut first_of: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut unique: Vec<(usize, bool)> = Vec::new();
    let mut need = 0u64;
    for (i, job) in jobs.iter().enumerate() {
        if !first_of.insert(names[i].as_str()) {
            continue;
        }
        let missing = fs::symlink_metadata(blobs.join(&names[i])).is_err();
        if missing {
            need += total_of(job);
        }
        unique.push((i, missing));
    }
    ensure_room(blobs, need)?;
    remove_stale_work_dirs(blobs);
    let work_dir = blobs.join(format!(
        ".work-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir(&work_dir).with_context(|| format!("make {}", work_dir.display()))?;
    // Opened now, before anything is written in it, so that the sync below reports any write error from here on (see `DurableBatch`).
    let batch = panpak_core::durable::DurableBatch::open(&work_dir)?;
    // The work: the large files by parts (they are the long pieces, first), then the other blobs, one piece each.
    let mut work: Vec<Work> = Vec::new();
    let mut large: Vec<usize> = Vec::new();
    // A large file that a patch rebuilds is made by one piece of work (the patch is applied from start to end), not by parts.
    let by_patch = |i: usize| {
        jobs[i].patch.is_some()
            && src.patches().is_some()
            && jobs[i].ids.iter().any(|&id| !src.has(&chunks[id as usize]))
    };
    for &(i, missing) in &unique {
        let total = total_of(&jobs[i]);
        if missing && total > MAX_ASSEMBLE && !by_patch(i) {
            let f = File::create(work_dir.join(&names[i]))?;
            f.set_len(total)?;
            let mut off = 0u64;
            for (n, group) in jobs[i].ids.chunks(PART_CHUNKS).enumerate() {
                work.push(Work::Part {
                    job: i,
                    from: n * PART_CHUNKS,
                    to: n * PART_CHUNKS + group.len(),
                    off,
                });
                off += group
                    .iter()
                    .map(|&id| chunks[id as usize].raw as u64)
                    .sum::<u64>();
            }
            large.push(i);
        }
    }
    for &(i, missing) in &unique {
        if !(missing && total_of(&jobs[i]) > MAX_ASSEMBLE && !by_patch(i)) {
            work.push(Work::Blob(i));
        }
    }

    let next = AtomicUsize::new(0);
    // The files of the tree that were linked already, while the other threads were still decoding (a blob that is in `blobs/` is linked at once).
    let linked: Vec<std::sync::atomic::AtomicBool> = (0..jobs.len())
        .map(|_| std::sync::atomic::AtomicBool::new(false))
        .collect();
    let failed: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
    let threads = work_threads().min(work.len().max(1));
    let results: std::sync::Mutex<Vec<(Vec<String>, std::time::Duration, std::time::Duration)>> =
        std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut written: Vec<String> = Vec::new();
                let (mut t_decode, mut t_write) =
                    (std::time::Duration::ZERO, std::time::Duration::ZERO);
                let run = (|| -> Result<()> {
                    let mut dec = ChunkDecoder::new()?;
                    let mut scratch = Vec::new();
                    loop {
                        let w = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = work.get(w) else {
                            return Ok(());
                        };
                        if failed.lock().map(|f| f.is_some()).unwrap_or(true) {
                            return Ok(());
                        }
                        let i = match item {
                            Work::Part { job, from, to, off } => {
                                let ji = *job;
                                let job = &jobs[ji];
                                let out = OpenOptions::new()
                                    .write(true)
                                    .open(work_dir.join(&names[ji]))?;
                                let mut at = *off;
                                for &id in &job.ids[*from..*to] {
                                    let t = std::time::Instant::now();
                                    let raw =
                                        src.raw(&chunks[id as usize], &mut dec, &mut scratch)?;
                                    t_decode += t.elapsed();
                                    let t = std::time::Instant::now();
                                    out.write_all_at(raw, at)?;
                                    at += raw.len() as u64;
                                    t_write += t.elapsed();
                                }
                                panpak_core::durable::start_writeback(&out);
                                continue;
                            }
                            Work::Blob(i) => *i,
                        };
                        let job = &jobs[i];
                        let name = names[i].as_str();
                        let blob = blobs.join(name);
                        let t = std::time::Instant::now();
                        if fs::symlink_metadata(&blob).is_ok() {
                            // In `blobs/`, so on disk. It is not taken on trust: the file of the tree is this very file, so a blob that is not what
                            // the signed index says would be inherited by the tree. It is taken out of the store then (the other trees that hold it
                            // keep their copy of the inode, which `repair` of those apps finds) and made again below.
                            if blob_matches(&blob, chunks, job.ids) {
                                ensure_blob_readonly(&blob)?;
                                link_or_copy(&blob, &job.dst, None, job.mode)?;
                                linked[i].store(true, Ordering::Relaxed);
                                t_write += t.elapsed();
                                continue;
                            }
                            fs::remove_file(&blob)?;
                        }
                        // Written one chunk after the other: the memory is a chunk, whatever the size of the file.
                        let path = work_dir.join(name);
                        let mut out = File::create(&path)?;
                        // A file that changed and whose chunks are not here is rebuilt from a patch when the download has one; any trouble with it, and the
                        // chunks are used (and said missing if they are not there).
                        if let (Some(p), Some(ps)) = (&job.patch, src.patches()) {
                            if job.ids.iter().any(|&id| !src.has(&chunks[id as usize])) {
                                let t = std::time::Instant::now();
                                match rebuild_by_patch(&ps, p, job, chunks, &mut out) {
                                    Ok(()) => {
                                        t_decode += t.elapsed();
                                        let t = std::time::Instant::now();
                                        panpak_core::durable::start_writeback(&out);
                                        drop(out);
                                        fs::set_permissions(
                                            &path,
                                            fs::Permissions::from_mode(job.mode & !0o222),
                                        )?;
                                        written.push(name.to_string());
                                        t_write += t.elapsed();
                                        continue;
                                    }
                                    Err(e) => {
                                        eprintln!(
                                            "panpak: the patch of {} was not used: {e:#}",
                                            job.rel.display()
                                        );
                                        out = File::create(&path)?;
                                    }
                                }
                            }
                        }
                        for &id in job.ids {
                            let t = std::time::Instant::now();
                            let raw = src.raw(&chunks[id as usize], &mut dec, &mut scratch)?;
                            t_decode += t.elapsed();
                            let t = std::time::Instant::now();
                            out.write_all(raw)?;
                            t_write += t.elapsed();
                        }
                        let t = std::time::Instant::now();
                        panpak_core::durable::start_writeback(&out);
                        drop(out);
                        // Shared blob: never writable (defense in depth).
                        fs::set_permissions(&path, fs::Permissions::from_mode(job.mode & !0o222))?;
                        written.push(name.to_string());
                        t_write += t.elapsed();
                    }
                })();
                if let Err(e) = run {
                    if let Ok(mut f) = failed.lock() {
                        f.get_or_insert(e);
                    }
                }
                if let Ok(mut r) = results.lock() {
                    r.push((written, t_decode, t_write));
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().ok().flatten() {
        return Err(e);
    }
    let mut made = Made {
        decode: std::time::Duration::ZERO,
        write: std::time::Duration::ZERO,
        threads,
        blobs_written: 0,
    };
    let mut written: Vec<String> = Vec::new();
    for (w, d, t) in results.into_inner().unwrap_or_default() {
        written.extend(w);
        made.decode += d;
        made.write += t;
    }
    // The large blobs were written by parts: now they are whole, and get their mode like the others.
    for &i in &large {
        fs::set_permissions(
            work_dir.join(&names[i]),
            fs::Permissions::from_mode(jobs[i].mode & !0o222),
        )?;
        written.push(names[i].clone());
    }
    made.blobs_written = written.len();
    // Publish the blobs: on disk first, then named. One `syncfs` of the file system of the work folder waits for all of them (each was asked
    // to start its writeback as it was written); a sync per file costs much more on btrfs (PANPAK-FORMAT.md 6.2). Where `syncfs` is not
    // known to be enough, each blob is synced.
    let t = std::time::Instant::now();
    panpak_core::failpoint!("prepare.blobs_written");
    if !written.is_empty() {
        if batch.uses_syncfs() {
            batch.sync_fs()?;
        } else {
            let in_work: Vec<PathBuf> = written.iter().map(|n| work_dir.join(n)).collect();
            panpak_core::durable::fsync_files(&in_work, sync_threads())?;
        }
        panpak_core::failpoint!("prepare.blobs_synced");
        par_each(&written, work_threads(), &|n: &String| {
            let dst = blobs.join(n);
            if fs::symlink_metadata(&dst).is_ok() {
                // Another start named it meanwhile: that one is on disk (it was synced before it was named), this copy goes.
                let _ = fs::remove_file(work_dir.join(n));
                Ok(())
            } else {
                fs::rename(work_dir.join(n), &dst).with_context(|| format!("name the blob {n}"))
            }
        })?;
        panpak_core::failpoint!("prepare.blobs_named");
        panpak_core::durable::fsync_dir(blobs)?;
    }
    fs::remove_dir(&work_dir).with_context(|| format!("remove {}", work_dir.display()))?;
    // The rest of the files of the tree, linked to their blobs (every one of them is in `blobs/` now).
    par_each(
        &(0..jobs.len()).collect::<Vec<_>>(),
        work_threads(),
        &|&i: &usize| {
            if linked[i].load(Ordering::Relaxed) {
                return Ok(());
            }
            let job = &jobs[i];
            let blob = blobs.join(&names[i]);
            ensure_blob_readonly(&blob)?;
            link_or_copy(&blob, &job.dst, None, job.mode)
        },
    )?;
    made.write += t.elapsed();
    panpak_core::failpoint!("prepare.files_linked");
    Ok(made)
}

/// Remove what a start that was killed left in `<root>.partial`. Its folders may already be read-only (the last steps before the publish take the
/// write bits away), and a read-only folder cannot lose its entries: they are made writable first. Links are never followed.
fn remove_partial_tree(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755))?;
            for e in fs::read_dir(&p)? {
                stack.push(e?.path());
            }
        }
    }
    fs::remove_dir_all(path).with_context(|| format!("remove {}", path.display()))
}

/// Materialize the tree of a package file into the store (see `materialize_from`).
fn materialize(
    f: &mut File,
    store: &Path,
    root: &[u8; 32],
    chunks: &[Chunk],
    entries: &[Entry],
) -> Result<PathBuf> {
    materialize_from(&PackageChunks { f: &*f }, store, root, chunks, entries)
}

/// Materialize the tree into the store; chunks are verified before use.
/// Identical files (by content+mode) share the same inode from store/blobs.
///
/// Durable in this order (PANPAK-FORMAT.md 6.2): the data of every file is written back, then the folders of the tree, and only then
/// is the tree published with a rename and the `trees` folder synced: nothing that names the tree can be on disk before the tree.
fn materialize_from(
    src: &dyn ChunkSource,
    store: &Path,
    root: &[u8; 32],
    chunks: &[Chunk],
    entries: &[Entry],
) -> Result<PathBuf> {
    use std::collections::HashMap;
    let tree = store.join("trees").join(hex(root));
    if tree.join(".complete").exists() {
        ensure_tree_readonly(&tree)?;
        return Ok(tree);
    } // Fast startup.
      // Making a tree is work that a collection must not see half done (a start of a package that is not installed does it too): the store lock, shared, for as long as it takes.
    let _store_lock = panpak_core::applock::store_shared(store, panpak_core::applock::WAIT)?;
    // Where the time goes (shown with PANPAK_DEBUG): decoding the chunks, writing files and links, making the tree durable.
    let t_start = std::time::Instant::now();
    // One builder per tree: starts that overlap on a store without the tree wait here, then find it done.
    // The lock goes with the file descriptor, so a builder that dies never leaves the others stuck.
    fs::create_dir_all(store.join("trees"))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(tree.with_extension("lock"))
        .context("open the tree lock")?;
    // SAFETY: flock(2) on a descriptor this function owns.
    ensure!(
        unsafe { libc::flock(std::os::unix::io::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) } == 0,
        "cannot lock the tree"
    );
    if tree.join(".complete").exists() {
        ensure_tree_readonly(&tree)?;
        return Ok(tree);
    }
    // Under the lock nobody else writes here: a folder from a start that was killed is removed, and the
    // new one is built apart and published with one rename.
    let tmp = tree.with_extension("partial");
    remove_partial_tree(&tmp)?;
    fs::create_dir_all(&tmp)?;
    // Opened before anything is written in the tree (see `DurableBatch`).
    let batch = panpak_core::durable::DurableBatch::open(&tmp)?;
    let blobs = store.join("blobs");
    fs::create_dir_all(&blobs)?;

    // Pass 1: the folders (one thread) and the list of the files to make. No symlink exists yet in tmp.
    let t_pass1 = std::time::Instant::now();
    let mut jobs: Vec<FileJob> = Vec::new();
    // The folders: every one the index names and every parent of a file, made level by level (a level needs the one above), the folders of a level
    // on several threads. The tree is a folder that this start has just made, under its lock, and holds no link yet (links come after the files),
    // so a plain `mkdir` is safe; `mkdir_secure`, which checks every component of the path, was a third of the time of making 940 folders.
    let mut dir_modes: HashMap<&Path, u32> = HashMap::new();
    let mut made_dirs: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let add_with_parents = |p: &Path, set: &mut std::collections::BTreeSet<PathBuf>| {
        let mut cur = Some(p);
        while let Some(c) = cur {
            if c.as_os_str().is_empty() || !set.insert(c.to_path_buf()) {
                break;
            }
            cur = c.parent();
        }
    };
    let mut seen: std::collections::HashSet<&Path> = std::collections::HashSet::new();
    for e in entries {
        ensure!(seen.insert(e.path.as_path()), "path already exists");
        match &e.kind {
            Kind::Dir => {
                dir_modes.insert(&e.path, e.mode);
                add_with_parents(&e.path, &mut made_dirs);
            }
            Kind::Link(_) => {
                if let Some(parent) = e.path.parent() {
                    add_with_parents(parent, &mut made_dirs);
                }
            }
            Kind::File { chunks: ids } => {
                let dst = tmp.join(&e.path);
                if let Some(parent) = e.path.parent() {
                    add_with_parents(parent, &mut made_dirs);
                }
                jobs.push(FileJob {
                    dst,
                    ids,
                    mode: e.mode,
                    rel: &e.path,
                    patch: e.info.patch,
                });
            }
        }
    }
    let mut levels: Vec<Vec<&PathBuf>> = Vec::new();
    for d in &made_dirs {
        let depth = d.components().count();
        if levels.len() < depth {
            levels.resize_with(depth, Vec::new);
        }
        levels[depth - 1].push(d);
    }
    for level in &levels {
        par_each(level, work_threads(), &|rel: &&PathBuf| {
            let path = tmp.join(rel.as_path());
            fs::create_dir(&path).with_context(|| format!("make the folder {}", path.display()))?;
            if let Some(mode) = dir_modes.get(rel.as_path()) {
                fs::set_permissions(&path, fs::Permissions::from_mode(*mode))?;
            }
            Ok(())
        })?;
    }
    for job in &jobs {
        ensure!(
            fs::symlink_metadata(&job.dst).is_err(),
            "path already exists"
        );
    }
    panpak_core::failpoint!("prepare.folders_made");
    // Pass 1b: the files, on every core. A file whose blob is already in the store is only linked: the blob is named by the hashes of its
    // chunks, which the index gives, so nothing of it is decoded or written. The others are decoded and written into a work folder, made durable,
    // and only then named in `blobs/` (see `make_files`).
    let t_folders = t_pass1.elapsed();
    let t_files_pass = std::time::Instant::now();
    let made = make_files(src, chunks, &jobs, &blobs)?;
    let t_files_wall = t_files_pass.elapsed();
    let t_after = std::time::Instant::now();
    let (t_decode, t_write) = (made.decode, made.write);

    // Pass 2: symlinks, checking the target RESOLVED against the
    // link's directory (spec §5.5): a relative target with leading ".."
    // is legal if it stays inside the root (e.g. usr/translations/x ->
    // ../share/... == usr/share/...). A purely lexical check on the
    // lone target would give false positives; chains stay verified
    // later (pass 3).
    use panpak_core::link_escapes as escaped;
    let mut links: HashMap<PathBuf, String> = HashMap::new();
    for e in entries {
        if let Kind::Link(t) = &e.kind {
            ensure!(
                !escaped(&e.path, t),
                "symlink escapes root: {}",
                e.path.display()
            );
            let dst = tmp.join(&e.path);
            if let Some(parent) = e.path.parent() {
                if !parent.as_os_str().is_empty() {
                    mkdir_secure(&tmp, parent)?;
                }
            }
            ensure!(fs::symlink_metadata(&dst).is_err(), "path already exists");
            std::os::unix::fs::symlink(t, &dst)?;
            links.insert(e.path.clone(), t.clone());
        }
    }

    // The link to the farm of this tree: the library path of the app leads through it (`panpak_core::libpath`). It is not part of
    // the package, so it does not change the root hash; it goes in before the tree is made read-only, and before
    // pass 3, so that a link of the package that leads through it is followed as it will be (out of the tree, and refused).
    let farm_link = tmp.join(panpak_core::libpath::FARM_LINK);
    ensure!(
        fs::symlink_metadata(&farm_link).is_err(),
        "the package has a path that the runtime keeps for the farm: {}",
        panpak_core::libpath::FARM_LINK
    );
    std::os::unix::fs::symlink(panpak_core::libpath::farm_target(&hex(root)), &farm_link)?;
    // The mark of a complete tree is the runtime's too: a package that has the name is refused, so the mark is always a file made here.
    ensure!(
        fs::symlink_metadata(tmp.join(".complete")).is_err(),
        "the package has a path that the runtime keeps for its mark of a complete tree: .complete"
    );
    // Pass 3: every link is followed by the kernel, below the root of the tree (`openat2` with `RESOLVE_BENEATH`): two links
    // that are each inside can lead out together (`x/b -> ..` and `x/a -> b/../y`: the kernel follows `b` before the `..`),
    // which no check of the names can see. A link that leads to a name that does not exist stays: `.farm` is already made, and the runtime adds
    // nothing else to the tree that a link could lead through.
    let tree_fs = panpak_core::treefs::Tree::open(&tmp)?;
    let mut link_paths: Vec<&PathBuf> = links.keys().collect();
    link_paths.sort();
    for path in link_paths {
        match tree_fs.link_leaves(path) {
            Ok(false) => {}
            Ok(true) => bail!("symlink chain escapes root: {}", path.display()),
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                bail!("symlink chain too long or cyclic: {}", path.display())
            }
            Err(e) => {
                return Err(
                    anyhow::Error::new(e).context(format!("follow the link {}", path.display()))
                )
            }
        }
    }

    let t_links_only = t_after.elapsed();
    let t_links = std::time::Instant::now();
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(tmp.join(".complete"))?;
    }
    // One time for everything, and nothing writable, before the tree is published (defense in depth).
    let mut all: Vec<PathBuf> = made_dirs.iter().cloned().collect();
    all.extend(
        entries
            .iter()
            .filter(|e| !matches!(e.kind, Kind::Dir))
            .map(|e| e.path.clone()),
    );
    // The time of each file comes from its content and the time of each folder from its list (see `tree_times`); links have `TREE_MTIME`.
    let times = tree_times(entries, chunks);
    finalize_tree(&tmp, &all, &times)?;
    panpak_core::failpoint!("prepare.tree_complete");
    let t_meta = t_links.elapsed();
    let t_sync = std::time::Instant::now();
    // Everything is made; now it is made durable before it is named: one `syncfs` of the file system of the tree (its folders, its
    // links, the mark, and the copies of files that could not be linked), then `blobs/` on its own, in case it is on another file system.
    // Where `syncfs` is not known to be enough: the mark and every folder of the tree, each with `fsync`.
    if batch.uses_syncfs() {
        batch.sync_fs()?;
    } else {
        panpak_core::durable::fsync_file(&tmp.join(".complete"))?;
        fsync_tree_dirs(&tmp)?;
    }
    let t_tree = t_sync.elapsed();
    panpak_core::durable::fsync_dir(&blobs)?;
    let t_blobs = t_sync.elapsed();
    panpak_core::failpoint!("prepare.tree_synced");
    fs::rename(&tmp, &tree)?;
    panpak_core::failpoint!("prepare.tree_renamed");
    panpak_core::durable::fsync_dir(&store.join("trees"))?;
    if panpak_core::debug_enabled() {
        eprintln!(
            "panpak: debug: folders {:.0} ms, files {:.0} ms (wall), links {:.0} ms; tree made in {:.0} ms ({} threads, {} blobs written for {} files): decode {:.0} ms, write {:.0} ms (cpu time of all threads), links and times {:.0} ms, sync {:.0} ms (the tree {:.0}, blobs folder {:.0}; syncfs: {})",
            t_folders.as_secs_f64() * 1000.0,
            t_files_wall.as_secs_f64() * 1000.0,
            t_links_only.as_secs_f64() * 1000.0,
            t_start.elapsed().as_secs_f64() * 1000.0,
            made.threads,
            made.blobs_written,
            jobs.len(),
            t_decode.as_secs_f64() * 1000.0,
            t_write.as_secs_f64() * 1000.0,
            t_meta.as_secs_f64() * 1000.0,
            t_sync.elapsed().as_secs_f64() * 1000.0,
            t_tree.as_secs_f64() * 1000.0,
            (t_blobs - t_tree).as_secs_f64() * 1000.0,
            batch.uses_syncfs()
        );
    }
    File::create(tree.with_extension("readonly"))?;
    drop(lock);
    Ok(tree)
}

/// `fsync` of every folder of a tree (links, files and folders made in them are entries of their folder). A folder is synced on its own
/// (a rule of the file system, not of ours), and a sync that waits for the disk costs the same however little it has to write: 938 folders one
/// after the other took 5 ms each. Several at a time wait for the same write of the disk together, so a few threads do them.
fn fsync_tree_dirs(root: &Path) -> Result<()> {
    let mut dirs = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                stack.push(e.path());
            }
        }
        dirs.push(d);
    }
    panpak_core::durable::fsync_dirs(&dirs, sync_threads())
}

/// Blob from a previous version (still writable): strip the write bits.
fn ensure_blob_readonly(blob: &Path) -> Result<()> {
    let mode = fs::symlink_metadata(blob)?.permissions().mode();
    if mode & 0o222 != 0 {
        fs::set_permissions(blob, fs::Permissions::from_mode(mode & !0o222))?;
    }
    Ok(())
}

/// ABI resolution (spec §7, SONAME-granular v1).
/// Symbol versions are not compared: at equal name the host is used,
/// and if incompatible the loader fails explicitly
/// (fail-closed), never a silently wrong lib.
#[cfg(test)]
use panpak_core::abi;
mod resolution;

/// Landlock core shared with tests: read-only+execute tree,
/// app data and /tmp read+write, rest of fs read-only.
/// No silent fallback (the caller checks NotEnforced).
///
/// Detect the highest supported ABI (best-effort V9..V1) and try
/// per-single-node /dev rules (null, zero, full, urandom, random, tty).
/// If the kernel refuses per-file rules, fall back to whole /dev in RW
/// (privileged nodes stay DAC-protected): never a silent denial,
/// always and only between these two explicit choices.
/// Pure network decision (testable): what to do when the kernel offers/denies V4.
#[derive(Debug, PartialEq, Eq)]
enum NetDecision {
    /// Filter (handle net + allowlist/deny).
    Enforce,
    /// Old kernel + explicit opt-out: run unfiltered, with warning.
    UnfilteredWarn,
    /// Old kernel without opt-out, or unhonorable network=true: refuse.
    Refuse(&'static str),
}

fn decide_net(has_v4: bool, wants_net: bool, allow_unfiltered: bool) -> NetDecision {
    match (has_v4, wants_net, allow_unfiltered) {
        (true, _, _) => NetDecision::Enforce,
        (false, true, _) => NetDecision::Refuse("this app's network rules (allowed ports) need Linux 6.7 or newer (Landlock ABI >= V4)"),
        (false, false, true) => NetDecision::UnfilteredWarn,
        (false, false, false) => NetDecision::Refuse(
            "network cannot be filtered on this kernel (Landlock < V4): rerun with --network-unfiltered or upgrade the kernel",
        ),
    }
}

/// `network = true` with no port listed asks for the whole network: nothing is filtered, so the kernel does not need Landlock V4 and no start is refused.
/// With any port listed the filter of TCP ports stays, and only those ports pass.
fn network_unlimited(network: bool, allow_tcp: &[u16], bind_tcp: &[u16]) -> bool {
    network && allow_tcp.is_empty() && bind_tcp.is_empty()
}

/// The view of an app that asks for no network has a network namespace of its own with only the loopback interface (see
/// `ViewPlan::no_network`). Nothing in it reaches the host or another app, so the Landlock filter of TCP ports is not
/// applied there: the app may use the loopback as it likes (a local server on a port it picks, as OpenShot does).
fn loopback_only_view(in_view: bool, any_network: bool) -> bool {
    in_view && !any_network
}

/// Grant for `panpak open`: exact file (always RW if write/rename)
/// plus, only with rename, create/rename/remove rights in the
/// parent folder WITHOUT reading/listing neighbors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OpenGrant {
    write: bool,
    rename: bool,
}

/// Paths the sandbox opens besides the system ones, the tree and /tmp.
#[derive(Debug, Default)]
struct Access {
    /// Read and write: the two app roots and the `rw` home paths.
    rw: Vec<PathBuf>,
    /// Read only: the user's theme, font and icon files and the `ro` home paths.
    ro: Vec<PathBuf>,
    /// Path sockets every app may reach without listing them (Wayland, journal, resolver, audio with
    /// `audio = true`), only the ones that exist. Landlock V9 gets a `ResolveUnix` rule for each.
    sockets: Vec<PathBuf>,
    /// The environment of the user that the view shows, read-only, at the real paths (see `panpak_core::EnvLayers`). Only
    /// with the private home of the view; elsewhere the same files are in `ro`.
    env: panpak_core::EnvLayers,
    /// The sandbox runs inside the isolated view, which hides the sockets the manifest does not list.
    in_view: bool,
    /// The home folder, listable (`ReadDir`). Only set when the isolated view is active: there the
    /// home folder is an empty tmpfs that holds the granted folders only. Never set without the view.
    home_list: Option<PathBuf>,
    /// Places below a writable folder that stay executable (read and execute): the opener names of the runtime folder, which are the stub mounted read-only.
    exec: Vec<PathBuf>,
    /// Paths of `rw` that are the root of a FUSE mount (the tree of GVfs): they are already canonical and nothing may `stat` them or resolve them before the app starts, because
    /// the stat of the root of a stuck FUSE mount waits for its daemon and cannot be ended (docs/COMPATIBILITY.md, "Network locations with the permission gvfs").
    mount_roots: Vec<PathBuf>,
    /// The capture devices of the category `camera` (PANPAK-FORMAT.md §3.1.5), asked at this start: read, write and the device ioctl right.
    cameras: Vec<PathBuf>,
    /// For an app with `x11 = true`: `DISPLAY` as a path, given when the system's libxcb reads that form; the scope of abstract sockets then stays
    /// on (PANPAK-FORMAT.md §9). `Some("")`: the session has no `DISPLAY`, so there is no display to reach: the scope stays on and `DISPLAY` is left
    /// unset. `None`: the scope is off for the X11 app, as without the sign.
    x11_path: Option<String>,
    /// The folder of the socket of the sound server of Panpak (PANPAK-FORMAT.md §9.2): in the outer stub its place on the host, in the inner stub
    /// its place in the view. None: the app has no `audio`, or this system has no server of Panpak and the app has the socket of the session.
    sound_dir: Option<PathBuf>,
    /// The server of Panpak was expected but its folder could not be made: the app has no sound at all, never the socket of the session.
    sound_off: bool,
}

/// The writable roots that may be resolved (`canonicalize`) before the app starts: all but the roots of FUSE mounts (the stat of a stuck one cannot be ended).
fn roots_to_resolve(access: &Access) -> Vec<PathBuf> {
    access
        .rw
        .iter()
        .filter(|p| !access.mount_roots.contains(p))
        .cloned()
        .collect()
}

/// Refuse a link in `rel` below `home`: every part that exists must be a real
/// directory (the last one may be a file). Missing parts end the check.
fn reject_links(home: &Path, rel: &str) -> Result<()> {
    let mut cur = home.to_path_buf();
    for part in rel.split('/') {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e).with_context(|| format!("check {}", cur.display())),
            Ok(m) => ensure_code!(
                !m.file_type().is_symlink(),
                ErrorCode::E3000,
                "home path {rel}: {} is a symbolic link, refused (a link could point outside the granted folder)",
                cur.display()
            ),
        }
    }
    Ok(())
}

/// The home folder of the user as the isolated view shows it: canonical, a folder, not `/`. With it the view mounts the
/// private home of the app there; without it the view has no home to give.
fn view_home() -> Option<PathBuf> {
    dirs::home_dir()
        .and_then(|h| fs::canonicalize(h).ok())
        .filter(|h| h.is_dir() && h != Path::new("/"))
}

/// Resolve what the sandbox opens: the app roots, the readable user settings and the
/// `home_paths` of the manifest. An `rw` home path is created if missing and must be a
/// folder. Runs before Landlock is applied. `layered`: the view gives the app a private home with the environment of
/// the user as read-only mounts, so that environment is not a read rule.
fn access_for(
    man: &panpak_core::Manifest,
    dirs: &panpak_core::AppDirs,
    layered: bool,
) -> Result<Access> {
    let mut access = Access::default();
    access
        .rw
        .extend(dirs.roots().iter().map(|p| p.to_path_buf()));
    // Only an app with the category asks the devices: opening a camera can wake it.
    if man
        .permissions
        .as_ref()
        .is_some_and(panpak_core::Permissions::has_camera)
    {
        access.cameras = camera::capture_nodes();
    }
    if layered {
        access.env = panpak_core::env_layers();
        if panpak_core::question::is_one() {
            access.env = panpak_core::question::layers(std::mem::take(&mut access.env));
        }
    } else {
        access.ro.extend(panpak_core::readonly_user_paths());
    }
    access.ro.extend(panpak_core::system_cache_paths());
    let paths = man
        .permissions
        .as_ref()
        .and_then(|p| p.home_paths.as_deref())
        .unwrap_or_default();
    if paths.is_empty() {
        return Ok(access);
    }
    let home = dirs::home_dir().context("no home dir")?;
    for h in paths {
        reject_links(&home, &h.path)?;
        let full = home.join(&h.path);
        if h.access == "rw" {
            match fs::symlink_metadata(&full) {
                Ok(m) => ensure_code!(
                    m.is_dir(),
                    ErrorCode::E3000,
                    "home path {}: rw needs a folder, found a file",
                    h.path
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir_all(&full)
                        .with_context(|| format!("create {}", full.display()))?;
                }
                Err(e) => return Err(e).with_context(|| format!("check {}", full.display())),
            }
            access.rw.push(full);
        } else if full.exists() {
            access.ro.push(full);
        }
    }
    Ok(access)
}

/// The folders that the user gave the app, as paths of the host, with whether it can write them: its user folders (`granted`, from `xdg_grants`)
/// and its home paths. Where the file dialog may start when the app asks (`HostCtx::start_folder`).
fn granted_folders(
    man: &panpak_core::Manifest,
    granted: &[(String, String)],
    access: &Access,
) -> Vec<(PathBuf, bool)> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let xdg = granted.iter().map(|(_, rel)| home.join(rel)).map(|p| {
        let w = access.rw.contains(&p);
        (p, w)
    });
    let paths = man
        .permissions
        .as_ref()
        .and_then(|p| p.home_paths.as_deref())
        .unwrap_or_default()
        .iter()
        .map(|h| (home.join(&h.path), h.access == "rw"));
    xdg.chain(paths).collect()
}

/// The user folders the app may use: the ones pinned at install that `user-dirs.dirs` still names the
/// same way. A folder that changed, or that fails the rules now, is not granted (with a warning).
/// Granted folders go into `access`: `rw` ones are writable, `ro` ones readable. Returns (name, path
/// relative to home) of each.
fn xdg_grants(
    man: &panpak_core::Manifest,
    store: &Path,
    installed_mode: bool,
    access: &mut Access,
) -> Result<Vec<(String, String)>> {
    let wanted = man
        .permissions
        .as_ref()
        .and_then(|p| p.xdg_dirs.as_deref())
        .unwrap_or_default();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    if !installed_mode {
        eprintln!("panpak: user folders are only granted to an installed app; none given");
        return Ok(Vec::new());
    }
    let pin = match fs::read_to_string(store.join("apps").join(&man.app.id).join("xdg-dirs")) {
        Ok(t) => match panpak_core::parse_pin(&t) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("panpak: WARNING: user folder pin unusable ({}); none given, reinstall to grant them", panpak_core::err_text(&e));
                return Ok(Vec::new());
            }
        },
        Err(_) => {
            eprintln!("panpak: WARNING: no user folders were fixed at install; none given, reinstall to grant them");
            return Ok(Vec::new());
        }
    };
    let home = dirs::home_dir().context("no home dir")?;
    let text = match dirs::config_dir()
        .map(|c| c.join("user-dirs.dirs"))
        .map(fs::read_to_string)
    {
        Some(Ok(t)) => Some(t),
        // No file, or unreadable: the default folder names apply; a folder that then differs from the one
        // pinned at install is refused with a message below.
        _ => None,
    };
    let mut out = Vec::new();
    for d in wanted {
        let Some(pinned) = pin.get(&d.name) else {
            continue;
        };
        let now = panpak_core::resolve_xdg_dir(&d.name, &home, text.as_deref());
        if now.as_deref().ok() != Some(pinned.as_str()) {
            eprintln!("panpak: WARNING: the {} folder changed since install (was ~/{pinned}); not granted, reinstall to accept the new one", d.name);
            continue;
        }
        if let Err(e) = panpak_core::no_links(&home, pinned) {
            eprintln!(
                "panpak: WARNING: the {} folder is not granted: {}",
                d.name,
                panpak_core::err_text(&e)
            );
            continue;
        }
        let full = home.join(pinned);
        match fs::symlink_metadata(&full) {
            Ok(m) if m.is_dir() => {}
            _ => {
                eprintln!(
                    "panpak: WARNING: ~/{pinned} ({}) is not a folder; not granted",
                    d.name
                );
                continue;
            }
        }
        if d.access == "rw" {
            access.rw.push(full);
        } else {
            access.ro.push(full);
        }
        out.push((d.name.clone(), pinned.clone()));
    }
    Ok(out)
}

/// Write `$XDG_CONFIG_HOME/user-dirs.dirs` in the private folder: granted folders with their path,
/// every other one at `$HOME/`. A file without the marker is the user's and stays.
fn write_user_dirs(dirs: &panpak_core::AppDirs, granted: &[(String, String)]) -> Result<()> {
    let want = panpak_core::generated_user_dirs(granted)?;
    panpak_core::safefs::write_generated(
        &dirs.config,
        &["user-dirs.dirs"],
        panpak_core::USER_DIRS_MARKER,
        &want,
        0o644,
    )
    .with_context(|| format!("write {}", dirs.config.join("user-dirs.dirs").display()))?;
    Ok(())
}

/// Write `$XDG_CONFIG_HOME/fontconfig/fonts.conf` in the private folder, so fontconfig finds the
/// user's own configuration and font folders. A file without the marker is the user's and stays.
fn write_fonts_conf(dirs: &panpak_core::AppDirs) -> Result<()> {
    let (Some(config), Some(data), Some(home)) =
        (dirs::config_dir(), dirs::data_dir(), dirs::home_dir())
    else {
        return Ok(());
    };
    write_fonts_conf_with(dirs, &config, &data, &home)
}

fn write_fonts_conf_with(
    dirs: &panpak_core::AppDirs,
    config: &Path,
    data: &Path,
    home: &Path,
) -> Result<()> {
    let want = panpak_core::fonts_conf(config, data, home);
    panpak_core::safefs::write_generated(
        &dirs.config,
        &["fontconfig", "fonts.conf"],
        panpak_core::FONTS_CONF_MARKER,
        &want,
        0o644,
    )
    .with_context(|| {
        format!(
            "write {}",
            dirs.config.join("fontconfig/fonts.conf").display()
        )
    })?;
    Ok(())
}

fn apply_landlock(
    tree: &Path,
    access: &Access,
    man: &panpak_core::Manifest,
    allow_unfiltered: bool,
    open: Option<(&Path, OpenGrant)>,
) -> Result<landlock::RestrictionStatus> {
    let abi = panpak_core::detect_abi().context("Landlock unsupported by kernel")?;
    // /dev single nodes first; if the kernel refuses them (build or
    // restrict), explicit fallback to whole /dev. Never a silent denial.
    let rs = match build_ruleset(tree, access, man, abi, true, allow_unfiltered, open) {
        Ok(rs) => rs,
        Err(e) => {
            eprintln!(
                "panpak: cannot build per-node /dev rules on this kernel ({}), using whole /dev",
                panpak_core::err_text(&e)
            );
            build_ruleset(tree, access, man, abi, false, allow_unfiltered, open)?
        }
    };
    let res = rs.restrict_self();
    let st = match res {
        Ok(st) => st,
        Err(e) => {
            eprintln!("panpak: kernel rejected per-node /dev rules ({e}), using whole /dev (DAC still applies)");
            build_ruleset(tree, access, man, abi, false, allow_unfiltered, open)?
                .restrict_self()
                .map_err(|_| anyhow::anyhow!("cannot enforce sandbox on this kernel: cannot run safely, upgrade the kernel (>= 5.13)"))?
        }
    };
    ensure_code!(
        st.ruleset == landlock::RulesetStatus::FullyEnforced,
        ErrorCode::E3000,
        "partial Landlock ({:?}): required rights exceed ABI, refused",
        st.ruleset
    );
    Ok(st)
}

/// The capture devices of the category `camera`, each with `rights` (read, write and the device ioctl right; §3.1.5). A node that is gone since it was
/// asked is skipped, as the other nodes of `/dev` are.
fn add_camera_rules(
    mut rs: landlock::RulesetCreated,
    cameras: &[PathBuf],
    rights: landlock::BitFlags<landlock::AccessFs>,
) -> Result<landlock::RulesetCreated> {
    use landlock::{PathBeneath, RulesetCreatedAttr};
    for node in cameras {
        if let Some(fd) = rule_fd(node) {
            rs = rs.add_rule(PathBeneath::new(fd, rights))?;
        }
    }
    Ok(rs)
}

/// The descriptor for a Landlock rule on the socket at `path`: the socket itself (`O_NOFOLLOW`), or `None` with a line when it is a folder, a link
/// or a file, and without one when it is not there.
fn socket_rule_fd(path: &Path) -> Option<std::os::fd::OwnedFd> {
    match panpak_core::open_socket_o_path(path) {
        Ok(fd) => Some(fd),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            eprintln!(
                "panpak: {} is not a socket (a folder, a link or a file), rule omitted (access remains denied)",
                path.display()
            );
            None
        }
        Err(e) => {
            eprintln!(
                "panpak: WARNING: socket {}: rule omitted ({e}); access remains denied",
                path.display()
            );
            None
        }
    }
}

/// The descriptor for the Landlock rule on the folder of the sound server of Panpak in the view: the folder itself, never through a link.
fn sound_dir_rule_fd(path: &Path) -> Option<std::os::fd::OwnedFd> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path);
    match f {
        Ok(f) => Some(f.into()),
        Err(e) => {
            eprintln!(
                "panpak: WARNING: sound folder {}: rule omitted ({e}); the app has no sound",
                path.display()
            );
            None
        }
    }
}

/// What the start of an app with `audio` in the view gets for sound.
#[derive(Debug, PartialEq, Eq)]
enum SoundPlace {
    /// The folder of the socket of the server of Panpak on the host. Its socket may come later: a server that is not ready yet.
    Ours(PathBuf),
    /// The socket of the session: this system has no server of Panpak (PulseAudio, no user systemd, no `pw-config` or `pipewire`), as doctor
    /// says.
    Session,
    /// No sound at all: the server was expected and its folder could not be made.
    Off,
}

/// The sound server of Panpak for a start in `space` (`name` for the notification) in the view, started if it was not running
/// (PANPAK-FORMAT.md §9.2). A server that is expected and not ready never gives the socket of the session: the app gets the folder, where the
/// socket comes when the server answers. The app is added to the apps that the process that waits tells; the start that did the wait starts
/// that process, which keeps trying until `soundserver::LATE_WAIT` has passed since its start and since the last app
/// that came, then tells them.
fn sound_server(rt: &Path, space: &Space, name: &str) -> SoundPlace {
    use panpak_core::soundserver as ss;
    let note = ss::late_note(rt, space);
    let (place, late) = sound_place(ss::ensure_server(rt, ss::find_server_checked), || {
        ss::make_dirs(rt)
    });
    match (&place, late) {
        (SoundPlace::Ours(_), Some((why, waited))) => {
            eprintln!("panpak: Panpak's sound server is not ready ({why}); the app will get sound when the server starts");
            if let Err(e) = ss::add_late_app(rt, space.name(), name) {
                eprintln!("panpak: cannot add the app to the notification list: {e}");
            }
            if waited {
                spawn_sound_wait(rt);
            }
        }
        (SoundPlace::Off, Some((why, _))) => {
            eprintln!("panpak: Panpak's sound server is not ready and its folder cannot be created ({why}): the app has no sound");
            sound_late(&note, &why, name);
        }
        _ => {
            let _ = fs::remove_file(&note);
        }
    }
    place
}

/// The place for sound from what `soundserver::ensure_server` gave, and, when the server is expected and not ready, the reason and whether
/// this start did the wait (then it starts the process that waits after it). Only the system as it is gives the socket of the session; a
/// server that is not ready gives its folder (made by `dirs`), or no sound at all.
fn sound_place(
    got: std::result::Result<
        panpak_core::soundserver::SoundPaths,
        panpak_core::soundserver::NotUsed,
    >,
    dirs: impl FnOnce() -> std::result::Result<panpak_core::soundserver::SoundPaths, String>,
) -> (SoundPlace, Option<(String, bool)>) {
    use panpak_core::soundserver::NotUsed;
    let (why, waited) = match got {
        Ok(p) => return (SoundPlace::Ours(p.socket_dir), None),
        Err(NotUsed::Failed(why)) => (why, true),
        Err(NotUsed::Waiting) => (NotUsed::Waiting.text(), false),
        Err(
            NotUsed::NotPipewire | NotUsed::NoSystemd | NotUsed::NoPwConfig | NotUsed::NoPipewire,
        ) => return (SoundPlace::Session, None),
    };
    match dirs() {
        Ok(p) => (SoundPlace::Ours(p.socket_dir), Some((why, waited))),
        Err(e) => (SoundPlace::Off, Some((format!("{why}; {e}"), waited))),
    }
}

/// Sets the sound of `access` from `place`: with the server of Panpak, or with no sound, the socket of the session is not in the view.
fn set_sound(access: &mut Access, rt: &Path, place: SoundPlace) {
    match place {
        SoundPlace::Ours(d) => access.sound_dir = Some(d),
        SoundPlace::Off => access.sound_off = true,
        SoundPlace::Session => {}
    }
    if no_session_sound(access) {
        let session = rt.join(panpak_core::PULSE_SOCKET);
        access.sockets.retain(|s| *s != session);
    }
}

/// The socket of the session is kept out of the view: the app has the server of Panpak, or no sound.
fn no_session_sound(access: &Access) -> bool {
    access.sound_dir.is_some() || access.sound_off
}

/// The first argument of the process that waits for a sound server that was not ready at a start (`sound_wait_main`).
const SOUND_WAIT_FLAG: &str = "--panpak-sound-wait";

/// Starts the process that keeps trying to have the sound server of Panpak, in a session of its own: the start does not wait for it.
fn spawn_sound_wait(rt: &Path) {
    use std::os::unix::process::CommandExt as _;
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    let mut c = Command::new(me);
    c.arg(SOUND_WAIT_FLAG)
        .arg(rt)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no memory of this process.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    // The child forks at once and its first process ends: nothing is left for this process to wait for later.
    match c.spawn() {
        Ok(mut child) => {
            let _ = child.wait();
        }
        Err(e) => eprintln!("panpak: could not start waiting for the sound server: {e}"),
    }
}

/// The note for doctor and the notification: the app has no sound because the server of Panpak did not start.
fn sound_late(note: &Path, why: &str, name: &str) {
    tell_no_sound(note, why, name, panpak_core::messages::SOUND_LATE_BODY);
}

/// Starts the filter of this copy in front of the sound server. When it does not start, or ends before the app, the person is told and the app has no sound: it never sees
/// the socket of the server or of the session.
fn start_sound_filter(ctx: &ViewStart, f: &mut soundfilter::SoundFilter) {
    let Some((server, rt)) = ctx.access.sound_dir.as_ref().zip(ctx.runtime_dir) else {
        return;
    };
    let app = &ctx.man.app;
    let note = panpak_core::soundserver::late_note(rt, ctx.space);
    let name = app.name.clone();
    let tell = move |why: &str| {
        eprintln!("panpak: the sound filter of the app is not there ({why}): the app has no sound");
        tell_no_sound(&note, why, &name, panpak_core::messages::SOUND_FILTER_BODY);
    };
    let gone = tell.clone();
    if let Err(e) = f.start(server.join("native"), move || gone("it ended")) {
        tell(&panpak_core::err_text(&e));
    }
}

/// The note for doctor and a notification: the app has no sound.
fn tell_no_sound(note: &Path, why: &str, name: &str, body: &'static str) {
    use panpak_core::{i18n, messages};
    if let Err(e) = dbus_layer::write_note(note, why) {
        eprintln!("panpak: the note for doctor was not written: {e}");
    }
    let vals = [(
        "name",
        name.chars().filter(|c| !c.is_control()).collect::<String>(),
    )];
    panpak_core::chooserhost::notify(
        &i18n::fill(&i18n::tr(messages::SOUND_LATE_TITLE), &vals),
        &i18n::fill(&i18n::tr(body), &vals),
    );
}

/// `panpak-stub --panpak-sound-wait <runtime dir>`: tries to have the sound server of Panpak until it answers or `soundserver::LATE_WAIT` has
/// passed since its start and since the last app that came late, then tells the apps that started meanwhile (`soundserver::take_late_apps`): a note for doctor and a notification for each. One such
/// process a session (`soundserver::WAITING_LOCK`); a second one leaves at once.
fn sound_wait_main(args: &[String]) -> Result<()> {
    use panpak_core::soundserver as ss;
    let Some(rt) = args.first() else {
        return Err(coded(
            ErrorCode::E5002,
            "usage: panpak-stub --panpak-sound-wait <runtime dir>",
        ));
    };
    // SAFETY: this process has one thread here (the mode is chosen before anything else starts).
    match unsafe { libc::fork() } {
        -1 => return Ok(()),
        0 => {}
        _ => std::process::exit(0),
    }
    close_inherited_fds();
    let rt = Path::new(rt);
    let state = ss::sound_paths(rt).state_dir;
    // A start checks this lock by taking it for a moment: try a few times before leaving to the process that holds it.
    let mut waiting = None;
    for _ in 0..20 {
        match ss::hold(&state, ss::WAITING_LOCK) {
            Ok(Some(l)) => {
                waiting = Some(l);
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return Ok(()),
        }
    }
    let Some(_waiting) = waiting else {
        return Ok(());
    };
    let until = std::time::Instant::now() + ss::LATE_WAIT;
    let mut why = String::from("it did not answer");
    loop {
        // The list and the notes go when the server answers (`soundserver::ensure_server_for_waiter`).
        match ss::ensure_server_for_waiter(rt, ss::find_server_checked) {
            Ok(_) => return Ok(()),
            Err(ss::NotUsed::Failed(w)) => why = w,
            // A start holds the lock and is starting it: try again after it.
            Err(ss::NotUsed::Waiting) => {}
            // The sound of the session changed meanwhile (pipewire-pulse restarting, for example): try again until the end.
            Err(other) => why = other.text(),
        }
        // An app that came late gets its own minute: the end moves while apps keep coming.
        if std::time::Instant::now() >= until && !ss::late_app_added_within(rt, ss::LATE_WAIT) {
            for (id, name) in ss::take_late_apps(rt) {
                if let Some(space) = Space::parse(&id) {
                    sound_late(&ss::late_note(rt, &space), &why, &name);
                }
            }
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Closes every descriptor above the standard three that the process that waits got from the stub that started it: it lives up to a minute,
/// and holds nothing of the app.
fn close_inherited_fds() {
    let Ok(dir) = fs::read_dir("/proc/self/fd") else {
        return;
    };
    let fds: Vec<i32> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect();
    for fd in fds {
        // SAFETY: closing a descriptor number; the one of the folder listing is already closed, a second close fails harmlessly.
        unsafe { libc::close(fd) };
    }
}

/// Build the ruleset. With `fine_dev` try per-single-node rules
/// on /dev (null, zero, full, urandom, random, tty) + dri/shm dirs;
/// otherwise whole /dev in RW (privileged nodes DAC-protected).
/// The descriptor for a Landlock rule on `path` (`O_PATH`, see `panpak_core::open_o_path`). A path that is
/// not there gives `None` without a message: there is nothing to allow and access stays denied. Any other
/// failure (permission, wrong type) is reported, because the rule is left out.
fn rule_fd(path: &Path) -> Option<std::os::fd::OwnedFd> {
    match panpak_core::open_o_path(path) {
        Ok(fd) => Some(fd),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            eprintln!(
                "panpak: WARNING: Landlock rule for {} left out ({e}); access stays denied",
                path.display()
            );
            None
        }
    }
}

/// The Landlock rights on `/proc`: reading, as for every app. An app with its own sandbox writes the maps of its user namespaces and `oom_score_adj` of
/// its children (PANPAK-FORMAT.md §9.10), so in the view, and only there, its profile adds the right to write and truncate files, never to make them.
/// `/proc/sys` stays read-only by mount.
fn proc_rights(
    abi: landlock::ABI,
    in_view: bool,
    man: &panpak_core::Manifest,
) -> landlock::BitFlags<landlock::AccessFs> {
    use landlock::{Access, AccessFs};
    let mut rights = AccessFs::from_read(abi);
    if in_view && panpak_core::inner_sandbox::of(man).is_some_and(|p| p.proc_write) {
        rights |= AccessFs::from_all(abi) & (AccessFs::WriteFile | AccessFs::Truncate);
    }
    rights
}

/// Network (V4+), scope (V6+), Unix sockets (V9): only if the ABI offers them,
/// otherwise error only if the manifest really requires them.
fn build_ruleset(
    tree: &Path,
    access: &Access,
    man: &panpak_core::Manifest,
    abi: landlock::ABI,
    fine_dev: bool,
    allow_unfiltered: bool,
    open: Option<(&Path, OpenGrant)>,
) -> Result<landlock::RulesetCreated> {
    use landlock::{
        Access, AccessFs, AccessNet, NetPort, PathBeneath, Ruleset, RulesetAttr,
        RulesetCreatedAttr, Scope,
    };
    let new_abi = abi >= landlock::ABI::V4;
    let new_scope = abi >= landlock::ABI::V6;
    let new_unix = abi >= landlock::ABI::V9;
    let x11 = man.permissions.as_ref().is_some_and(|p| p.has_x11());
    // A file that the app wrote is not started directly (W^X on `execve`): the rights of every writable place lack Execute, unless the package asks
    // for `exec_written`. The tree, `/usr` and the other read-only places keep theirs. `mmap` with PROT_EXEC is not a right of
    // Landlock and stays possible (PANPAK-FORMAT.md 3.1.8).
    let exec_written = man
        .permissions
        .as_ref()
        .and_then(|p| p.exec_written)
        .unwrap_or(false);
    let no_exec = |a: landlock::BitFlags<AccessFs>| {
        if exec_written {
            a
        } else {
            a & !AccessFs::Execute
        }
    };
    // TCP network: Enforce / UnfilteredWarn / Refuse (never silent fallback).
    // `network = true` with ports that cannot be filtered is always an error, even with the flag.
    // `network = true` without ports is not filtered and needs no kernel support.
    let net_wanted = man
        .permissions
        .as_ref()
        .and_then(|p| p.network)
        .unwrap_or(false);
    let allow_tcp = man
        .permissions
        .as_ref()
        .and_then(|p| p.network_allow_tcp.clone())
        .unwrap_or_default();
    let bind_tcp = man
        .permissions
        .as_ref()
        .and_then(|p| p.network_bind_tcp.clone())
        .unwrap_or_default();
    let any_net = net_wanted || !allow_tcp.is_empty() || !bind_tcp.is_empty();
    let handle_net = if loopback_only_view(access.in_view, any_net)
        || network_unlimited(net_wanted, &allow_tcp, &bind_tcp)
    {
        false
    } else {
        match decide_net(new_abi, any_net, allow_unfiltered) {
            NetDecision::Enforce => true,
            NetDecision::UnfilteredWarn => {
                eprintln!("WARNING panpak: network CANNOT be filtered on this kernel ({abi:?} < V4); explicit execution with --network-unfiltered");
                false
            }
            NetDecision::Refuse(msg) => {
                bail_code!(ErrorCode::E3000, "{msg} (detected ABI: {abi:?})")
            }
        }
    };
    let socks = man
        .permissions
        .as_ref()
        .and_then(|p| p.sockets_allow.clone())
        .unwrap_or_default();
    if !socks.is_empty() {
        // Without V9 the isolated view is what lets the listed sockets (and only them) through.
        ensure_code!(
            new_unix || access.in_view,
            ErrorCode::E3000,
            "sockets_allow requires Landlock ABI >= V9 or the isolated view (bubblewrap), this kernel has {abi:?}"
        );
    }
    let mut b = Ruleset::default().handle_access(AccessFs::from_all(abi))?;
    if handle_net {
        b = b.handle_access(AccessNet::from_all(abi))?;
    }
    // An X11 app keeps the scope when the system's libxcb reaches the display by its path, or when there is no display (`x11_path`, PANPAK-FORMAT.md §9).
    let x11_scope_off = x11 && access.x11_path.is_none();
    if new_scope {
        let scopes = if x11_scope_off {
            Scope::from_all(abi) & !Scope::AbstractUnixSocket
        } else {
            Scope::from_all(abi)
        };
        b = b.scope(scopes)?;
    }
    let mut rs = b.create()?;
    if x11 {
        eprintln!(
            "panpak: WARNING X11: this app can see and control other X11 apps and read what you copy in any app"
        );
        if let Some(fd) = rule_fd(Path::new("/tmp/.X11-unix")) {
            let mut access = AccessFs::from_read(abi);
            if new_unix {
                access |= AccessFs::ResolveUnix;
            }
            rs = rs.add_rule(PathBeneath::new(fd, access))?;
        }
    }
    for p in ["/usr", "/lib", "/lib64", "/etc", "/proc", "/sys", "/run"] {
        if let Some(fd) = rule_fd(Path::new(p)) {
            let rights = if p == "/proc" {
                proc_rights(abi, access.in_view, man)
            } else {
                AccessFs::from_read(abi)
            };
            rs = rs.add_rule(PathBeneath::new(fd, rights))?;
        }
    }
    // Rights on /dev: every right but `Refer`, and the device ioctl right (Landlock V5) only where it is named.
    // Without the ioctl right on a device node, an ioctl on a file opened after the sandbox is refused with EACCES;
    // a descriptor that the app inherited (its terminal) is not affected.
    let dev_ioctl = if abi >= landlock::ABI::V5 {
        AccessFs::IoctlDev.into()
    } else {
        landlock::BitFlags::<AccessFs>::empty()
    };
    let dev_rw = no_exec(AccessFs::from_all(abi) & !AccessFs::Refer & !AccessFs::IoctlDev);
    if fine_dev {
        // Minimum legitimate rights for files (no Make*/Remove* from directories).
        // Missing or unopenable nodes (e.g. /dev/tty with no controlling
        // terminal, /dev/dri with no GPU) are skipped: the self-test on
        // /dev/null in sandbox() acts as the safety net.
        for (node, write) in [
            ("/dev/null", true),
            ("/dev/zero", true),
            ("/dev/full", true),
            ("/dev/urandom", false),
            ("/dev/random", false),
            ("/dev/tty", true),
        ] {
            if let Some(fd) = rule_fd(Path::new(node)) {
                let mut access = if write {
                    AccessFs::ReadFile | AccessFs::WriteFile
                } else {
                    AccessFs::ReadFile.into()
                };
                // The terminal of the session keeps its ioctls (termios, window size): programs that open
                // /dev/tty need them. TIOCSTI and TIOCLINUX, which inject input, are refused by seccomp.
                if node == "/dev/tty" {
                    access |= dev_ioctl;
                }
                rs = rs.add_rule(PathBeneath::new(fd, access))?;
            }
        }
        // A pty: the view has a devpts of its own (see `view_args`), so these are the app's own terminals and nobody else's.
        // The master side (`ptmx`) and the slave nodes need read, write and the terminal ioctls (window size, session, job control);
        // TIOCSTI and TIOCLINUX stay refused by seccomp.
        for node in ["/dev/ptmx", "/dev/pts"] {
            if let Some(fd) = rule_fd(Path::new(node)) {
                rs = rs.add_rule(PathBeneath::new(
                    fd,
                    AccessFs::ReadFile | AccessFs::WriteFile | dev_ioctl,
                ))?;
            }
        }
        // The GPU needs its ioctls (DRM); /dev/shm holds plain files, to which the ioctl right does not apply.
        if let Some(fd) = rule_fd(Path::new("/dev/dri")) {
            rs = rs.add_rule(PathBeneath::new(fd, dev_rw | dev_ioctl))?;
        }
        if let Some(fd) = rule_fd(Path::new("/dev/shm")) {
            rs = rs.add_rule(PathBeneath::new(fd, dev_rw))?;
        }
        rs = add_camera_rules(
            rs,
            &access.cameras,
            AccessFs::ReadFile | AccessFs::WriteFile | dev_ioctl,
        )?;
        // Programs find the cameras by listing `/dev` (Chromium looks for `video*` there; opening by name works without it). Only in the view, whose
        // `/dev` is its own minimal one: the listing of the host's `/dev` would name every device of the machine.
        if access.in_view && !access.cameras.is_empty() {
            if let Some(fd) = rule_fd(Path::new("/dev")) {
                rs = rs.add_rule(PathBeneath::new(fd, AccessFs::ReadDir))?;
            }
        }
    } else if let Some(fd) = rule_fd(Path::new("/dev")) {
        // Whole /dev (the kernel refused the single nodes): no device ioctls, except the ptys, the GPU and the cameras below.
        rs = rs.add_rule(PathBeneath::new(fd, dev_rw))?;
        for node in ["/dev/ptmx", "/dev/pts"] {
            if let Some(fd) = rule_fd(Path::new(node)) {
                rs = rs.add_rule(PathBeneath::new(fd, dev_rw | dev_ioctl))?;
            }
        }
        if let Some(fd) = rule_fd(Path::new("/dev/dri")) {
            rs = rs.add_rule(PathBeneath::new(fd, dev_rw | dev_ioctl))?;
        }
        rs = add_camera_rules(rs, &access.cameras, dev_rw | dev_ioctl)?;
    }
    // Tree: read + execute, NEVER write (blobs are shared
    // across trees and apps: a write would alter them everywhere).
    let rx = AccessFs::from_read(abi) | AccessFs::Execute;
    rs = rs.add_rule(PathBeneath::new(
        panpak_core::open_o_path(tree).with_context(|| format!("open {}", tree.display()))?,
        rx,
    ))?;
    // Writable dirs (app roots, rw home paths, tmp, dev): every right except Refer (link and rename between
    // directories, ABI V2). Refer on a writable dir would let the app hard-link a tree file into it (the tree has no
    // Refer, but Landlock only asks for the destination to hold the rights of the source), and a write through that
    // link would change the shared blob. Without Refer, a rename inside one directory still works (atomic save).
    // In the isolated view the tree and the system are read-only mounts of their own, and the kernel refuses a link
    // or a move across mounts (EXDEV, tests/app_dirs.py), so there Refer is granted: a program that creates a file in
    // a private folder and renames it into place, as Qt does for its local sockets, then works.
    let rw = no_exec(if access.in_view {
        AccessFs::from_all(abi)
    } else {
        AccessFs::from_all(abi) & !AccessFs::Refer
    });
    for dir in &access.rw {
        rs = rs.add_rule(PathBeneath::new(
            panpak_core::open_o_path(dir).with_context(|| format!("open {}", dir.display()))?,
            rw,
        ))?;
    }
    // What stays executable inside a writable folder: it is a read-only mount of the stub, not something the app wrote.
    for p in &access.exec {
        if let Some(fd) = rule_fd(p) {
            rs = rs.add_rule(PathBeneath::new(fd, AccessFs::from_read(abi)))?;
        }
    }
    // The home folder can be listed inside the view, so that the granted user folders show up in it.
    if let (true, Some(home)) = (access.in_view, &access.home_list) {
        rs = rs.add_rule(PathBeneath::new(
            panpak_core::open_o_path(home).with_context(|| format!("open {}", home.display()))?,
            AccessFs::ReadDir,
        ))?;
    }
    // Read only: theme, fonts and icons of the user, ro home paths. A missing or
    // unreadable entry is skipped. Files get file rights only (the kernel refuses
    // directory rights on a file); nothing here can be executed.
    for path in &access.ro {
        if let Some(fd) = rule_fd(Path::new(path)) {
            let rights = if path.is_dir() {
                AccessFs::ReadFile | AccessFs::ReadDir
            } else {
                AccessFs::ReadFile.into()
            };
            rs = rs.add_rule(PathBeneath::new(fd, rights))?;
        }
    }
    // Shared /tmp (RW): nearly all apps require it; denying it by
    // default would break even trivial scripts. Future: [permissions]tmp.
    if let Some(fd) = rule_fd(Path::new("/tmp")) {
        rs = rs.add_rule(PathBeneath::new(fd, rw))?;
    }
    // Explicitly opened file (`panpak open` / double click): ONLY that path,
    // read by default, write only with explicit declaration.
    // The caller passes the already canonicalized path.
    if let Some((path, grant)) = open {
        let fd = panpak_core::open_o_path(path)
            .with_context(|| format!("open: cannot open file: {}", path.display()))?;
        let access = if grant.write || grant.rename {
            if grant.rename {
                eprintln!("panpak: WARNING: WRITE access to {} + write, create, rename and remove anywhere below {} (neighbors cannot be read or listed, but can be overwritten/deleted)", path.display(), path.parent().map(|p| p.display().to_string()).unwrap_or_default());
            } else {
                eprintln!(
                    "panpak: the app can read and save {} (only this file)",
                    path.display()
                );
            }
            // Truncate is part of writing (open O_TRUNC / fs::write).
            AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::Truncate
        } else {
            eprintln!(
                "panpak: the app can read {} (only this file).",
                path.display()
            );
            AccessFs::ReadFile.into()
        };
        rs = rs.add_rule(PathBeneath::new(fd, access))?;
        // Atomic save (temp+rename, e.g. gedit): the parent folder
        // grants ONLY execute (traversal), creation, removal:
        // NO read/list. Without it, temps would not be writable and
        // rename would fail (fail-closed); with it, neighbors stay unreadable
        // but overwritable/deletable (documented exposure).
        if grant.rename {
            if let Some(parent) = path.parent() {
                let fd = panpak_core::open_o_path(parent).with_context(|| {
                    format!("open: cannot open directory: {}", parent.display())
                })?;
                rs = rs.add_rule(PathBeneath::new(
                    fd,
                    no_exec(
                        AccessFs::Execute
                            | AccessFs::MakeReg
                            | AccessFs::RemoveFile
                            | AccessFs::WriteFile
                            | AccessFs::Truncate,
                    ),
                ))?;
            }
        }
    }
    // Network: port allowlist (deny-all if network=false and the ABI allows it).
    // `network = true` without ports is not filtered at all (`network_unlimited`).
    if handle_net {
        for port in &allow_tcp {
            rs = rs.add_rule(NetPort::new(*port, AccessNet::ConnectTcp))?;
        }
        for port in &bind_tcp {
            rs = rs.add_rule(NetPort::new(*port, AccessNet::BindTcp))?;
        }
    }
    // Path Unix sockets (V9+): the sockets every app may reach, then the allowlist from the
    // manifest; under appdata/tmp they already pass via ResolveUnix.
    if new_unix {
        for path in &access.sockets {
            // In the view each is the socket itself, not followed if it is a link and left out if it is not a socket (PANPAK-FORMAT.md §9.2):
            // a folder or a link put at its place would have the rule cover what is below it.
            let fd = if access.in_view {
                socket_rule_fd(path)
            } else {
                rule_fd(path)
            };
            if let Some(fd) = fd {
                let rights = AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::ResolveUnix;
                rs = rs.add_rule(PathBeneath::new(fd, rights))?;
            }
        }
        // The folder of the sound server of Panpak, read-only in the view: connecting to the sockets below it, so that the socket of a server that
        // restarted is reached too. The app cannot make a socket there (the mount is read-only) and the folder holds nothing else.
        if let Some(d) = access.sound_dir.as_deref().filter(|_| access.in_view) {
            if let Some(fd) = sound_dir_rule_fd(d) {
                rs = rs.add_rule(PathBeneath::new(fd, AccessFs::ResolveUnix))?;
            }
        }
    }
    // In the view the job carries them, at their places in the view (`access.sockets` above): only a start without the view finds them by name.
    for s in socks.iter().filter(|_| new_unix && !access.in_view) {
        let path = panpak_core::expand_socket_path(s)?;
        // The socket itself: a folder would cover every socket under it, a link anything (PANPAK-FORMAT.md §9.2).
        match panpak_core::open_socket_o_path(&path) {
            Ok(fd) => {
                let access = AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::ResolveUnix;
                rs = rs.add_rule(PathBeneath::new(fd, access))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("panpak: socket {s} absent, rule omitted (access remains denied)")
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                eprintln!("panpak: {s} is not a socket (a folder, a link or a file), rule omitted (access remains denied)")
            }
            Err(e) => {
                eprintln!("panpak: WARNING: socket {s}: rule omitted ({e}); access remains denied")
            }
        }
    }
    Ok(rs)
}

/// The `x11_path` of an X11 app (`Access::x11_path`), from the `DISPLAY` of the session (PANPAK-FORMAT.md §9), and the line that says why the scope
/// of abstract sockets is off, if it is. The sign is the system's and that of every copy of libxcb in the tree (`app_sign`).
fn x11_path_display(tree: &Path, entries: &[Entry]) -> Option<String> {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let (path, why) = x11_display_choice(&display, || {
        app_sign(
            panpak_core::xcbpath::of_system(&panpak_core::abi::host_libs()),
            tree,
            entries,
        )
    });
    if let Some(why) = why {
        eprintln!("panpak: abstract sockets are not isolated for this X11 app: {why}");
    }
    path
}

/// The sign for the app (`xcbpath::for_app`): the copies of libxcb in the tree are read through `treefs` only when the system's library has the sign,
/// one at a time, at most `MAX_APP_COPIES`; a copy that is a link out of the tree, a folder or a file that cannot be opened is unreadable.
fn app_sign(
    system: panpak_core::xcbpath::Sign,
    tree: &Path,
    entries: &[Entry],
) -> panpak_core::xcbpath::Sign {
    use panpak_core::xcbpath::{self, Sign};
    let copies = xcbpath::app_copies(entries);
    let t = (system.reads_path() && !copies.is_empty())
        .then(|| panpak_core::treefs::Tree::open(tree).ok())
        .flatten();
    xcbpath::for_app(system, &copies, |c| {
        t.as_ref()
            .and_then(|t| t.open_file(Path::new(c)).ok())
            .map_or(Sign::Unreadable, xcbpath::sign_of_reader)
    })
}

/// No `DISPLAY`: no display to reach, the scope stays on and the library is not read. Else the path form when the system's libxcb reads it and
/// `DISPLAY` is a local display; otherwise `None` and why.
fn x11_display_choice(
    display: &str,
    sign: impl FnOnce() -> panpak_core::xcbpath::Sign,
) -> (Option<String>, Option<String>) {
    if display.is_empty() {
        return (Some(String::new()), None);
    }
    let sign = sign();
    if !sign.reads_path() {
        return (None, Some(sign.why_not().to_string()));
    }
    match panpak_core::xcbpath::path_display(display) {
        Some(p) => (Some(p), None),
        None => (
            None,
            Some(format!(
                "DISPLAY is not a local display ({})",
                display.escape_debug()
            )),
        ),
    }
}

/// Landlock from the manifest permissions (spec §3.1, policy in PANPAK-FORMAT.md §9):
/// - app tree: read + execute, never write;
/// - the private app folders (`panpak_core::AppDirs`), the `rw` home paths and /tmp: read+write;
/// - theme, font and icon files of the user and the `ro` home paths: read only;
/// - /usr /lib /etc /proc /sys /run: read-only (host runtime);
/// - /dev: only null/zero/full/urandom/random/tty nodes + dri/shm dirs
///   (explicit fallback to whole /dev if the kernel refuses per-file rules);
/// - network: denied by default (V4+), allowlist from the manifest; `network = true` without ports is not filtered;
///   on kernels without V4, explicit --network-unfiltered is required (warning at every start), and listed ports are refused.
fn sandbox(
    tree: &Path,
    man: &panpak_core::Manifest,
    access: &Access,
    allow_unfiltered: bool,
    open: Option<(&Path, OpenGrant)>,
) -> Result<()> {
    let st = apply_landlock(tree, access, man, allow_unfiltered, open)?;
    // No silent fallback: if not applied, explicit consent is required.
    ensure_code!(
        st.ruleset != landlock::RulesetStatus::NotEnforced,
        ErrorCode::E3001,
        "Landlock unavailable: use `panpak doctor`"
    );
    // Fail-closed self-test: /dev/null openable, tree writes denied.
    // If the rules had no real effect, fail hard here.
    ensure!(
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")
            .is_ok(),
        "sandbox self-test: cannot open /dev/null"
    );
    // An unnamed temporary file in the tree: if the rules let it be made, nothing stays on disk.
    ensure!(
        fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .open(tree)
            .is_err(),
        "sandbox self-test: tree writes allowed"
    );
    Ok(())
}

/// How long the start waits for `gsettings` in total.
const GSETTINGS_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(200);

/// `gsettings` of the system (`hostprog`, THREAT-MODEL.md §2.7), never `PATH`: the stub runs it outside the sandbox, so a program placed in a
/// folder the user's `PATH` lists must not be picked.
fn find_gsettings() -> Option<PathBuf> {
    panpak_core::hostprog::find("gsettings")
}

/// Variables that point an app at the user's agents; removed from every app's environment.
const AGENT_VARS: &[&str] = &["SSH_AUTH_SOCK", "GPG_AGENT_INFO", "SSH_AGENT_PID"];

/// Value that D-Bus libraries (libdbus, GDBus, sd-bus) read as "no bus": an unknown transport.
const NO_BUS_ADDRESS: &str = "disabled:";

/// Hide the local sockets the environment points to. `allows_session` and `allows_system` are true when
/// the manifest lists that bus; its address variable is then left alone. This is hygiene, not a barrier: below
/// Landlock V9 the app can still open `$XDG_RUNTIME_DIR/bus` or an agent socket by path.
fn hide_local_sockets(cmd: &mut Command, allows_session: bool, allows_system: bool) {
    for v in AGENT_VARS {
        cmd.env_remove(v);
    }
    if !allows_session {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", NO_BUS_ADDRESS);
    }
    if !allows_system {
        cmd.env("DBUS_SYSTEM_BUS_ADDRESS", NO_BUS_ADDRESS);
    }
}

/// The two `gsettings` queries (`color-scheme` and `gtk-theme` of `org.gnome.desktop.interface`), running as
/// children of this process. They are started early and collected late, so that their 10 ms or so overlap the
/// work of the start. Dropping the value stops what is still running.
struct InterfaceQuery {
    kids: [Option<std::process::Child>; 2],
    deadline: std::time::Instant,
}

impl InterfaceQuery {
    /// Start both queries. The two share `timeout`, counted from now.
    fn start(gsettings: &Path, timeout: std::time::Duration) -> InterfaceQuery {
        use std::process::Stdio;
        let spawn = |key: &str| {
            Command::new(gsettings)
                .args(["get", "org.gnome.desktop.interface", key])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                // Only the dark-theme hint depends on it: a program that cannot start means "no preference".
                .ok()
        };
        InterfaceQuery {
            kids: [spawn("color-scheme"), spawn("gtk-theme")],
            deadline: std::time::Instant::now() + timeout,
        }
    }

    /// Wait for the answers. Returns `(color-scheme, gtk-theme)` without the quotes, or None on any failure.
    fn finish(mut self) -> Option<(String, String)> {
        use std::io::Read as _;
        let mut out: [Option<String>; 2] = [None, None];
        while out.iter().any(Option::is_none) {
            for (i, kid) in self.kids.iter_mut().enumerate() {
                let Some(c) = kid else {
                    // Could not start: nothing to wait for.
                    out[i] = Some(String::new());
                    continue;
                };
                if out[i].is_some() {
                    continue;
                }
                if let Ok(Some(status)) = c.try_wait() {
                    let mut text = String::new();
                    if status.success() {
                        if let Some(mut so) = c.stdout.take() {
                            let _ = so.read_to_string(&mut text);
                        }
                    }
                    out[i] = Some(text);
                }
            }
            if std::time::Instant::now() >= self.deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let unquote = |s: &str| s.trim().trim_matches('\'').to_string();
        let [Some(scheme), Some(theme)] = out else {
            return None;
        };
        Some((unquote(&scheme), unquote(&theme)))
    }
}

impl Drop for InterfaceQuery {
    /// Whatever is still running (after the deadline, or when the start ends in an error) is stopped and reaped.
    fn drop(&mut self) {
        for kid in self.kids.iter_mut().flatten() {
            if kid.try_wait().ok().flatten().is_none() {
                let _ = kid.kill();
                let _ = kid.wait();
            }
        }
    }
}

/// `GTK_THEME` for a dark desktop. GTK3 reads the dark preference from dconf, which the app
/// cannot reach with its private config folder. If the user prefers dark, the stub hands the
/// theme over as `<gtk-theme>:dark` (`Adwaita:dark` when no theme is set). The value is read once
/// at start: the app does not follow later changes. Not asked for an app that carries libadwaita, which would lose its style (`carries_libadwaita`). None when GTK_THEME is already set,
/// `gsettings` is missing, slow or fails, or the scheme is not `prefer-dark`.
fn gtk_dark_theme(query: Option<InterfaceQuery>) -> Option<String> {
    let (scheme, theme) = query?.finish()?;
    if scheme != "prefer-dark" {
        return None;
    }
    // A theme name is a folder name: refuse anything odd rather than pass it on.
    let ok = theme
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b));
    let theme = if theme.is_empty() {
        "Adwaita"
    } else {
        theme.as_str()
    };
    ok.then(|| format!("{theme}:dark"))
}

/// True if the file `rel` of the tree is a regular file that starts with the ELF magic. Decides whether to use the included loader. The file is
/// opened through the tree (`treefs`): a path that leads out of it is an error. The program is started by its path afterwards; the tree is
/// read-only, so the file checked here is the one that runs.
fn is_elf(tree: &Path, rel: &Path, app_id: &str) -> Result<bool> {
    use std::io::Read;
    let mut magic = [0u8; 4];
    let mut f = match panpak_core::treefs::Tree::open(tree)?.open_regular(rel) {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            bail!(
                "{}: a link on the way leads out of the tree of the app, so the program is not started; repair the app with: panpak repair {app_id}",
                rel.display()
            )
        }
        Err(e) => return Err(anyhow::Error::new(e).context(format!("open {}", rel.display()))),
    };
    let n = f.read(&mut magic)?;
    Ok(n == 4 && magic == *b"\x7fELF")
}

/// Places in the home where a file that is written, created or replaced runs a program later (a shell starts, a session logs in, a command is found on the
/// path) or opens a way in. A folder that holds one of them, or lies inside one, does not get the grant of `--write-rename`: a Landlock rule on a folder covers
/// everything below it.
const STARTUP_PLACES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".xprofile",
    ".xinitrc",
    ".xsession",
    ".pam_environment",
    ".config/autostart",
    ".config/systemd",
    ".config/environment.d",
    ".config/fish",
    ".config/plasma-workspace",
    ".config/shell",
    ".config/nushell",
    ".config/xdg-desktop-portal",
    ".local/bin",
    ".local/share/applications",
    ".local/share/systemd",
    ".ssh",
    ".gnupg",
    ".config/git",
    ".gitconfig",
];

/// Why the folder of `file` cannot be opened for writing, if it cannot: it is the home or a folder that holds the home, it holds one of `STARTUP_PLACES`,
/// or it lies inside one. `home` is the canonical home folder.
fn rename_scope_refusal(file: &Path, home: Option<&Path>) -> Option<String> {
    let parent = file.parent()?;
    let hint = "use the default (only the file), or move the file into a folder of its own";
    // The home and the places that start programs first, for the reason that the person knows; then the folders that Panpak keeps for the apps,
    // which do not depend on knowing the home.
    if let Some(home) = home {
        if home.starts_with(parent) {
            return Some(format!("--write-rename would let the app create and replace files anywhere below {}, which holds your home folder; {hint}", parent.display()));
        }
        for place in STARTUP_PLACES {
            let path = home.join(place);
            if path.starts_with(parent) || parent.starts_with(&path) {
                return Some(format!("--write-rename would let the app create and replace files anywhere below {}, which holds or lies in ~/{place} (a program started from there runs later, outside the sandbox); {hint}", parent.display()));
            }
        }
    }
    panpak_core::private_roots()
        .into_iter()
        .find(|r| r.starts_with(parent))
        .map(|r| format!("--write-rename would let the app create and replace files anywhere below {}, which holds the folders that Panpak keeps for the apps ({}); {hint}", parent.display(), r.display()))
}

/// What to say when `--panpak-open-rename` was given and the document portal serves the file instead: the flag is for a start without the
/// portal (the file is then a host path and Landlock opens that one path for reading and writing, and with `--panpak-open-rename` its folder). With the portal the app gets the file as a document, and
/// the portal lets it save by replacing the file (a temporary file and a rename in the document folder), so the folder of the file is never opened.
fn open_flags_note(open: Option<&(PathBuf, OpenGrant)>) -> Option<String> {
    let (path, grant) = open?;
    if grant.rename {
        Some(format!("--write-rename is not used: the document portal gives {} to the app and lets it save by replacing the file; the folder is not opened", path.display()))
    } else {
        None
    }
}

/// Split the stub-consumed flags from the app arguments.
/// `--network-unfiltered`, `--panpak-open <path>`, `--panpak-open-readonly` and
/// `--panpak-open-rename` never reach the application. The file of `--panpak-open` is opened for reading and writing (and never its folder), unless
/// `--panpak-open-readonly` says otherwise: whoever opens a file with an app means to work on it. The path is
/// canonicalized here, so the Landlock rule always covers the real target.
type StubFlags = (bool, Option<(PathBuf, OpenGrant)>, Vec<String>);
fn split_stub_flags(args: Vec<String>) -> Result<StubFlags> {
    let mut allow_unfiltered = false;
    let mut open_path: Option<String> = None;
    let mut open_readonly = false;
    let mut open_rename = false;
    let mut app_args = Vec::with_capacity(args.len());
    let mut it = args.into_iter().peekable();
    // The mark of the menu entry, always the first: `start_outside` reads it.
    it.next_if(|a| a == panpak_core::fullaccess::FROM_DESKTOP);
    while let Some(a) = it.next() {
        if a == "--network-unfiltered" {
            allow_unfiltered = true;
        } else if a == "--panpak-open" {
            open_path = Some(
                it.next()
                    .ok_or_else(|| coded(ErrorCode::E5002, "--panpak-open requires a path"))?,
            );
        } else if a == "--panpak-open-readonly" {
            open_readonly = true;
        } else if a == "--panpak-open-write" {
            bail_code!(ErrorCode::E5001, "--panpak-open-write is no longer needed: a file given with --panpak-open can now be saved. Use --panpak-open-readonly to open it for reading only.");
        } else if a == "--panpak-open-rename" {
            open_rename = true;
        } else {
            app_args.push(a);
        }
    }
    let open_file = match open_path {
        Some(p) => {
            let abs = std::fs::canonicalize(&p)
                .context("check the path")
                .with_context(|| format!("open: cannot open file: {p}"))?;
            // A regular file only, as `panpak open` asks: a folder or a socket would be given to the app whole (and below Landlock V9 a
            // socket in a folder can be reached), while the texts speak of one file.
            if !abs.is_file() {
                bail_code!(
                    ErrorCode::E5001,
                    "open: not a regular file: {}",
                    abs.display()
                );
            }
            // A file of the folders that Panpak keeps for the apps is that app's to open, with or without the view and the document portal: given to
            // another start, it would be opened or mounted by a path whose names a copy of that app can change.
            if let Some(r) = panpak_core::private_roots()
                .into_iter()
                .find(|r| abs.starts_with(r))
            {
                bail_code!(
                    ErrorCode::E5001,
                    "refused: {} is in the folders that Panpak keeps for the apps ({}); copy it to another folder first",
                    abs.display(),
                    r.display()
                );
            }
            if open_rename {
                let home = dirs::home_dir().and_then(|h| std::fs::canonicalize(h).ok());
                if let Some(why) = rename_scope_refusal(&abs, home.as_deref()) {
                    bail_code!(ErrorCode::E5001, "refused: {why}");
                }
            }
            Some((
                abs,
                OpenGrant {
                    write: !open_readonly,
                    rename: open_rename,
                },
            ))
        }
        None => None,
    };
    if (open_readonly || open_rename) && open_file.is_none() {
        bail_code!(
            ErrorCode::E5001,
            "--panpak-open-readonly/--panpak-open-rename without --panpak-open"
        );
    }
    if open_readonly && open_rename {
        bail_code!(
            ErrorCode::E5001,
            "--panpak-open-readonly and --panpak-open-rename cannot be used together."
        );
    }
    Ok((allow_unfiltered, open_file, app_args))
}

/// The folder of the document portal for apps is there: files given at the start are shared through it.
fn documents_served(runtime_dir: Option<&Path>) -> bool {
    runtime_dir.is_some_and(|rt| rt.join("doc/by-app").is_dir())
}

/// Files and folders among the arguments (a double click, "Open with", the command line) are shared with the app through the document portal, and the
/// document paths take their place (docs/FILE-CHOOSER.md, section 3.9). An argument that cannot be shared is dropped, with a line on standard error and a
/// notification; the app starts with the others.
fn share_start_files(
    args: Vec<String>,
    space: &Space,
    runtime_dir: Option<&Path>,
    writable_roots: &[PathBuf],
    want_write: bool,
) -> Vec<String> {
    let (Some(rt), Ok(cwd)) = (runtime_dir, std::env::current_dir()) else {
        return args;
    };
    if !rt.join("doc/by-app").is_dir() || !panpak_core::startfiles::any_file(&args, &cwd) {
        return args;
    }
    let shared = panpak_core::startfiles::share(
        &args,
        &cwd,
        &space.desktop_id(),
        &rt.to_string_lossy(),
        writable_roots,
        want_write,
        || panpak_core::dbus::Connection::session(std::time::Duration::from_secs(10)),
    );
    for d in &shared.dropped {
        eprintln!("panpak: {d}");
    }
    if !shared.dropped.is_empty() {
        panpak_core::chooserhost::notify(
            "Panpak: a file was not opened",
            &shared.dropped.join("\n"),
        );
    }
    shared.args
}

/// When the stub started, for the timing lines of `PANPAK_DEBUG`.
/// The lazy update of the menu entry and the launcher (docs/DESKTOP-INTEGRATION.md, section 3): when the entry is older
/// than the template of this runtime, it is rewritten. Usually this reads 128 bytes and goes on. A failure is only
/// reported with `PANPAK_DEBUG`; it never stops the start.
fn refresh_menu_entry(store: &Path, tree: &Path, man: &panpak_core::Manifest) {
    use panpak_core::desktop::{refresh_entry, Refresh};
    let Some(dir) = dirs::data_dir().map(|d| d.join("applications")) else {
        return;
    };
    let schemes = man
        .desktop
        .as_ref()
        .and_then(|d| d.schemes.clone())
        .unwrap_or_default();
    let mimes = man
        .desktop
        .as_ref()
        .and_then(|d| d.mime_types.clone())
        .unwrap_or_default();
    let class = man.desktop.as_ref().and_then(|d| d.wm_class.as_deref());
    let Ok(launcher) = panpak_core::desktop::launcher_path(&man.app.id) else {
        return;
    };
    let twin = panpak_core::desktop::twin_of(&man.app.id, class).is_some();
    let icon = panpak_core::desktop::point_icon(store, &man.app.id, tree, man)
        .ok()
        .flatten();
    // The tree is not there (yet) or its icon cannot be used: leave the entry as it is rather than write the generic icon over a good one.
    if icon.is_none()
        && man
            .desktop
            .as_ref()
            .and_then(|d| d.icons.as_ref())
            .is_some_and(|i| !i.is_empty())
    {
        return;
    }
    match refresh_entry(
        store,
        &dir,
        &launcher,
        &man.app.id,
        &man.app.name,
        &schemes,
        &mimes,
        class,
        icon.as_deref(),
        twin,
        panpak_core::fullaccess::no_files(&store.join("apps").join(&man.app.id), man),
    ) {
        Ok(Refresh::Rewritten) if panpak_core::debug_enabled() => eprintln!(
            "panpak: debug: the menu entry of {} was older and is rewritten",
            man.app.id
        ),
        Ok(_) => {}
        Err(e) if panpak_core::debug_enabled() => {
            eprintln!("panpak: debug: menu entry not refreshed: {e:#}")
        }
        Err(_) => {}
    }
}

/// The portals know an app by its menu entry (docs/DESKTOP-INTEGRATION.md): when the entry is gone or says `Hidden=true` (a menu editor did it), or the launcher is
/// gone, the app has no identity with them. The first start that sees it asks the person once (`panpak identity-lost`: put the entry back, or keep the app out of the
/// menu); the mark `identity-told` of the app folder keeps the question from coming again, and goes when the entry is right again. A failure is never told.
fn identity_check(store: &Path, app_id: &str) {
    use panpak_core::desktop as dsk;
    use std::os::unix::fs::OpenOptionsExt;
    let (Ok(entry), Ok(launcher)) = (dsk::desktop_path(app_id), dsk::launcher_path(app_id)) else {
        return;
    };
    let mark = store.join("apps").join(app_id).join("identity-told");
    // The question is for a missing entry or one that a menu editor hid; a missing launcher alone is told by `panpak doctor` (and `--fix`), not asked.
    if !matches!(
        dsk::identity_problem(&entry, &launcher),
        Some(dsk::IdentityProblem::EntryMissing | dsk::IdentityProblem::EntryHidden)
    ) {
        if std::fs::symlink_metadata(&mark).is_ok() {
            let _ = std::fs::remove_file(&mark);
        }
        return;
    }
    // The mark only when there is a `panpak` to ask with (the question is asked once for each break, and only if a graphical session or a session bus is there).
    let panpak = dsk::stable_panpak(store);
    if !panpak.is_file() {
        return;
    }
    if std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&mark)
        .is_ok()
    {
        spawn_detached(&panpak, &["identity-lost", app_id]);
    }
}

static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// When the stub started (for the debug times and the watch of the scope).
pub(crate) fn started() -> Option<std::time::Instant> {
    STARTED.get().copied()
}

/// With `PANPAK_DEBUG` set: print how long the start has taken up to this point. A tool to see where the
/// milliseconds of the fixed cost go (`tests/startup_budget.py`).
fn stage(what: &str) {
    if panpak_core::debug_enabled() {
        if let Some(t0) = STARTED.get() {
            eprintln!(
                "panpak: debug: +{:6.2} ms  {what}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}

fn main() {
    let _ = STARTED.set(std::time::Instant::now());
    // Read once and taken out of the environment of this process, so that nothing it starts (the opener's `xdg-open`, `panpak rollback --ask`,
    // another app) inherits the choice: it is for this start only.
    let _ = ASKED_WITHOUT_OWN_SANDBOX
        .set(std::env::var_os(WITHOUT_OWN_SANDBOX).is_some_and(|v| v == "1"));
    let from = panpak_core::fullaccess::FROM_DESKTOP_ENV;
    let _ = FROM_DESKTOP.set(std::env::var_os(from).is_some());
    // SAFETY: the first thing of `main`, before any thread of this process exists.
    unsafe {
        std::env::remove_var(WITHOUT_OWN_SANDBOX);
        std::env::remove_var(from);
    }
    if let Err(mut e) = real_main() {
        if let Ok(store) = panpak_core::desktop::store_dir() {
            e = panpak_core::writable::explain(&store, e);
        }
        let full = panpak_core::ran_out_of_space(&e);
        if full {
            eprintln!("out of space: free disk space and retry");
        }
        let text = panpak_core::render(&e, ErrorCode::E2000);
        eprintln!("{text}");
        tell_blocked_start(&text, names_no_file(&e));
        if full && std::env::args_os().nth(1).is_some_and(|a| a == "prepare") {
            std::process::exit(panpak_core::EXIT_NO_SPACE);
        }
        std::process::exit(1);
    }
}

/// The refusals whose first line, the text of the notification, names no file, so that they are told for a start that opens one too: a start
/// without the view and without the consent (PANPAK-E2011), a start given up while it waited for the lock of the app (PANPAK-E2012), and a
/// runtime folder of the session that the view cannot use (PANPAK-E3003, PANPAK-E3004).
fn names_no_file(e: &anyhow::Error) -> bool {
    matches!(
        panpak_core::code_of(e, ErrorCode::E2000),
        ErrorCode::E2011 | ErrorCode::E2012 | ErrorCode::E3003 | ErrorCode::E3004
    )
}

/// A start of an installed app that Panpak itself stopped before the app ran (the signature does not verify, a requirement of `[host]` is not met, a permission is refused, the files are
/// missing): the person is told in a notification, in the existing error text (the first line), as for any other app that did not start. Only for `run <installed app>` that
/// is a start, only when the standard error is not a terminal (there the error has just been written), and best effort: any trouble is ignored. Nothing is counted: the
/// app did not run, so it is no failed start of a version for the question of the kept versions. `names_no_file`: the text cannot carry a file that
/// the person chose, so a start with one of the stub's own flags (a file to open) is told too.
fn tell_blocked_start(text: &str, names_no_file: bool) {
    if stderr_is_terminal() {
        return;
    }
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.get(1).and_then(|a| a.to_str()) != Some("run")
        || args
            .iter()
            .skip(2)
            .any(|a| matches!(a.to_str(), Some("--version" | "--help" | "-h" | "-V")))
    {
        return;
    }
    // A start with one of the stub's own flags (a file to open, the licenses) is not told this way: the error text of such a start can carry the name of a file that the
    // person chose, and these are not the plain start that the notice is for.
    if !names_no_file
        && args.iter().skip(2).any(|a| {
            a.to_str().is_some_and(|s| {
                s.starts_with("--panpak-") && s != panpak_core::fullaccess::FROM_DESKTOP
            })
        })
    {
        return;
    }
    let Some(pkg) = args.get(2) else { return };
    let Some((panpak, id)) = installed_panpak(Path::new(pkg)) else {
        return;
    };
    let first: String = text
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(1000)
        .collect();
    spawn_detached(&panpak, &["start-failed", &id, "blocked", &first]);
}

/// The tree of a record: it must be there and complete (`PANPAK-E2007` otherwise: a record holds no chunks to make it again).
fn existing_tree(store: &Path, root: &[u8; 32]) -> Result<PathBuf> {
    let tree = store.join("trees").join(hex(root));
    ensure_code!(
        tree.join(".complete").exists(),
        ErrorCode::E2007,
        "the files of the app are missing from the store ({}); run `panpak repair <app id>` to fetch them again",
        tree.display()
    );
    ensure_tree_readonly(&tree)?;
    Ok(tree)
}

/// The embedded licenses of a version, read from its tree (the files under `.panpak/licenses`, as the index lists them).
fn read_tree_licenses(tree: &Path, raw_index: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    const MAX_TOTAL: usize = 16 << 20;
    let (_chunks, entries) = parse_index(raw_index)?;
    let tree_fs = panpak_core::treefs::Tree::open(tree)?;
    let mut out = Vec::new();
    let mut total = 0usize;
    for e in &entries {
        if !matches!(e.kind, Kind::File { .. }) {
            continue;
        }
        let Ok(rest) = e.path.strip_prefix(panpak_core::LICENSES_DIR) else {
            continue;
        };
        let data = tree_fs
            .read(&e.path)
            .with_context(|| format!("read {}", e.path.display()))?;
        total += data.len();
        ensure!(total <= MAX_TOTAL, "embedded licenses too large");
        out.push((rest.to_string_lossy().into_owned(), data));
    }
    Ok(out)
}

/// The id of an installed app from the path of its package (`<store>/apps/<id>/current`), when the path has that shape.
fn installed_app_id(pkg: &Path) -> Option<(String, PathBuf)> {
    let dir = pkg.parent()?;
    let id = dir.file_name()?.to_str()?;
    let apps = dir.parent()?;
    if apps.file_name()? != "apps" || panpak_core::validate_app_id(id).is_err() {
        return None;
    }
    Some((id.to_string(), apps.to_path_buf()))
}

/// An update that was staged (`panpak update --stage`) is applied at the start of the app, before anything of the version is read: `panpak apply --at-start`
/// moves `current` when no copy of the app runs and the version asks for nothing new; in any other case it leaves it for later. Costs one `lstat` when nothing
/// is staged, and nothing when what is staged waits for the user (the state file says so). A failure only means that this start runs the installed version.
fn apply_staged_update(pkg: &Path) {
    let Some((id, apps)) = installed_app_id(pkg) else {
        return;
    };
    let appdir = apps.join(&id);
    if fs::symlink_metadata(panpak_core::pending::link_path(&appdir)).is_err() {
        return;
    }
    let state = panpak_core::pending::read_state(&appdir);
    if state.is_some_and(|s| {
        s.waits() || s.by_hand && !s.enters_by_itself(panpak_core::config::load().updates)
    }) {
        return;
    }
    let Some(store) = apps.parent() else { return };
    let panpak = store.join("bin/panpak");
    if !panpak.exists() {
        return;
    }
    match Command::new(&panpak).args(["apply", "--at-start", &id]).stdin(std::process::Stdio::null()).status() {
        Ok(st) if st.success() => {}
        Ok(st) => eprintln!("panpak: the staged update of {id} was not applied ({st}); this start runs the installed version"),
        Err(e) => eprintln!("panpak: cannot run {}: {e}", panpak.display()),
    }
}

/// The `panpak` of the store and the id of the app, when the work at the end of the last copy is to be done: an installed app, a `panpak` next to the runtime.
fn exit_job(pkg: &Path) -> Option<(PathBuf, String)> {
    if std::env::var_os("PANPAK_NO_BACKGROUND").is_some() {
        return None;
    }
    installed_panpak(pkg)
}

/// The same, whatever `PANPAK_NO_BACKGROUND` says: the start of an installed app is counted (`note_start_end`), which needs this process to stay until the app ends.
fn installed_panpak(pkg: &Path) -> Option<(PathBuf, String)> {
    let (id, apps) = installed_app_id(pkg)?;
    let panpak = apps.parent()?.join("bin/panpak");
    panpak.exists().then_some((panpak, id))
}

/// Take the exclusive lock of the copies without waiting: true when no other copy holds it. (The lock of this copy is the same open file, so it is converted.)
fn flock_try_exclusive(lock: &File) -> bool {
    // SAFETY: flock on a descriptor that `lock` owns.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// A start of an installed app ended: count how it went (PANPAK-FORMAT.md section 6.10) and, when the version failed to start twice in a row and an earlier
/// version is known to work, ask the person in a window (`panpak rollback --ask`, detached). Nothing is rolled back here, and nothing leaves the computer.
/// Any trouble is ignored: this must never change how the app ends.
fn note_start_end(panpak: &Path, id: &str, root: &str, info: view::EndInfo, tail: &[u8]) {
    use panpak_core::starts;
    let Some(store) = panpak.parent().and_then(|b| b.parent()) else {
        return;
    };
    let appdir = store.join("apps").join(id);
    let a_start = !std::env::args_os()
        .skip(1)
        .any(|a| matches!(a.to_str(), Some("--version" | "--help" | "-h" | "-V")));
    let outcome = starts::classify_after(
        info.code,
        info.signal,
        info.forwarded,
        info.secs,
        a_start,
        starts::quick_secs(),
    );
    // A start that cannot be counted (the file of the counters cannot be written) is still told to the person: only the question of the second failure needs the count.
    let ev = starts::record_end(&appdir, root, outcome).ok();
    // An app that did not start: the person is told why, always in Panpak's words (the standard error of the app is kept for the details, never shown as the reason).
    let failed = outcome == starts::Outcome::Failed;
    let reason = starts::reason(info.code, info.signal);
    // With a terminal as standard error nothing was captured (the app keeps its real terminal), and the reason is written there, with no notification.
    let on_terminal = stderr_is_terminal();
    // The log of this start, open: `start-failed` gets it as its standard input. A start that follows at once removes the file by its name (the log is the one of
    // the last start), and the notice of this start still has its log: an open file stays readable when its name is gone.
    let mut log = None;
    if failed {
        if !tail.is_empty() {
            log = write_start_log(&appdir, tail);
        }
        if on_terminal {
            eprintln!("panpak: {id}: {}", starts::reason_text(reason));
        }
    }
    if ev == Some(starts::Event::Ask) && starts::last_good_to_go_back(&appdir).is_some() {
        // The second failure in a row with a version that worked: the question of the kept versions, with the reason in front of its sentence.
        spawn_detached(
            panpak,
            &["rollback", "--ask", id, "--reason", &reason.arg()],
        );
    } else if failed && !on_terminal {
        // Every other failed start tells the person on its own (a notification that does not stay in the list).
        spawn_detached_with(panpak, &["start-failed", id, &reason.arg()], log);
    }
}

/// Is the standard error of this process a terminal?
fn stderr_is_terminal() -> bool {
    // SAFETY: isatty only looks at the descriptor.
    unsafe { libc::isatty(2) == 1 }
}

/// The last bytes of the standard error of the app that did not start, in `apps/<id>/last-start.log` (mode 0600: it can hold personal data), written to a temporary
/// file and renamed, so that a reader never sees half of it. The folder is outside what the app can write. Any trouble is ignored. Returns the file, open for reading
/// from its start, when it was written.
fn write_start_log(appdir: &Path, tail: &[u8]) -> Option<File> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let (tmp, log) = (appdir.join(START_LOG_TMP), appdir.join(START_LOG));
    // A new file that nothing was there before and that is not followed through a link (mode 0600 holds for a new file only); the first line is Panpak's, so that what
    // opens the file never sees the bytes that the app chose as the start of it.
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(START_LOG_HEADER.as_bytes())
                .and_then(|_| f.write_all(tail))
                .map(|_| f)
        });
    // `start-failed` gets the log read-only: the file is opened again for reading through the descriptor that wrote it (never by its name, which another
    // start may take at once), the same file is checked, and the descriptor that can write is closed here. The log is kept even when that fails (no
    // /proc): then the notice gets none, and has no button.
    let Ok(f) = written else {
        let _ = fs::remove_file(&tmp);
        return None;
    };
    let read_only = (|| {
        use std::os::unix::fs::MetadataExt;
        let ro = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(format!(
                "/proc/self/fd/{}",
                std::os::fd::AsRawFd::as_raw_fd(&f)
            ))?;
        let (a, b) = (f.metadata()?, ro.metadata()?);
        if (a.dev(), a.ino()) != (b.dev(), b.ino()) {
            return Err(std::io::Error::other(
                "the log opened again is another file",
            ));
        }
        Ok::<File, std::io::Error>(ro)
    })()
    .ok();
    drop(f);
    if fs::rename(&tmp, &log).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    read_only
}

/// The name of the log of the last start that did not start, of its temporary file, and the line that begins it.
const START_LOG: &str = "last-start.log";
const START_LOG_TMP: &str = ".last-start.log.tmp";
const START_LOG_HEADER: &str = "# Panpak: the last part of what the app wrote to its standard error when it did not start (what follows is the app's own text).\n\n";

/// The log is the one of the last start only: the one of the start before goes.
fn forget_start_log(panpak: &Path, id: &str) {
    if let Some(store) = panpak.parent().and_then(|b| b.parent()) {
        let appdir = store.join("apps").join(id);
        let _ = fs::remove_file(appdir.join(START_LOG));
        let _ = fs::remove_file(appdir.join(START_LOG_TMP));
    }
}

/// The last copy of the app has ended: let go of the lock of the copies (the work needs it free) and start `panpak background --exit <id>`, detached, and go.
/// The work is what the app left undone: the update that was staged is applied, files found damaged are repaired (this one may use the network), and the daily
/// check runs if it is due. It runs at the lowest priority and never delays the end of this process.
fn start_exit_work(lock: &File, panpak: &Path, id: &str) {
    use std::os::unix::process::CommandExt;
    // SAFETY: flock on a descriptor that `lock` owns.
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) };
    let mut cmd = Command::new(panpak);
    cmd.args(["background", "--exit", id])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe; the job leaves the session of the app and outlives this process.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

/// For protected mode: whether a start opens a file that the app may change (the same reading of the stub flags as the start): without the
/// document portal the file, and with a rename its folder, are given to the app directly, and that start is not told that the app is kept in. A
/// reading that fails counts as such a file (the start then ends with that error). Read only for an app in protected mode.
fn opens_writable(app_args: &[String]) -> bool {
    match split_stub_flags(app_args.to_vec()) {
        Ok((_, open, _)) => open.is_some_and(|(_, grant)| grant.write),
        Err(_) => true,
    }
}

/// Protected mode, before anything of the app is read: the app is marked as in protected mode (`apps/<id>/protected`, one file looked for at every start), so
/// `panpak protected-start` runs and waits: it shows the state the way that fits how the app was started and, for a program of the terminal with an
/// interactive terminal, asks its questions (an update that is ready, the internet back on). What it decides is read below, after it ends. A failure of it
/// never stops the start.
fn protected_pre(pkg: &Path, app_args: &[String]) {
    if let Some((id, apps)) = installed_app_id(pkg) {
        ask_protected(&id, &apps, app_args);
    }
}

/// The question and the message of protected mode for the app `id` of the folder `apps` of the store.
fn ask_protected(id: &str, apps: &Path, app_args: &[String]) {
    if !panpak_core::release::is_marked_protected(&apps.join(id)) {
        return;
    }
    let with_file = opens_writable(app_args);
    let Some(panpak) = apps
        .parent()
        .map(|s| s.join("bin/panpak"))
        .filter(|p| p.exists())
    else {
        return;
    };
    let mut cmd = Command::new(panpak);
    cmd.args(["protected-start", id]);
    if with_file {
        cmd.arg("--with-file");
    }
    let _ = cmd.status();
}

/// The space of a package file that is started by itself (PANPAK-FORMAT.md 6.11). The `panpak` of the store asks the person first where there are data that nothing says whose they
/// are; with no way to ask the app starts without data, and the person is told that the others are there.
fn space_of_a_file(
    store: &Path,
    pkg: &Path,
    man: &panpak_core::Manifest,
    package: &str,
) -> Result<Space> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m, owners,
    };
    let panpak = Some(store.join("bin/panpak")).filter(|p| p.exists());
    let mut chosen = false;
    if let Some(panpak) = &panpak {
        let ask = owners::to_ask_at_a_start(store, man, package).inspect_err(|e| {
            // Said on the desktop too: a file that was opened with a click has no terminal, and the way out is in the text.
            if matches!(
                panpak_core::code_of(e, ErrorCode::E2000),
                ErrorCode::E2013 | ErrorCode::E1004 | ErrorCode::E0002
            ) && !stderr_is_terminal()
            {
                spawn_detached(panpak, &["tell", &man.app.name, &e.to_string()]);
            }
        })?;
        if !ask.is_empty() {
            let answer = Command::new(panpak)
                .arg("data-choice")
                .arg(pkg)
                .stdin(std::process::Stdio::inherit())
                .status()
                .ok()
                .and_then(|s| s.code());
            // 0: the data were given to this package, and it has a space now. 3: from scratch. Anything else is no answer, also from a `panpak` that does not know the command.
            chosen = answer == Some(3);
        }
    }
    let opened = owners::for_a_file(store, man, package, chosen).map_err(lock_busy_app)?;
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    if opened.several {
        let path = owners::userdata(store).join(opened.space.name());
        let vals = [
            ("app", name.clone()),
            ("path", path.display().to_string()),
            ("id", man.app.id.clone()),
        ];
        eprintln!("panpak: {}", fill(&tr(m::DATA_IN_USE), &vals));
    }
    if opened.others && !chosen {
        let text = fill(
            &tr(m::DATA_NONE_HERE),
            &[("app", name.clone()), ("id", man.app.id.clone())],
        );
        eprintln!("panpak: {text}");
        if let (Some(panpak), false) = (&panpak, stderr_is_terminal()) {
            spawn_detached(panpak, &["tell", &name, &text]);
        }
    }
    Ok(opened.space)
}

/// The lock of the app that another command holds for long becomes `PANPAK-E2012` with what to do.
fn lock_busy_app(e: anyhow::Error) -> anyhow::Error {
    use panpak_core::{i18n::tr, messages as m};
    if panpak_core::code_of(&e, ErrorCode::E2000) == ErrorCode::E2008 {
        coded(ErrorCode::E2012, tr(m::START_LOCK_BUSY))
    } else {
        e
    }
}

/// How an app is held in protected mode at this start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protected {
    /// Below the floor of its author, and the person turned the internet back on.
    InternetBackOn,
    /// Below the floor of its author.
    NoInternet,
}

/// Protected mode: the installed version is below a floor that its author set (and that this machine saw in an update). It is not blocked: its manifest is
/// read in memory with no network (not a port) and no direct start of a program that the app wrote, unless the person turned the internet back on (then the network the app
/// asked for stays, the programs do not), and it may not open addresses (they are a way out for data) unless the person turned the internet back on.
/// Nothing signed is touched. Returns the mode of the app, if it is in one. One small file is read at every start; the rest happens only here.
/// The app is the one of the signed id, not of the path that was given: a record named by its own path, or a package file of the installed app, is held to the
/// same floor as a start from the menu. `installed` is the record of the key that the start of an installed app has read; a package file run by itself looks at it here.
/// Where the package is not of the installed app, the floor is the one kept for its key beside the data (`owners`): nobody can be asked there, so the internet stays
/// off. A record that cannot be read is an error; what is kept beside the data was looked at before (`owners::trouble`).
fn protected_start(
    man: &mut panpak_core::Manifest,
    store: &Path,
    installed: Option<&panpak_core::trust::State>,
) -> Result<Option<Protected>> {
    let appdir = store.join("apps").join(&man.app.id);
    let Some(rev) = man.release.as_ref().map(|r| r.revision) else {
        return Ok(None);
    };
    let pinned = match installed {
        Some(_) => None,
        None => panpak_core::trust::read_pinned(&appdir)?,
    };
    let trust = man.trust.as_ref();
    // The start of the installed app, or of a package of its key, was told of protected mode before.
    let told = installed.is_some()
        || matches!((&pinned, trust), (Some(s), Some(t)) if panpak_core::trust::pins(s, t));
    let floor = installed
        .or(pinned.as_ref().filter(|s| {
            // Of the pinned key, or of one that continues it. Not after a step of the recovery key: the floor may be of a thief.
            told || s.pin().zip(trust).is_some_and(|(p, t)| {
                panpak_core::trust::follow_steps(&man.app.id, &p, t)
                    .is_ok_and(|(_, recovered)| !recovered)
            })
        }))
        .map(|s| s.floor_in_force());
    let mode = if let Some(floor) = floor {
        if panpak_core::release::below(rev, floor).is_none() {
            return Ok(None);
        }
        if panpak_core::release::internet_is_back_on(&appdir) {
            Protected::InternetBackOn
        } else {
            Protected::NoInternet
        }
    } else {
        if rev >= panpak_core::owners::floor_without_app(store, man)? {
            return Ok(None);
        }
        Protected::NoInternet
    };
    if !told && mode == Protected::NoInternet {
        let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
        eprintln!(
            "panpak: {}",
            panpak_core::i18n::fill(
                &panpak_core::i18n::tr(panpak_core::messages::PROTECTED_LINE),
                &[("name", name)]
            )
        );
    }
    if let Some(p) = man.permissions.as_mut() {
        panpak_core::release::protect(p, mode == Protected::InternetBackOn);
    }
    Ok(Some(mode))
}

/// What the state file of an installed app says at a start. Nothing here reaches the network or waits: files that the job found damaged are named (the app
/// starts if it can; the repair is done when the last copy ends, or by `panpak repair`), and when the daily job is due it is started detached and the start goes on.
fn background_work(pkg: &Path) {
    let Some((id, apps)) = installed_app_id(pkg) else {
        return;
    };
    let appdir = apps.join(&id);
    let state = panpak_core::bgstate::read(&appdir);
    if state.damaged > 0 {
        eprintln!("panpak: {id}: {} file(s) do not match the signed index (for example {}); the app may not work: run `panpak repair {id}`", state.damaged, state.damaged_first);
    }
    let Some(store) = apps.parent() else { return };
    let panpak = store.join("bin/panpak");
    if !panpak.exists() {
        return;
    }
    // A question of kept versions that nobody answered (no window tool, the notification was not pressed): ask again, detached.
    let current = panpak_core::durable::resolve_link(&appdir.join("current"))
        .ok()
        .and_then(|c| c.file_name().map(|n| n.to_string_lossy().into_owned()));
    if current.is_some_and(|root| panpak_core::starts::is_pending(&appdir, &root)) {
        eprintln!("panpak: {id}: this version failed to start twice; to go back to the version that worked, run `panpak rollback {id}`");
        spawn_detached(&panpak, &["rollback", "--ask", &id]);
    }
    // `PANPAK_NO_BACKGROUND` (set by the tests, and by whoever packages panpak for a machine without a network) keeps the daily job from starting.
    // In protected mode every start looks for the version that ends it (the job asks again whether it may).
    let now = panpak_core::bgstate::now();
    let search = state.may_search(now) && panpak_core::release::is_marked_protected(&appdir);
    if !(search || state.due_at(now)) || std::env::var_os("PANPAK_NO_BACKGROUND").is_some() {
        return;
    }
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(&panpak);
    cmd.args(["background", "--after-start", &id])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe; the job leaves the process group of the app and survives the exec of the app.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

/// Start `panpak` with `args`, detached and with nothing on its standard streams. Trouble is ignored.
fn spawn_detached(panpak: &Path, args: &[&str]) {
    spawn_detached_with(panpak, args, None);
}

/// `spawn_detached`, with `input` (when given) as the standard input of the process.
fn spawn_detached_with(panpak: &Path, args: &[&str], input: Option<File>) {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(panpak);
    let stdin = input.map_or_else(std::process::Stdio::null, std::process::Stdio::from);
    cmd.args(args)
        .stdin(stdin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe; the process leaves the process group of the app and survives the exec of the app.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

/// A wait for the lock of the app that was given up (`sharedtmp::LockBusy`) becomes `PANPAK-E2012` with what to do; any other error stays.
fn lock_busy(e: anyhow::Error) -> anyhow::Error {
    if !e.is::<sharedtmp::LockBusy>() {
        return e;
    }
    use panpak_core::{i18n::tr, messages as m};
    coded(ErrorCode::E2012, tr(m::START_LOCK_BUSY))
}

/// Take the shared lock of the copies of an installed app, then check that the app is still installed.
/// `None` when the path is not that of an installed app or there is no runtime folder.
fn start_lock(pkg: &Path) -> Result<Option<File>> {
    let Some((id, apps)) = installed_app_id(pkg) else {
        return Ok(None);
    };
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Ok(None);
    };
    // The space that the app names. A key record that cannot be read stops the start below, before a folder is opened.
    let Some(store) = apps.parent() else {
        return Ok(None);
    };
    let Ok(space) = panpak_core::owners::space_of_app(store, &id) else {
        return Ok(None);
    };
    // Held open, so that the name of the app is known also when a removal takes the record away meanwhile.
    let record = File::open(pkg).ok();
    let lock = sharedtmp::early_lock(&rt, &space).map_err(lock_busy)?;
    // Another app may have taken the place of this one meanwhile, with other data: the lock is not the one of its copies.
    if panpak_core::owners::space_of_app(store, &id).is_ok_and(|s| s != space) {
        return Err(coded(
            ErrorCode::E2012,
            panpak_core::i18n::tr(panpak_core::messages::START_LOCK_BUSY),
        ));
    }
    // `panpak remove` may have taken the app away while this start waited for the lock.
    match fs::symlink_metadata(apps.join(&id)) {
        Ok(m) if m.is_dir() => {}
        _ => {
            use panpak_core::{i18n, messages as m};
            use std::os::fd::AsRawFd;
            let name = record.and_then(|f| {
                let open = format!("/proc/self/fd/{}", f.as_raw_fd());
                let r = panpak_core::record::open_verified(Path::new(&open)).ok()?;
                let name = r.manifest.app.name;
                Some(name.chars().filter(|c| !c.is_control()).collect())
            });
            let vals = [("name", name.unwrap_or(id))];
            return Err(panpak_core::told(
                ErrorCode::E2004,
                i18n::fill(&i18n::tr(m::START_REMOVED), &vals),
            ));
        }
    }
    Ok(Some(lock))
}

/// `panpak-stub prepare <package or record> [--chunks <folder>] [--from-record <record> | --from-tree <folder>]`: everything the first start does before the sandbox, so that
/// the app is ready when `install` or `update` ends: the package (or the record) is verified, the tree is made if it is not there, and
/// the resolution (the farm and the cache of it) is made with the same code and the same stub identity that a start uses, so the first start is a
/// hit. Nothing of the app is run. For a package the chunks come from the file; for a record they come from the folder `--chunks`
/// (what an update downloaded, a file per chunk named by its hash) and from the files of the tree of `--from-record` (the version being replaced,
/// or the same one when `repair` makes the tree again, from `--from-tree`: the damaged tree, moved aside, whose intact files are used).
fn cmd_prepare(args: &[String]) -> Result<()> {
    let pkg = PathBuf::from(args.first().ok_or_else(|| coded(ErrorCode::E5002, "usage: panpak-stub prepare <package or record> [--chunks <folder>] [--from-record <record>] [--from-tree <folder>] [--languages <groups | *>]"))?);
    let (mut chunks_dir, mut from_record, mut from_tree) = (None, None, None);
    // The groups of translations to write (PANPAK-FORMAT.md §7.8); every one when not given (a start of a package, an older panpak).
    let mut langs = panpak_core::langs::Langs::All;
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--chunks" => {
                chunks_dir =
                    Some(PathBuf::from(it.next().ok_or_else(|| {
                        coded(ErrorCode::E5002, "--chunks needs a folder")
                    })?))
            }
            "--from-record" => {
                from_record =
                    Some(PathBuf::from(it.next().ok_or_else(|| {
                        coded(ErrorCode::E5002, "--from-record needs a record")
                    })?))
            }
            "--from-tree" => {
                from_tree =
                    Some(PathBuf::from(it.next().ok_or_else(|| {
                        coded(ErrorCode::E5002, "--from-tree needs a folder")
                    })?))
            }
            "--languages" => {
                let v = it
                    .next()
                    .ok_or_else(|| coded(ErrorCode::E5002, "--languages needs a list"))?;
                langs = panpak_core::langs::Langs::from_arg(v).ok_or_else(|| {
                    coded(
                        ErrorCode::E5001,
                        "--languages: groups of 2 to 8 lowercase letters separated by commas, or *",
                    )
                })?;
            }
            other => bail_code!(ErrorCode::E5001, "unknown option {other}"),
        }
    }
    let store = dirs::data_dir().context("no data dir")?.join("panpak");
    let mut f = File::open(&pkg)?;
    let (ft, is_record) = panpak_core::record::read_any_footer(&mut f)?;
    let (man, raw_index) = verify(&mut f, &ft)?;
    panpak_core::check_runtime(&man, panpak_core::RUNTIME_ABI)?;
    let (chunks, all_entries) = parse_index(&raw_index)?;
    // The files of the languages that are not asked for are not written; the list of the groups goes beside the tree before the tree is made, so a
    // tree is never `.complete` without it.
    let entries: Vec<Entry> = all_entries
        .iter()
        .filter(|e| langs.keeps_entry(&e.path, matches!(e.kind, Kind::File { .. })))
        .cloned()
        .collect();
    // The groups that the tree of this root had (a tree made again by `repair` reads its old files): read before the list is written again.
    let had = panpak_core::langs::read_tree_langs(&store.join("trees"), &hex(&ft.root));
    if !store
        .join("trees")
        .join(hex(&ft.root))
        .join(".complete")
        .exists()
    {
        let list = panpak_core::langs::langs_path(&store.join("trees"), &hex(&ft.root));
        if langs == panpak_core::langs::Langs::All {
            // Every group: a tree without the list has them all, so none is written, and one left by an earlier prepare goes.
            match fs::remove_file(&list) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            fs::create_dir_all(store.join("trees"))?;
            panpak_core::durable::write_file(
                &list,
                format!("{}\n", langs.to_arg()).as_bytes(),
                0o644,
            )?;
        }
    }
    let tree = if is_record {
        panpak_core::record::ensure_in_store(&pkg, &store)?;
        let root = hex(&ft.root);
        if store.join("trees").join(&root).join(".complete").exists() {
            existing_tree(&store, &ft.root)?
        } else {
            // The files of the version that is replaced, found by its index.
            let old = match (&from_record, &from_tree) {
                (None, Some(t)) => {
                    // The same version again: the files that are still right are used, the index is this record's.
                    let trees = fs::canonicalize(store.join("trees"))?;
                    ensure!(
                        fs::canonicalize(t)?.parent() == Some(trees.as_path()),
                        "--from-tree must be a folder of the store's trees"
                    );
                    // Only the files that the tree has: the groups of translations that it left out are not there to read.
                    let present: Vec<Entry> = all_entries
                        .iter()
                        .filter(|e| had.keeps_entry(&e.path, matches!(e.kind, Kind::File { .. })))
                        .cloned()
                        .collect();
                    Some((t.clone(), chunks.clone(), present))
                }
                (Some(r), _) => {
                    panpak_core::record::ensure_in_store(r, &store)?;
                    let mut of = File::open(r)?;
                    let (oft, o_rec) = panpak_core::record::read_any_footer(&mut of)?;
                    ensure!(o_rec, "--from-record needs a record");
                    let (_oman, oraw) = verify(&mut of, &oft)?;
                    let (ochunks, oentries) = parse_index(&oraw)?;
                    let had =
                        panpak_core::langs::read_tree_langs(&store.join("trees"), &hex(&oft.root));
                    let oentries: Vec<Entry> = oentries
                        .into_iter()
                        .filter(|e| had.keeps_entry(&e.path, matches!(e.kind, Kind::File { .. })))
                        .collect();
                    Some((store.join("trees").join(hex(&oft.root)), ochunks, oentries))
                }
                (None, None) => None,
            };
            let src = StagedChunks::new(
                chunks_dir,
                old.as_ref()
                    .map(|(t, c, e)| (t.as_path(), c.as_slice(), e.as_slice())),
            );
            materialize_from(&src, &store, &ft.root, &chunks, &entries)?
        }
    } else {
        let stub_len = chunks.iter().map(|c| c.off).min().unwrap_or(ft.index_off);
        panpak_core::verify_stub_range(&mut f, stub_len, &man)?;
        materialize(&mut f, &store, &ft.root, &chunks, &entries)?
    };
    stage("tree ready");
    // The list of the first Python files, made once with the tree (PANPAK-FORMAT.md §7.6): the first start gives it to the compile, ready.
    pyccache::write_first(&store, &hex(&ft.root), &tree, &entries);
    stage("first Python files listed");
    // The resolution, for the tree just made: the farm and its cache entry.
    let plan = resolution::resolve(&store, &pkg, &hex(&ft.root), &tree, &man)?;
    drop(plan);
    panpak_core::failpoint!("prepare.resolution_done");
    stage("resolution done");
    Ok(())
}

fn real_main() -> Result<()> {
    window::keep_start_lock();
    // The recorder of the probe of the start script (envprobe.rs): this stub mounted over a program of the tree. First of all: it may have any name.
    if let Some(code) = envprobe::recorder() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().collect();
    // In the isolated view this stub is also `xdg-open` (see opener.rs): hand the address to the outer stub.
    if args.first().is_some_and(|a| opener::is_opener_name(a)) {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        std::process::exit(opener::client(&args[1..], runtime.as_deref()));
    }
    // --abi-version: for `panpak install-runtime` (works on a bare stub too).
    if args.get(1).map(|s| s.as_str()) == Some("--abi-version") {
        println!("{}", panpak_core::RUNTIME_ABI);
        return Ok(());
    }
    // --build-version: the version and the date of this build, for `panpak build` when the stub beside it is the installed runtime (works on a bare stub too).
    if args.get(1).map(|s| s.as_str()) == Some("--build-version") {
        println!("{}", env!("PANPAK_BUILD_VERSION"));
        return Ok(());
    }
    // The receiver of the open channel (see receiver.rs): started by the outer stub with its two sockets.
    if args.get(1).map(|s| s.as_str()) == Some(receiver::FLAG) {
        return receiver::main_receiver();
    }
    // The reader of the channel of the window of Panpak (see window.rs).
    if args.get(1).map(|s| s.as_str()) == Some(window::FLAG) {
        return window::main_reader();
    }
    // The router of the private bus of an app (see busrouter.rs): started by the stub of the first copy with the control listener.
    if args.get(1).map(|s| s.as_str()) == Some(busrouter::FLAG) {
        return busrouter::main_router(&args[2..]);
    }
    // The filter in front of the sound server for one copy (see soundfilter.rs).
    if args.get(1).map(|s| s.as_str()) == Some(soundfilter::FLAG) {
        return soundfilter::main_filter();
    }
    // The wait for a sound server that was not ready at a start (see `sound_server`).
    if args.get(1).map(|s| s.as_str()) == Some(SOUND_WAIT_FLAG) {
        return sound_wait_main(&args[2..]);
    }
    // Inside the isolated view: the outer stub already verified the package (see view.rs).
    if args.get(1).map(|s| s.as_str()) == Some("--panpak-inner") {
        let fd: i32 = args
            .get(2)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| coded(ErrorCode::E5002, "usage: panpak-stub --panpak-inner <fd>"))?;
        return run_inner(fd);
    }
    panpak_core::writable::refuse_sudo(&panpak_core::desktop::store_dir()?)?;
    // `panpak-stub prepare ...`: what `panpak install` and `panpak update` run so that the app is ready when they end (see `cmd_prepare`).
    if args.get(1).map(|s| s.as_str()) == Some("prepare") {
        return cmd_prepare(&args[2..]);
    }
    // Two modes: self-contained package (current_exe) or installed runtime
    // (`stub run <package> [args...]`, used by `panpak install` launchers).
    let installed_mode = args.get(1).map(|s| s.as_str()) == Some("run");
    let (pkg, app_args): (PathBuf, Vec<String>) = if installed_mode {
        let p = args
            .get(2)
            .ok_or_else(|| coded(ErrorCode::E5002, "usage: panpak-stub run <package> [args]"))?
            .into();
        (p, args.into_iter().skip(3).collect())
    } else {
        (std::env::current_exe()?, args.into_iter().skip(1).collect())
    };
    // Before anything of the app is read from the store: the shared lock of the copies. `panpak remove` holds the
    // exclusive one while it takes the app away, so a start in that moment waits and then finds the app gone.
    // The window of a question is a start of the version that is there: it asks nothing itself, brings in no update and begins no other work.
    let question = panpak_core::question::take();
    if installed_mode && !question {
        protected_pre(&pkg, &app_args);
        apply_staged_update(&pkg);
        background_work(&pkg);
    }
    let mut early = if installed_mode {
        start_lock(&pkg)?
    } else {
        None
    };
    // `--panpak-licenses` (a stub flag, like --panpak-open): print the
    // embedded license texts of the verified package and exit.
    if app_args.iter().any(|a| a == "--panpak-licenses") {
        let mut f = File::open(&pkg)?;
        let (ft, is_record) = panpak_core::record::read_any_footer(&mut f)?;
        let (_man, raw_index) = verify(&mut f, &ft)?;
        let files = if is_record {
            // A record holds no chunks: the licenses are files of the tree.
            let store = dirs::data_dir().context("no data dir")?.join("panpak");
            panpak_core::record::ensure_in_store(&pkg, &store)?;
            read_tree_licenses(&store.join("trees").join(hex(&ft.root)), &raw_index)?
        } else {
            panpak_core::read_package_licenses(&mut f, &raw_index)?
        };
        ensure!(!files.is_empty(), "package has no embedded licenses");
        for (name, data) in files {
            println!("===== {name} =====");
            println!("{}", String::from_utf8_lossy(&data));
        }
        return Ok(());
    }
    // Stub flags (never the app's), removed before exec:
    // --network-unfiltered, --panpak-open <path> [--panpak-open-readonly|--panpak-open-rename].
    // The flag itself comes when the launcher is older than the entry.
    let from_desktop = FROM_DESKTOP.get() == Some(&true)
        || app_args
            .first()
            .is_some_and(|a| a == panpak_core::fullaccess::FROM_DESKTOP);
    let (allow_unfiltered, open_file, app_args) = split_stub_flags(app_args)?;
    // The desktop's dark preference is asked of `gsettings` now and read at the end of the preparation: the
    // two programs run while this one verifies the package and builds the view. Before Landlock: `gsettings` and
    // dconf are outside the sandbox.
    let mut theme_query = if std::env::var_os("GTK_THEME").is_none() {
        find_gsettings().map(|g| InterfaceQuery::start(&g, GSETTINGS_TIMEOUT))
    } else {
        None
    };
    stage("started");
    let mut f = File::open(&pkg)?;
    // A package, or the record of an installed version (no stub, no chunks: the tree is the only copy of the files).
    let (ft, is_record) = panpak_core::record::read_any_footer(&mut f)?;
    ensure_code!(
        !is_record || installed_mode,
        ErrorCode::E0010,
        "{}",
        panpak_core::record::NOT_A_PACKAGE
    );
    let (mut man, raw_index) = verify(&mut f, &ft)?;
    panpak_core::check_runtime(&man, panpak_core::RUNTIME_ABI)?;
    panpak_core::host::decide_x11(&mut man);
    let store = dirs::data_dir().context("no data dir")?.join("panpak");
    if is_record {
        panpak_core::record::ensure_in_store(&pkg, &store)?;
        panpak_core::record::check_identity(&pkg, &man.app.id, &man.app.version, &hex(&ft.root))?;
    }
    // TOFU (spec §3.2): if the app is installed (pinned key), the signature
    // must match the pin; on direct run show the fingerprint.
    let key = man
        .trust
        .as_ref()
        .and_then(|t| t.root.first())
        .context("manifest without [trust].root")?;
    let fp = panpak_core::fingerprint(&panpak_core::parse_pubkey(key)?);
    let app_dir = store.join("apps").join(&man.app.id);
    // A start that does not name the installed app by its path was not asked anything above.
    if !question
        && !(installed_mode && installed_app_id(&pkg).is_some())
        && panpak_core::trust::is_pinned_key(&app_dir, &man)
    {
        ask_protected(&man.app.id, &store.join("apps"), &app_args);
    }
    // Read once and whole, before anything of the start is made: a record of the key that is damaged, or of a newer panpak, stops the start. It never counts as
    // an app without a floor, which would start outside protected mode.
    let trust_state = if installed_mode {
        let state = panpak_core::trust::read_to_start(&app_dir)?;
        // One key, or two for the moment in which an update replaces the key (`panpak apply`): either is the pin.
        if !state.roots.iter().any(|l| l.trim() == key.trim()) {
            bail_code!(
                ErrorCode::E1004,
                "key differs from the pinned key: unauthorized update, reinstall"
            );
        }
        Some(state)
    } else {
        None
    };
    // Every private folder and every name on the desktop of this start comes from here.
    let package = match installed_mode {
        true => String::new(),
        false => panpak_core::record::signed_hash_of(&pkg).map(|h| hex(&h))?,
    };
    let space = match &trust_state {
        Some(st) => panpak_core::owners::space_named(st, &man.app.id)?,
        None => space_of_a_file(&store, &pkg, &man, &package)?,
    };
    // The window of a question (PANPAK-FORMAT.md §9.11): folders and names of its own, so nothing that the main window wrote is in them. The lock of the app stays held too.
    let _of_the_app = if question { early.take() } else { None };
    let space = if question {
        ensure_code!(
            installed_mode && is_record && panpak_core::panpakapp::is_ours(&man),
            ErrorCode::E2009,
            "a question is asked only by the installed Panpak app"
        );
        let rt = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .context("XDG_RUNTIME_DIR is not set")?;
        // What a window that was killed left.
        if let Err(e) = panpak_core::question::sweep(&rt) {
            eprintln!("panpak: {}", panpak_core::err_text(&e));
        }
        let space = panpak_core::owners::random_name(&man.app.id)?;
        early = Some(sharedtmp::early_lock(&rt, &space).map_err(lock_busy)?);
        panpak_core::question::make(&rt, &space)?;
        space
    } else {
        space
    };
    // Such a start takes the lock of the copies here, before it makes or reads a folder of the app: `panpak remove` and `panpak data clear` hold it while they delete
    // them.
    if early.is_none() {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            early = Some(sharedtmp::early_lock(&rt, &space).map_err(lock_busy)?);
            // A removal, or a person who gave the data to another app, may have ended while the lock was waited for.
            if !installed_mode && !panpak_core::owners::still_its(&store, &man, &package, &space) {
                return Err(coded(
                    ErrorCode::E2012,
                    panpak_core::i18n::tr(panpak_core::messages::START_LOCK_BUSY),
                ));
            }
        }
    }
    if !installed_mode {
        panpak_core::removal::data_are_used(&store, &man.app.id);
    }
    // In protected mode: no network, no direct start of written programs, no addresses (see `protected_start`).
    let protected = protected_start(&mut man, &store, trust_state.as_ref())?;
    // The choice of the person for the installed app; protected mode wins.
    if protected.is_none() && installed_mode {
        panpak_core::release::apply_own_programs(&mut man, &app_dir);
    }
    {
        use panpak_core::{
            i18n::{fill, tr},
            messages as m,
        };
        let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
        let said = match protected {
            Some(Protected::NoInternet) => Some((
                fill(&tr(m::PROTECTED_TITLE), &[("name", name.clone())]),
                fill(&tr(m::LINKS_BLOCKED), &[("name", name.clone())]),
            )),
            Some(Protected::InternetBackOn) | None => None,
        };
        let no_addresses = said.is_some();
        let notice = said.map(|(title, text)| opener::Notice {
            title,
            line: text.clone(),
            text,
            graphical: panpak_core::release::is_graphical(&man),
        });
        opener::forbid_addresses(no_addresses, notice);
        let many = fill(&tr(m::MANY_PAGES), &[("name", name)]);
        let blocked = tr(m::MANY_PAGES_BLOCKED);
        opener::few_addresses(
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(|rt| panpak_core::stalelocks::app_runtime_dir(Path::new(&rt), &space)),
            opener::Notice {
                line: format!("{many}. {blocked}"),
                title: many,
                text: blocked.into_owned(),
                graphical: panpak_core::release::is_graphical(&man),
            },
        );
    }
    // The person gave the app full access to the computer: it starts here, and nothing below is for it. In protected mode it opens in the view.
    if let (true, None, Some(state)) = (is_record, protected, &trust_state) {
        start_outside(
            &man,
            &store,
            &pkg,
            &ft.root,
            &raw_index,
            // What the desktop added may be the choice of a protected app: an app with full access does not get it.
            open_file.is_some() || !app_args.is_empty(),
            if from_desktop { None } else { Some(&app_args) },
            state,
            early.as_ref(),
            &mut theme_query,
        )?;
    }
    // The filtered session bus takes 15 to 25 ms to come up (a systemd scope, the proxy): its checks are made now and
    // the rest runs on a thread while the package is verified, the view is made and the app is prepared.
    let view_usable = panpak_core::view_status().usable();
    // Every socket that the start makes for the view is in the folder of the app in the runtime folder: a runtime folder too long for the ones that
    // this start makes is refused here, before anything is made, instead of sockets that fail one by one later (and Wayland without its security context).
    if view_usable {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            panpak_core::stalelocks::claim_app_runtime_dir(&rt, &space)?;
            let wayland = std::env::var("WAYLAND_DISPLAY").ok();
            if let Some(longest) = longest_socket(&rt, man.permissions.as_ref(), wayland.as_deref())
            {
                sockets_fit(&rt, &space, longest)?;
            }
        }
    }
    // The dialog of the system permission comes before the D-Bus layer below and the view: "Start without protection" starts this stub again,
    // and they are not left behind (the background work and the theme query above run again).
    own_sandbox_permission(
        &man,
        &pkg,
        view_usable && !std::env::var_os("PANPAK_SOCKET_PROBE").is_some_and(|v| !v.is_empty()),
    );
    // Filled in below, when the folders the app can write are known; the file dialog reads it (links in those folders are not trusted).
    let writable_roots: std::sync::Arc<std::sync::OnceLock<Vec<PathBuf>>> = Default::default();
    let granted_dirs: std::sync::Arc<std::sync::OnceLock<Vec<(PathBuf, bool)>>> =
        Default::default();
    let dbus_early = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && view_usable)
        .map(|rt| {
            dbus_layer::start(&dbus_layer::Request {
                man: &man,
                space: &space,
                runtime_dir: &rt,
                writable_roots: writable_roots.clone(),
                granted: granted_dirs.clone(),
            })
        });

    // The D-Bus layer is the one that mounts the document folder of the app, so the files given at the start are shared only when it is there.
    let layer_ok = matches!(dbus_early, Some(Ok(_)));

    if let Some(state) = &trust_state {
        installed_start_checks(&man, &store, state)?;
    } else {
        start_host_check(&man, false)?;
        eprintln!(
            "panpak: {} {} — key fingerprint: {fp}",
            man.app.id,
            panpak_core::version_label(&man)
        );
    }
    stage("package checked");
    if installed_mode && !question {
        refresh_menu_entry(&store, &store.join("trees").join(hex(&ft.root)), &man);
        identity_check(&store, &man.app.id);
        stage("menu entry checked");
    }
    let (chunks, entries) = parse_index(&raw_index)?;
    if panpak_core::carries_libadwaita(&entries) {
        theme_query = None;
    }
    // The stub being run (ourselves in direct-mode, never the one in the file in
    // run-mode) must match the signed one: no other stub runs.
    stage("index parsed");
    let tree = if is_record {
        // The stub that runs is the installed runtime, and the stub of the package was checked when it was installed: a record has none.
        existing_tree(&store, &ft.root)?
    } else {
        let stub_len = chunks.iter().map(|c| c.off).min().unwrap_or(ft.index_off);
        panpak_core::verify_stub_range(&mut f, stub_len, &man)?;
        stage("stub range verified");
        materialize(&mut f, &store, &ft.root, &chunks, &entries)?
    };
    stage("tree ready");
    // Programs that name their interpreter under `/t` find it only in the isolated view, where `/t` is the link to the tree (PANPAK-FORMAT.md §7.4). The files
    // are read only on a start without the view (or under the socket probe, which runs without it): a start in the view does not count them.
    let in_view =
        view_usable && !std::env::var_os("PANPAK_SOCKET_PROBE").is_some_and(|v| !v.is_empty());
    not_converted_without_view_refused(&man, view_usable)?;
    without_view_refused(&man, &tree, &entries, in_view)?;
    own_sandbox_without_view_refused(&man, in_view)?;
    // The consent is kept only in the folder of the installed app in the store (`apps/<id>`, from the signed id), and only for an installed start,
    // whose key was checked against the pin of that same folder above (a launcher, or `panpak open`). A package run from its
    // own file has none, wherever the file is: it asks at every start (PANPAK-FORMAT.md §7.9).
    let consent_dir = installed_mode.then_some(app_dir.as_path());
    without_view_consent(&man, consent_dir, view_usable)?;
    // The window of Panpak (PANPAK-FORMAT.md §9.11): asked again at every start, of the manifest verified for this one. It never has full access (`fullaccess::asks`).
    let mut window = None;
    if man.app.id == panpak_core::panpakapp::ID {
        let the_one = installed_mode
            && is_record
            && is_current(&pkg, &app_dir)
            && in_view
            && panpak_core::panpakapp::is_ours(&man)
            && panpak_core::panpakapp::asks_little(&man);
        let ours = the_one && protected.is_none();
        stage(if ours {
            "this is the Panpak app"
        } else {
            "this app has the id of the Panpak app, and is not it"
        });
        // Its links are names that the channel knows: an address could carry out the list of the apps.
        opener::forbid_addresses(true, None);
        ensure_code!(
            ours || !question,
            ErrorCode::E2009,
            "a question is asked only by the installed Panpak app, in the isolated view and not in protected mode"
        );
        window = Some(match (ours, the_one) {
            (true, _) => None,
            (_, true) if panpak_core::config::load().updates => Some(panpak_core::window::OLD),
            (_, true) => Some(panpak_core::window::OLD_BY_HAND),
            _ => Some(panpak_core::window::COPY),
        });
    }
    // After the refusal, which reads the manifest as it was signed: a start without protection is still a start in the view.
    let own_sandbox_off = without_own_sandbox(&mut man);
    let started_without = own_sandbox_off.is_some();
    let had_own = panpak_core::inner_sandbox::of(&man).is_some();
    let own_sandbox_off = own_sandbox_off
        .or_else(|| own_sandbox_left_out(&mut man, in_view, own_sandbox_needs_permission));
    let not_here = had_own && panpak_core::inner_sandbox::of(&man).is_none();

    // On cache hit, no bundle inventory or transitive parsing when warm.
    // Signature/pin/stub/index verified above; Landlock applied below.
    let plan = resolution::resolve(&store, &pkg, &hex(&ft.root), &tree, &man)?;
    let ld_path = std::env::join_paths(plan.ld_path.iter()).context("non-UTF-8 LD_LIBRARY_PATH")?;
    // The value of `LD_LIBRARY_PATH` of the app: relative to the program that is run, so that a program of the host that
    // the app starts does not use it (PANPAK-FORMAT.md section 7.1). There is no absolute list: a package with a program and
    // without the links is refused, and one with no program has no value to give.
    let ld_env = library_path_env_or_refuse(&store, &tree, &ft.root, &man, &plan)?;

    stage("libraries resolved");
    // Private folders (0700), created before the sandbox closes the rest of the disk.
    let host_dirs = panpak_core::app_dirs(&space)?;
    host_dirs.create()?;
    let namespace_check = panpak_core::converted_start::has_namespace_check(&man, &entries);
    if namespace_check {
        turn_off_namespace_check(&host_dirs.cache);
    }
    // With the view the private home is mounted at the real home and the app sees its folders there; the environment of
    // the user is mounted into it. Without the view (or without a home folder to mount at) the old rules apply: the
    // environment is read from the real folders, found through the search paths and a generated `fonts.conf`.
    // The socket probe (a measurement) runs the app without the view, so it gets the folders as the host has them.
    let probing = std::env::var_os("PANPAK_SOCKET_PROBE").is_some_and(|v| !v.is_empty());
    let view_home = if view_usable && !probing {
        view_home()
    } else {
        None
    };
    let layered = view_home.is_some();
    if !layered {
        if let Err(e) = write_fonts_conf(&host_dirs) {
            eprintln!(
                "panpak: the fonts.conf of the app was not written: {}",
                panpak_core::err_text(&e)
            );
        }
    }
    // The folders as the app sees them.
    let app_dirs = match &view_home {
        Some(h) => host_dirs.seen_at(h),
        None => host_dirs.clone(),
    };
    let mut access = access_for(&man, &host_dirs, layered)?;
    if man.permissions.as_ref().is_some_and(|p| p.has_x11()) {
        access.x11_path = x11_path_display(&tree, &entries);
    }
    let granted = xdg_grants(&man, &store, installed_mode, &mut access)?;
    let _ = granted_dirs.set(granted_folders(&man, &granted, &access));
    if !granted.is_empty()
        || man
            .permissions
            .as_ref()
            .and_then(|p| p.xdg_dirs.as_ref())
            .is_some_and(|d| !d.is_empty())
    {
        if let Err(e) = write_user_dirs(&host_dirs, &granted) {
            eprintln!(
                "panpak: the user-dirs.dirs of the app was not written: {}",
                panpak_core::err_text(&e)
            );
        }
    }
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    // The file services of the system (permission `gvfs`): the sockets that `gvfsd` makes for the mounts are in a folder of the runtime folder, as for an app of Flatpak.
    // The names on the bus are the rule of the proxy (`panpak_core::dbus::rules`); here the folder is opened, and made first when the daemon has not (it starts on request).
    if man
        .permissions
        .as_ref()
        .is_some_and(|p| p.gvfs == Some(true))
    {
        if let Some(d) = runtime_dir
            .as_deref()
            .and_then(panpak_core::prepare_gvfsd_dir)
        {
            access.rw.push(d);
        }
        // The FUSE tree of GVfs (`$XDG_RUNTIME_DIR/gvfs`), as Flatpak gives it with `--filesystem=xdg-run/gvfs`: only when `gvfsd-fuse` has mounted it for the user and it answers; never made here.
        match runtime_dir.as_deref().map(panpak_core::gvfs_fuse_state) {
            Some(panpak_core::GvfsFuse::Ready(d)) => {
                access.mount_roots.push(d.clone());
                access.rw.push(d);
            }
            Some(panpak_core::GvfsFuse::NotAnswering) => {
                eprintln!("panpak: network locations can't be opened as files right now (the GVfs FUSE service isn't responding). The app starts without them.");
            }
            _ => {}
        }
    }
    // The folders the app can write, for the actor of the file dialog and of drags (a link in one of them is not followed): after the folders of GVfs,
    // which the app can write too.
    let _ = writable_roots.set(access.rw.clone());
    access.sockets = panpak_core::implied_sockets(
        man.permissions.as_ref(),
        runtime_dir.as_deref(),
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
    )
    .into_iter()
    .filter(|p| p.exists())
    .collect();
    // With `audio` in the view: the sound server of Panpak in place of the socket of the session (PANPAK-FORMAT.md §9.2, THREAT-MODEL.md KL-30).
    if in_view
        && man
            .permissions
            .as_ref()
            .is_some_and(|p| p.audio == Some(true))
    {
        if let Some(rt) = runtime_dir.as_deref() {
            set_sound(&mut access, rt, sound_server(rt, &space, &man.app.name));
        }
    }
    let (config_dirs, data_dirs) = panpak_core::xdg_search_dirs(
        std::env::var("XDG_CONFIG_DIRS").ok(),
        std::env::var("XDG_DATA_DIRS").ok(),
        !layered,
    )?;
    // Socket probe (measurement only, off unless asked): the log is opened before Landlock closes the disk.
    let probe_log = match std::env::var_os("PANPAK_SOCKET_PROBE").filter(|v| !v.is_empty()) {
        #[cfg(target_arch = "x86_64")]
        Some(path) => Some(probe::open_log(Path::new(&path))?),
        #[cfg(not(target_arch = "x86_64"))]
        Some(_) => bail!("PANPAK_SOCKET_PROBE is only available on x86-64"),
        None => None,
    };
    // The answer of `gsettings` is needed only when the environment of the app is complete. With the view that is after the Wayland
    // context, the D-Bus layer and the shared folders, which take about as long as the query: it is collected there (see
    // `enter_view`), so the wait overlaps their work. Without the view it is collected here.
    let (dark_theme, theme_query) = if view_usable {
        (None, theme_query)
    } else {
        (gtk_dark_theme(theme_query), None)
    };
    if !view_usable {
        stage("theme answered");
    }
    let launch = man.launch.as_ref();
    let mut launch_args = launch
        .and_then(|l| l.args.as_deref())
        .unwrap_or_default()
        .iter()
        .map(|a| app_dirs.expand(a))
        .collect::<Result<Vec<_>>>()?;
    launch_args.extend(own_sandbox_off.map(String::from));
    let launch_env = launch
        .and_then(|l| l.env.as_ref())
        .into_iter()
        .flatten()
        .map(|(k, v)| Ok((k.clone(), app_dirs.expand(v)?)))
        .collect::<Result<Vec<_>>>()?;

    // The `[env]` table of the manifest: variables that point the app at its own tree (PANPAK-FORMAT.md §3.1.6). Checked again here.
    let pkg_env = match &man.env {
        Some(env) => panpak_core::pkgenv::expand(env, &tree)?,
        None => Vec::new(),
    };
    // The data folder of the tree (`usr/share` of an AppImage) first, then the `[env]` list of the manifest in front of it (PANPAK-FORMAT.md §9.1).
    let data_dirs = panpak_core::with_tree_share(&tree, &data_dirs);
    let data_dirs = match pkg_env
        .iter()
        .find(|(k, _, before)| *before && k == "XDG_DATA_DIRS")
    {
        Some((_, v, _)) => format!("{v}:{data_dirs}"),
        None => data_dirs,
    };
    // The entry is checked through the tree before it is started (`is_elf`), whether the included loader runs it or not.
    let entry_elf = is_elf(&tree, Path::new(&man.app.entry), &man.app.id)?;
    let mut cmd = match &plan.loader {
        // Included glibc: all of user-space uses it, loader included.
        // BUT only if the entry is an ELF: a script passed to ld.so would die
        // with "invalid ELF header" (found with the GTK test: entry was a wrapper).
        Some(loader) if entry_elf => {
            let mut c = Command::new(loader);
            c.arg("--library-path").arg(&ld_path);
            c.arg(tree.join(&man.app.entry));
            c
        }
        _ => Command::new(tree.join(&man.app.entry)),
    };
    // XDG_RUNTIME_DIR stays as it is. In the view HOME is the real path and the app writes in its private home there;
    // without the view the private home is the home of the app.
    if !view_usable {
        cmd.env("HOME", &host_dirs.root);
    }
    // GVfs is reached only with the permission `gvfs` (the proxy refuses `org.gtk.vfs.*` otherwise): without it GIO is told to use the local files only, so that
    // its GVfs module does not open the session bus in every process of the app for a conversation that cannot succeed (PANPAK-FORMAT.md §3.1.5). Set before
    // the manifest's `[launch]` `env`, which may set the name itself (the `[env]` table cannot: its list does not hold it).
    if view_usable && panpak_core::gio_local_vfs(man.permissions.as_ref()) {
        cmd.env("GIO_USE_VFS", "local");
    }
    // With `audio` the view holds only the socket of the PulseAudio protocol: a client configuration of the user that names another server
    // would send the app past it (PANPAK-FORMAT.md §9.1). Set before `[launch]` `env`, like the name above.
    if view_usable {
        let sound = access
            .sound_dir
            .as_ref()
            .zip(runtime_dir.as_deref())
            .map(|(_, rt)| format!("unix:{}", rt.join(panpak_core::PULSE_SOCKET).display()));
        if let Some(v) = sound.or_else(|| {
            panpak_core::pulse_server(
                man.permissions.as_ref(),
                runtime_dir.as_deref(),
                &access.sockets,
            )
        }) {
            cmd.env("PULSE_SERVER", v);
        }
    }
    cmd.env("XDG_CONFIG_HOME", &app_dirs.config)
        .env("XDG_DATA_HOME", &app_dirs.data)
        .env("XDG_STATE_HOME", &app_dirs.state)
        .env("XDG_CACHE_HOME", &app_dirs.cache)
        .env("TMPDIR", &app_dirs.tmp)
        .env("SQLITE_TMPDIR", &app_dirs.tmp)
        .env("XDG_CONFIG_DIRS", config_dirs)
        .env("XDG_DATA_DIRS", data_dirs)
        .envs(
            pkg_env
                .iter()
                .filter(|(k, _, before)| !*before && k != "XDG_DATA_DIRS")
                .map(|(k, v, _)| (k, v)),
        )
        .envs(launch_env);
    hide_local_sockets(
        &mut cmd,
        panpak_core::allows_session_bus(man.permissions.as_ref()),
        panpak_core::allows_system_bus(man.permissions.as_ref()),
    );
    if let Some(theme) = dark_theme {
        cmd.env("GTK_THEME", theme);
    }
    let app_args = if layer_ok && installed_mode {
        share_start_files(
            app_args,
            &space,
            runtime_dir.as_deref(),
            roots_to_resolve(&access).as_slice(),
            open_file.as_ref().is_none_or(|(_, g)| g.write),
        )
    } else {
        app_args
    };
    // With the document portal served, the file the launcher names with `--panpak-open` is shared as a document with the other arguments (just above), so the older rule
    // of Landlock on the path of the host is not added: it would be a second, read-only grant to the same file, and a line on standard error that says so.
    let served = layer_ok && installed_mode && documents_served(runtime_dir.as_deref());
    if let Some(note) = served
        .then(|| open_flags_note(open_file.as_ref()))
        .flatten()
    {
        eprintln!("panpak: {note}");
    }
    let open_file = if served { None } else { open_file };
    cmd.args(&launch_args)
        .args(&app_args)
        .env("PANPAK_APP_ID", &man.app.id)
        .env_remove("PANPAK_SOCKET_PROBE")
        .env_remove(WITHOUT_OWN_SANDBOX);
    match (started_without, not_here) {
        (true, _) => cmd.env(OWN_SANDBOX_MARK, MARK_BY_YOU),
        (_, true) => cmd.env(OWN_SANDBOX_MARK, MARK_NOT_HERE),
        _ => cmd.env_remove(OWN_SANDBOX_MARK),
    };
    match &ld_env {
        Some(v) => cmd.env("LD_LIBRARY_PATH", v),
        None => cmd.env_remove("LD_LIBRARY_PATH"),
    };
    // Still "fallback" after `decide_x11`: this session has Wayland, and the app, its start script too, is not told of a display that it does not get.
    if man.permissions.as_ref().is_some_and(|p| p.x11_fallback()) {
        cmd.env_remove("DISPLAY").env_remove("XAUTHORITY");
    }
    // The environment of the start script, recorded once per version and used at the next starts instead of the script (PANPAK-FORMAT.md §7.5). Only for an
    // installed app in the view; a start with an option goes through the script (an option can make the script choose another program).
    // Nothing is read for a start with an option, nor for an entry that the signed index marks as an ELF program (most apps: no system call is added).
    if view_usable
        && installed_mode
        && !probing
        && panpak_core::envrecord::args_allow_record(&app_args)
        && entry_is_script(&entries, &man.app.entry, &tree)
    {
        let rec = EnvStart {
            store: &store,
            root: &hex(&ft.root),
            tree: &tree,
            man: &man,
            host_dirs: &host_dirs,
            home: view_home.clone(),
            runtime_dir: runtime_dir.as_deref(),
            plan: &plan,
            launch_args: &launch_args,
        };
        if let Some(acc) = recorded_environment(&rec, &cmd) {
            // Said at every start (the log of the start): what the record leaves out of what the script set (PANPAK-FORMAT.md §7.5).
            for (k, e) in &acc.left_out {
                eprintln!(
                    "panpak: the start script set {k} with a path outside the tree ({}); not taken",
                    e.escape_debug()
                );
            }
            cmd = command_from_record(&tree, &acc, &cmd, &launch_args, &app_args);
            stage("the recorded environment of the start script is used");
        }
    }
    // A converted app that keeps its own sandbox: its start script does not turn it off (PANPAK-FORMAT.md §9.10). A script that runs again at this start (no
    // record of its environment) still can.
    let qt_off = take_qt_switch(&man, &mut cmd);
    // The X11 app reaches the display by the path of its socket, with the scope of abstract sockets on (PANPAK-FORMAT.md §9).
    if let Some(d) = access.x11_path.as_ref().filter(|d| !d.is_empty()) {
        cmd.env("DISPLAY", d);
    }
    let open_arg = open_file.as_ref().map(|(p, w)| (p.as_path(), *w));
    #[cfg(target_arch = "x86_64")]
    if let Some(log) = probe_log {
        // The probe measures the sandbox as it is without the view. The app runs as a child and
        // this process stays as the supervisor.
        sandbox(&tree, &man, &access, allow_unfiltered, open_arg)?;
        window::release_start_lock();
        std::process::exit(probe::run(cmd, log)?);
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = probe_log;
    // Outer stub -> bubblewrap -> inner stub (Landlock) -> app. Without a usable bubblewrap the
    // stub applies Landlock itself and starts the app, as it always did.
    if view_usable {
        // Only with the view: its home folder is an empty tmpfs, so listing it shows nothing else.
        // Only a convenience (the home folder shows the granted folders when listed): without it the listing is empty.
        access.home_list = view_home.clone();
        let mut store_paths = plan.ld_path.clone();
        store_paths.extend(plan.loader.clone());
        store_paths.push(PathBuf::from(cmd.get_program()));
        // The compiled Python files of the tree (PANPAK-FORMAT.md §7.6): a folder of the store, read-only in the view, that the Python of the app finds
        // through PYTHONPYCACHEPREFIX. While it is not complete, one process in a sealed view fills it, in parallel with the app. Whether the tree has a
        // Python comes from the signed index, already in memory: an app without Python reads nothing; a start with a complete folder makes one `stat`.
        if installed_mode && !probing {
            match pyccache::state(
                &store,
                &hex(&ft.root),
                &tree,
                pyccache::python_in_index(&entries).as_deref(),
            ) {
                pyccache::State::Complete(dir) | pyccache::State::Stopped(dir) => {
                    cmd.env(pyccache::VAR, &dir);
                    access.ro.push(dir);
                }
                pyccache::State::Pending(dir, python) => {
                    cmd.env(pyccache::VAR, &dir);
                    access.ro.push(dir.clone());
                    // Only when this process stays while the app runs (it waits for the compile and writes the mark); a start that becomes bubblewrap itself
                    // would leave the lock and the mark behind.
                    let stays = exit_job(&pkg).is_some() || installed_panpak(&pkg).is_some();
                    if let Some(parts) = stays.then(|| view::Job::command_of(&cmd).ok()).flatten() {
                        let compile = pyccache::Compile {
                            store: &store,
                            root: &hex(&ft.root),
                            tree: &tree,
                            man: &man,
                            dir,
                            python,
                            store_paths: store_paths.clone(),
                            py_files: if pyccache::first_list(&store, &hex(&ft.root)).is_file() {
                                Vec::new()
                            } else {
                                pyccache::py_files(&entries)
                            },
                            env_set: parts.env_set,
                            env_remove: parts.env_remove,
                        };
                        if pyccache::start(compile) {
                            stage("compiled Python files: the compile was started");
                        }
                    }
                }
                pyccache::State::NoPython => {}
            }
        }
        let ctx = ViewStart {
            tree: &tree,
            man: &man,
            space: &space,
            access: &access,
            allow_unfiltered,
            open: open_file.as_ref(),
            runtime_dir: runtime_dir.as_deref(),
            early_lock: early.as_ref(),
            // The window of a question is no start of the app that a person made: nothing is counted, and nothing begins when it ends.
            exit_job: exit_job(&pkg).filter(|_| !question),
            watch: installed_panpak(&pkg).filter(|_| !question),
            store_paths,
            namespace_check,
            person_args: app_args.len(),
            qt_off,
            // One link of the farm read (and, only when it is the package's Enchant, the folders of the list): PANPAK-FORMAT.md §7.7.
            hidden: panpak_core::abi::hidden_system_dirs(&plan),
            dbus: std::cell::Cell::new(dbus_early),
            theme: std::cell::Cell::new(theme_query),
            window,
            store: &store,
        };
        stage("entering the view");
        enter_view(&ctx, &mut cmd)?;
    }
    sandbox(&tree, &man, &access, allow_unfiltered, open_arg)?;
    // Without the view this process becomes the app: the lock must go on to hold while the app runs.
    if let Some(f) = &early {
        // SAFETY: fcntl on a descriptor owned by `f`; the descriptor stays open across the exec.
        unsafe {
            let fl = libc::fcntl(f.as_raw_fd(), libc::F_GETFD);
            if fl >= 0 {
                libc::fcntl(f.as_raw_fd(), libc::F_SETFD, fl & !libc::FD_CLOEXEC);
            }
        }
    }
    // Without the view there is no network namespace to take the network away with, and Landlock only covers TCP: an app in protected mode (internet not
    // turned back on) gets no IP socket at all, so no datagram, no name lookup and no connection leaves it (its loopback goes too).
    exec_filtered(
        &mut cmd,
        &man,
        matches!(protected, None | Some(Protected::InternetBackOn)),
        None,
    )
}

/// What every start of an installed app looks at, in the view or outside.
fn installed_start_checks(
    man: &panpak_core::Manifest,
    store: &Path,
    state: &panpak_core::trust::State,
) -> Result<()> {
    // `[host]`: the display and the Landlock ABI can change from one session to the next, so they are looked at again (nothing else is: it was looked at when
    // the app was installed). An app installed with --force-host is not refused for them.
    start_host_check(man, state.forced_host)?;
    // An app from before the file of the owner (`owners`): written once, beside this start and never before it. Its data stay where they are. The same command
    // ends a change of the key that was stopped half way (two keys); it does nothing while an update is changing it.
    let panpak = store.join("bin/panpak");
    if (state.space.is_none() || state.roots.len() > 1)
        && std::env::var_os("PANPAK_NO_BACKGROUND").is_none()
        && panpak.exists()
        && (state.roots.len() > 1
            || panpak_core::owners::failures(store, &man.app.id) < panpak_core::owners::TRIES)
    {
        spawn_detached(&panpak, &["sync-owner", &man.app.id]);
    }
    Ok(())
}

/// Whether `pkg` is the version that the store names as the installed one, and not a record or a package started by its own path.
fn is_current(pkg: &Path, appdir: &Path) -> bool {
    let real = |p: &Path| p.parent().and_then(|d| fs::canonicalize(d).ok());
    let current = appdir.join("current");
    pkg.file_name() == current.file_name() && real(pkg).is_some_and(|p| Some(p) == real(&current))
}

/// The start outside the view, for the installed app to which the person gave full access (`direct`); it does not come back. Any other app comes back at once, and so does one
/// that got the yes and cannot start outside any more: it opens protected, and that is said. `app_args` is None for what the desktop added (`named`: a file or an address): it
/// is left out, and that is said too.
#[allow(clippy::too_many_arguments)] // what the start has read of the app so far
fn start_outside(
    man: &panpak_core::Manifest,
    store: &Path,
    pkg: &Path,
    root: &[u8; 32],
    raw_index: &[u8],
    named: bool,
    app_args: Option<&[String]>,
    state: &panpak_core::trust::State,
    lock: Option<&File>,
    theme: &mut Option<InterfaceQuery>,
) -> Result<()> {
    use panpak_core::fullaccess::{answer, asks, may_be_given, on_request, possible, Answer};
    let appdir = store.join("apps").join(&man.app.id);
    if !asks(man)
        || !is_current(pkg, &appdir)
        // A change of the key that was stopped half way: which key is the app's is not settled, so nobody has full access until it is.
        || state.roots.len() != 1
        || answer(&appdir, man) == Some(Answer::No)
    {
        return Ok(());
    }
    // Without the isolated view a package that is not converted does not start, whatever the person said (PANPAK-FORMAT.md §9.2): it is refused below.
    if man.origin.is_none() && !panpak_core::view_status().usable() {
        return Ok(());
    }
    let given = || matches!(answer(&appdir, man), Some(Answer::Yes(_)));
    // The question says that a no opens the app in the view: without the view only `panpak allow` answers.
    if !given() && !(may_be_given(man) && !on_request(man) && panpak_core::view_status().usable()) {
        return Ok(());
    }
    let tree = existing_tree(store, root)?;
    let (_, entries) = parse_index(raw_index)?;
    let under_t = panpak_core::interp::programs_in_tree(&tree, &entries);
    let pages = panpak_core::fullaccess::pages_protected(man, &entries);
    let can = possible(man, under_t, pages);
    if can && !given() {
        // Nobody answered yet: the person is asked, and the start waits. What was answered is read from the file; no answer is the view.
        let _ = Command::new(store.join("bin/panpak"))
            .args(["full-access-ask", &man.app.id])
            .status();
        // The question took time: a warning of the author, another key or another version that came meanwhile is for the next start.
        let now = panpak_core::trust::read_known(&appdir).ok().flatten();
        let same = |s: &panpak_core::trust::State| {
            s.roots == state.roots && s.floor_in_force() == state.floor_in_force()
        };
        if !now.as_ref().is_some_and(same) {
            return Ok(());
        }
    }
    if !given() {
        return Ok(());
    }
    if !can {
        // Without the view the app does not stay protected: §7.9 says what happens.
        if !panpak_core::view_status().usable() {
            return Ok(());
        }
        let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
        let text = panpak_core::i18n::tr(if possible(man, under_t, true) {
            panpak_core::messages::FULL_ACCESS_PAGES
        } else {
            panpak_core::messages::FULL_ACCESS_NOT_POSSIBLE
        });
        let say = |name: String| panpak_core::i18n::fill(&text, &[("name", name)]);
        eprintln!("panpak: {}", say(name.clone()));
        // Who opens it from the menu does not see that line.
        if !stderr_is_terminal() {
            panpak_core::fullaccess::tell_protected_once(&appdir, || {
                // The body may be read as markup.
                let body = say(panpak_core::droprule::clean_text(&name));
                panpak_core::chooserhost::notify(&name, &body)
            });
        }
        return Ok(());
    }
    installed_start_checks(man, store, state)?;
    refresh_menu_entry(store, &tree, man);
    identity_check(store, &man.app.id);
    // The entry is checked through the tree before it is started, as for a start in the view.
    is_elf(&tree, Path::new(&man.app.entry), &man.app.id)?;
    if app_args.is_none() && named {
        let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
        let text = panpak_core::i18n::tr(panpak_core::messages::FULL_ACCESS_NO_FILES);
        let say = |name: String| panpak_core::i18n::fill(&text, &[("name", name)]);
        eprintln!("panpak: {}", say(name.clone()));
        if !stderr_is_terminal() {
            let body = say(panpak_core::droprule::clean_text(&name));
            panpak_core::chooserhost::notify(&name, &body);
        }
    }
    let args = app_args.unwrap_or_default();
    let mut cmd = direct::command(man, &tree, &direct::own_dirs()?, args)?;
    cmd.env_remove(WITHOUT_OWN_SANDBOX)
        .env_remove("PANPAK_SOCKET_PROBE");
    // Only the view uses the answer: the two queries end here.
    drop(theme.take());
    stage("starting outside the view");
    // This process stays beside the app, so it would keep the lock as long as the app is open.
    window::release_start_lock();
    match direct::run(
        cmd,
        &direct::End {
            watch: installed_panpak(pkg),
            exit: exit_job(pkg),
            root: &hex(root),
            lock,
        },
    )? {}
}

/// Is the entry a script (not an ELF program)? From the signed index when the entry is a file of it (no system call); a link is followed on the disk.
fn entry_is_script(entries: &[Entry], entry: &str, tree: &Path) -> bool {
    match entries.iter().find(|e| e.path == Path::new(entry)) {
        Some(e) if matches!(e.kind, Kind::File { .. }) => !e.info.is_elf(),
        _ => !is_elf(tree, Path::new(entry), "").unwrap_or(true),
    }
}

/// What `recorded_environment` needs of the start.
struct EnvStart<'a> {
    store: &'a Path,
    root: &'a str,
    tree: &'a Path,
    man: &'a panpak_core::Manifest,
    host_dirs: &'a panpak_core::AppDirs,
    home: Option<PathBuf>,
    runtime_dir: Option<&'a Path>,
    plan: &'a panpak_core::abi::Plan,
    launch_args: &'a [String],
}

/// The environment of the start script of this version, when there is one to use: the record of the store (bound to the tree, the script, the session and
/// the language), or, at the first start of a version whose entry is a script, a probe that makes it. None: the script runs as before (no record, a record
/// that was refused, an entry that is a program). Never an error: a failure only means the start is the old one.
///
/// Two kinds of failure are kept apart. A refusal of what the script did (its environment, its programs, a library that only its `LD_LIBRARY_PATH`
/// gives) is kept for the version. A fault of the machine (no view, the time limit, the pipe) is counted: the next start probes again, and after
/// `MAX_FAILURES` in a row no new probe is made. `panpak doctor --fix` forgets both.
fn recorded_environment(r: &EnvStart, cmd: &Command) -> Option<panpak_core::envrecord::Accepted> {
    use panpak_core::envrecord::{self as er, Failures, Key, Record};
    let key = Key::of(r.root, r.man, r.tree, &|k| std::env::var(k).ok()).ok()?;
    let earlier = er::read(r.store, r.root).filter(|rec| rec.key == key);
    if let Some(rec) = &earlier {
        if rec.stops_probes() {
            return None;
        }
        if let Some(acc) = &rec.accepted {
            return Some(acc.clone()).filter(|a| {
                panpak_core::treefs::Tree::open(r.tree)
                    .is_ok_and(|t| t.is_file(Path::new(&a.program)))
            });
        }
    }
    let failed_before = earlier.and_then(|rec| rec.failed).map_or(0, |f| f.count);
    let refuse = |why: er::Refusal| {
        let detail = match (&why.var, &why.value) {
            (Some(k), Some(v)) => format!(" ({k} = {v})"),
            _ => String::new(),
        };
        eprintln!("panpak: the environment of the start script was not recorded: {}{detail}; the app starts the normal way", why.reason);
        let _ = er::write(
            r.store,
            &Record {
                version: er::RECORD_VERSION,
                key: key.clone(),
                accepted: None,
                refused: Some(why),
                failed: None,
            },
        );
        None
    };
    let fault = |what: String| {
        let count = failed_before + 1;
        let next = if count >= er::MAX_FAILURES {
            "no new probe is made for this version (`panpak doctor --fix` tries again)".to_string()
        } else {
            "the next start tries again".to_string()
        };
        eprintln!("panpak: the probe of the start script failed ({count} of {} in a row): {what}; the app starts the normal way, and {next}", er::MAX_FAILURES);
        let _ = er::write(
            r.store,
            &Record {
                version: er::RECORD_VERSION,
                key: key.clone(),
                accepted: None,
                refused: None,
                failed: Some(Failures {
                    count,
                    last: er::shown(&what),
                }),
            },
        );
        None
    };
    let programs = match panpak_core::modules::load_from_tree(r.tree, r.man) {
        Ok(Some(rep)) if !rep.programs.is_empty() => rep.programs,
        _ => {
            return refuse(er::Refusal {
                reason: "the package lists no program of the tree".into(),
                var: None,
                value: None,
            })
        }
    };
    let parts = view::Job::command_of(cmd).ok()?;
    // The environment the script starts with: this process's, with the changes of the command.
    let mut start: std::collections::BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    for k in &parts.env_remove {
        start.remove(k);
    }
    start.extend(parts.env_set.iter().cloned());
    let mut store_paths = r.plan.ld_path.clone();
    store_paths.extend(r.plan.loader.clone());
    stage("probe of the start script");
    let entry = r.tree.join(&r.man.app.entry);
    let probe = envprobe::Probe {
        tree: r.tree,
        man: r.man,
        programs: &programs,
        host_dirs: r.host_dirs,
        home: r.home.clone(),
        runtime_dir: r.runtime_dir,
        store_paths: &store_paths,
        entry: &entry,
        env_set: parts.env_set,
        env_remove: parts.env_remove,
        launch_args: r.launch_args,
    };
    let out = match envprobe::run(&probe) {
        Ok(o) => o,
        Err(e) => return fault(e),
    };
    stage("probe ended");
    let (started, seen) = er::split_start(&out.data);
    if !started {
        return fault(format!(
            "the isolated view of the probe was not made (bubblewrap ended with {})",
            out.status
        ));
    }
    let frames = match er::decode(seen) {
        Ok(f) => f,
        Err(e) => {
            return refuse(er::Refusal {
                reason: e,
                var: None,
                value: None,
            })
        }
    };
    let set: std::collections::BTreeSet<String> = programs.into_iter().collect();
    // The paths the recorder saw are those of the view of the probe (the tree below `HOME_MOUNTS` when the store is in the home, else at its real
    // path): the tree is compared by that path too.
    let real_tree = fs::canonicalize(r.tree).unwrap_or_else(|_| r.tree.to_path_buf());
    let acc = match er::validate_seen(
        &frames,
        &start,
        r.launch_args,
        &set,
        &out.tree_seen,
        &real_tree,
    ) {
        Ok(acc) => acc,
        Err(why) => return refuse(why),
    };
    // A script that set `LD_LIBRARY_PATH`: every library of the program must be the same with the library path of the runtime alone.
    if let Some(path) = frames
        .first()
        .and_then(|o| er::script_library_path(o, &start))
    {
        // The library path of the runtime as the program gets it: its own folder first when the plan says so (PANPAK-FORMAT.md §7.1), then the farm.
        let program = real_tree.join(&acc.program);
        let mut runtime_dirs: Vec<PathBuf> = Vec::new();
        if r.plan.own_folder_first {
            runtime_dirs.extend(program.parent().map(Path::to_path_buf));
        }
        runtime_dirs.extend(r.plan.ld_path.iter().cloned());
        // The script named the tree as the view of the probe showed it; the check reads the tree where the host has it.
        let path: String = path
            .split(':')
            .map(|d| match Path::new(d).strip_prefix(&out.tree_seen) {
                Ok(rest) => real_tree.join(rest).to_string_lossy().into_owned(),
                Err(_) => d.to_string(),
            })
            .collect::<Vec<_>>()
            .join(":");
        let checked = er::check_libraries(&program, &real_tree, &runtime_dirs, &path);
        stage("libraries checked without the library path of the start script");
        if let Err(why) = checked {
            return refuse(why);
        }
    }
    if let Err(e) = er::write(
        r.store,
        &Record {
            version: er::RECORD_VERSION,
            key,
            accepted: Some(acc.clone()),
            refused: None,
            failed: None,
        },
    ) {
        eprintln!(
            "panpak: the environment of the start script was not kept: {}",
            panpak_core::err_text(&e)
        );
    }
    Some(acc)
}

/// The command of a start that uses the record: the program the script ran, the arguments it put in front, then the fixed ones and the person's; the
/// environment the stub built (so its library path, never the script's), with the changes of the record on top.
fn command_from_record(
    tree: &Path,
    acc: &panpak_core::envrecord::Accepted,
    cmd: &Command,
    launch_args: &[String],
    app_args: &[String],
) -> Command {
    let mut c = Command::new(tree.join(&acc.program));
    c.args(&acc.args_prefix).args(launch_args).args(app_args);
    for (k, v) in cmd.get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    for name in panpak_core::envrecord::changed_names(acc) {
        let current: Option<std::ffi::OsString> =
            match cmd.get_envs().find(|(k, _)| *k == name.as_str()) {
                Some((_, v)) => v.map(|v| v.to_os_string()),
                None => std::env::var_os(&name),
            };
        match panpak_core::envrecord::applied_value(acc, &name, current.as_deref()) {
            Some(Some(v)) => {
                c.env(&name, v);
            }
            Some(None) => {
                c.env_remove(&name);
            }
            None => {}
        }
    }
    c
}

/// A package whose programs name their interpreter under `/t` cannot start without the isolated view: there is no `/t` outside it, and every such
/// program would end with "No such file or directory". Refused before anything of the app runs, in the words of the person (the details are in
/// `panpak doctor`). In the view nothing is read; without it the ELF files of the signed index are read (`interp::programs_in_tree`).
fn without_view_refused(
    man: &panpak_core::Manifest,
    tree: &Path,
    entries: &[Entry],
    in_view: bool,
) -> Result<()> {
    if in_view {
        return Ok(());
    }
    let n = panpak_core::interp::programs_in_tree(tree, entries);
    stage("programs under /t counted");
    if n == 0 {
        return Ok(());
    }
    Err(needs_view(man))
}

/// On a system without the isolated view only a package converted from an AppImage starts (its signed manifest has `[origin]`, PANPAK-FORMAT.md
/// §7.9 and §9.2): any other package is refused before any code of it runs (the package is verified and its tree is made first). The socket
/// probe, a measurement that the person turns on, is not a system without the view: it keeps its own rules.
fn not_converted_without_view_refused(
    man: &panpak_core::Manifest,
    view_usable: bool,
) -> Result<()> {
    if view_usable || man.origin.is_some() {
        return Ok(());
    }
    Err(needs_view(man))
}

/// A package converted from an AppImage on a system without the isolated view starts without isolation, only after the person allowed it
/// (PANPAK-FORMAT.md §7.9): the consent kept for the installed app (`appdir`, the file `outside` written by `panpak allow` or by a yes here), or a
/// yes to the question asked now on the terminal. Only a whole line that says yes is a yes; what was typed before the question is thrown away. A
/// start with no terminal and no consent is refused with what to do (PANPAK-E2011), and the person is told in a notification. A package that is
/// run from its file, not installed (no `appdir`), has nowhere to keep the answer: it asks at every start.
fn without_view_consent(
    man: &panpak_core::Manifest,
    appdir: Option<&Path>,
    view_usable: bool,
) -> Result<()> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    if view_usable || man.origin.is_none() {
        return Ok(());
    }
    if appdir.is_some_and(panpak_core::outside::is_allowed) {
        return Ok(());
    }
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    let vals = [("name", name.clone()), ("id", man.app.id.clone())];
    // SAFETY: isatty only looks at the descriptor.
    let stdin_terminal = unsafe { libc::isatty(0) == 1 };
    if !(stdin_terminal && stderr_is_terminal()) {
        return Err(coded(
            ErrorCode::E2011,
            fill(&tr(m::NO_VIEW_NOT_ASKED), &vals),
        ));
    }
    // What was typed before the question is not an answer to it. SAFETY: tcflush only drops the input that waits on the terminal.
    unsafe { libc::tcflush(0, libc::TCIFLUSH) };
    eprintln!("{}", fill(&tr(m::NO_VIEW_ASK), &vals));
    eprintln!("{}", tr(panpak_core::permissions::NO_VIEW_LINE));
    eprintln!("{}", tr(m::NO_VIEW_ASK_UNSIGNED));
    eprintln!("{}", tr(m::NO_VIEW_ASK_NO));
    eprint!("{} ", tr(m::NO_VIEW_ASK_PROMPT));
    let mut line = String::new();
    let yes = std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0)
        && panpak_core::i18n::is_yes(&line, true);
    if !yes {
        return Err(coded(
            ErrorCode::E2011,
            fill(&tr(m::NO_VIEW_REFUSED), &vals),
        ));
    }
    if let Some(dir) = appdir {
        panpak_core::outside::allow(dir)?;
        eprintln!("{}", fill(&tr(m::NO_VIEW_ALLOWED), &vals));
    }
    Ok(())
}

/// The refusal of a start that needs the isolated view (`PANPAK-E2009`, PANPAK-FORMAT.md §7.4), in the words of the person.
fn needs_view(man: &panpak_core::Manifest) -> anyhow::Error {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    if man.app.id == panpak_core::panpakapp::ID {
        return coded(ErrorCode::E2009, tr(m::START_WINDOW_NEEDS_VIEW));
    }
    coded(
        ErrorCode::E2009,
        fill(&tr(m::START_NEEDS_VIEW), &[("name", name)]),
    )
}

/// The variable with which the outer stub starts itself again after "Start without protection" (PANPAK-FORMAT.md §9.10). It is never passed to the app.
const WITHOUT_OWN_SANDBOX: &str = "PANPAK_WITHOUT_OWN_SANDBOX";
/// Whether this start came with `WITHOUT_OWN_SANDBOX`, read by `main` before anything else.
static ASKED_WITHOUT_OWN_SANDBOX: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
/// Whether the arguments of this start were added by the desktop (`fullaccess::FROM_DESKTOP_ENV`), read by `main` before anything else.
static FROM_DESKTOP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
/// The mark in the environment of an app started without its own sandbox, for `inspect`.
use panpak_core::inner_sandbox::{MARK as OWN_SANDBOX_MARK, MARK_BY_YOU, MARK_NOT_HERE};

/// The variables of the app that go to `bwrap` too: the id of the app and the mark of a start without protection. `inspect` reads them in the
/// init of the view, since an app may rewrite the area of its own environment (Chromium does, for its process title).
fn view_env(app_env: &[(String, String)]) -> Vec<(String, String)> {
    app_env
        .iter()
        .filter(|(k, _)| k == "PANPAK_APP_ID" || k == OWN_SANDBOX_MARK)
        .cloned()
        .collect()
}

/// What the outer stub does after the verification closed the view: the window ("Cancel", the default, and "Start without protection") through the `panpak`
/// of the store; on the second button, this stub again with the same arguments and `WITHOUT_OWN_SANDBOX`, for that start only. Without the `panpak` of the
/// store (a package that is not installed) only the text of the window, on the terminal, and the start ends.
fn own_sandbox_not_on(
    man: &panpak_core::Manifest,
    watch: Option<(PathBuf, String)>,
) -> Box<dyn FnOnce(&str)> {
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    Box::new(move |why: &str| {
        use panpak_core::i18n::{fill, tr};
        if panpak_core::debug_enabled() {
            eprintln!("panpak: debug: own sandbox not on: {why}");
        }
        let answer = watch.as_ref().and_then(|(panpak, id)| {
            Command::new(panpak)
                .args(["own-sandbox-ask", id])
                .stdin(std::process::Stdio::null())
                .status()
                .ok()?
                .code()
        });
        if answer == Some(0) {
            start_again_without_own_sandbox()
        }
        eprintln!(
            "panpak: {}",
            fill(&tr(own_sandbox_closed(answer)), &[("name", name)])
        );
        std::process::exit(1)
    })
}

/// What the terminal says of a browser that stays closed, by the status of `own-sandbox-ask`: the text of the window when the person saw it (1), else that Panpak
/// closed the app (2, or no `panpak` to ask with).
fn own_sandbox_closed(answer: Option<i32>) -> &'static str {
    if answer == Some(1) {
        panpak_core::messages::OWN_SANDBOX_NOT_ACTIVE
    } else {
        panpak_core::messages::OWN_SANDBOX_CLOSED_BY_PANPAK
    }
}

/// This stub again with the same arguments and `WITHOUT_OWN_SANDBOX`, for that start only ("Start without protection").
fn start_again_without_own_sandbox() -> ! {
    let mut args = std::env::args_os();
    let arg0 = args.next().unwrap_or_default();
    let mut cmd = Command::new("/proc/self/exe");
    cmd.arg0(arg0).args(args).env(WITHOUT_OWN_SANDBOX, "1");
    if FROM_DESKTOP.get() == Some(&true) {
        cmd.env(panpak_core::fullaccess::FROM_DESKTOP_ENV, "1");
    }
    let err = cmd.exec();
    eprintln!("panpak: cannot start again: {err}");
    std::process::exit(1);
}

/// Before the start of an app with its own sandbox in the view, where AppArmor restricts user namespaces and the sandbox helper is not usable
/// (rows 2 and 3 of the table of PANPAK-FORMAT.md §9.10): the variant of the dialog of the system permission, through the `panpak` of the store.
/// "Allow" gives the permission with one password and the start goes on through the sandbox helper; "Start without protection" starts this
/// stub again for that start only; a closed window, a password not given or a step that failed end the start. A package that is not installed,
/// or a `panpak` that does not know the dialog, is not asked: the start goes on, and fails as before.
fn own_sandbox_permission(man: &panpak_core::Manifest, pkg: &Path, in_view: bool) {
    if !in_view
        || verified_profile(man).is_none()
        || ASKED_WITHOUT_OWN_SANDBOX.get().copied().unwrap_or(false)
        || !own_sandbox_needs_permission()
    {
        return;
    }
    let Some((panpak, id)) = installed_panpak(pkg) else {
        return;
    };
    stage("own sandbox: asking for the system permission");
    // The terminal says it too: without a window (no display, no tool) or with the window closed the start ends after this line. Where the sandbox helper is not
    // beside that `panpak` the permission is not what is missing, and `panpak` says it.
    if panpak_core::helper_state() != panpak_core::HelperState::Missing
        || panpak_core::helper_beside(&panpak).is_some()
    {
        use panpak_core::{
            i18n::{fill, tr},
            messages as m,
        };
        let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
        eprintln!(
            "panpak: {}",
            fill(&tr(m::OWN_SANDBOX_PERMISSION_TITLE), &[("name", name)])
        );
    }
    let answer = Command::new(&panpak)
        .args(["own-sandbox-allow", &id])
        .stdin(std::process::Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code());
    match answer {
        Some(0) => stage("own sandbox: the system permission was given"),
        Some(3) => start_again_without_own_sandbox(),
        Some(4) => std::process::exit(1),
        _ => {}
    }
}

/// Whether AppArmor restricts user namespaces and the sandbox helper is not usable: an app cannot have its own sandbox in the view.
fn own_sandbox_needs_permission() -> bool {
    panpak_core::userns_restricted()
        && panpak_core::helper_state() != panpak_core::HelperState::Usable
}

/// The variable that turns the sandbox of the web engine of Qt off. The start script of a conversion may set it (Whatsie).
const QT_SANDBOX_OFF: &str = "QTWEBENGINE_DISABLE_SANDBOX";

/// A converted app that goes on where its own sandbox cannot come on (`inner_sandbox::goes_on`): without the view, or without the permission of the
/// system, this start is the one of its author, as for an app without the permission. Returns the argument to add.
fn own_sandbox_left_out(
    man: &mut panpak_core::Manifest,
    in_view: bool,
    needs_permission: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if !panpak_core::inner_sandbox::goes_on(man) || (in_view && !needs_permission()) {
        return None;
    }
    let off = author_switch(man);
    panpak_core::inner_sandbox::leave_out(man);
    stage("own sandbox: not available here, started as without it");
    off
}

/// The switch that the author of a converted app had put in its start and `convert` took away.
fn author_switch(man: &panpak_core::Manifest) -> Option<&'static str> {
    use panpak_core::inner_sandbox::{of, otherwise, Else};
    (otherwise(man) == Some(Else::NoSandbox))
        .then(|| of(man).map(|p| p.pages.off))
        .flatten()
}

/// Takes `QT_SANDBOX_OFF` out of the environment of a converted app that has its own sandbox at this start, and returns it.
fn take_qt_switch(man: &panpak_core::Manifest, cmd: &mut Command) -> Option<(String, String)> {
    panpak_core::inner_sandbox::otherwise(man)?;
    let set = cmd.get_envs().find(|(k, _)| *k == QT_SANDBOX_OFF);
    let value = match set {
        Some((_, v)) => v.map(|v| v.to_os_string()),
        None => std::env::var_os(QT_SANDBOX_OFF),
    };
    cmd.env_remove(QT_SANDBOX_OFF);
    Some((QT_SANDBOX_OFF.to_string(), value?.into_string().ok()?))
}

/// The profile that the outer stub verifies, and for which it asks for the permission of the system. An app that goes on without its own sandbox is never closed
/// nor asked.
fn verified_profile(
    man: &panpak_core::Manifest,
) -> Option<&'static panpak_core::inner_sandbox::Profile> {
    panpak_core::inner_sandbox::of(man).filter(|_| !panpak_core::inner_sandbox::goes_on(man))
}

/// What the inner stub puts back when no user namespace can be made in the view: the start of the author. `person_args`: how many arguments at the end
/// are the person's; `env`: the variable of Qt that the outer stub took away.
fn own_else(
    man: &panpak_core::Manifest,
    args: usize,
    person_args: usize,
    env: Option<&(String, String)>,
) -> Option<view::OwnElse> {
    panpak_core::inner_sandbox::goes_on(man).then(|| view::OwnElse {
        at: args.saturating_sub(person_args),
        arg: author_switch(man).map(String::from),
        env: env.cloned(),
    })
}

/// A start after "Start without protection" (`WITHOUT_OWN_SANDBOX` is 1): for this start the app has no profile (no shape, no right on `/proc`: the filter and the
/// Landlock rules of an app without `inner_sandbox`, the view whole), and it gets the argument that turns its own sandbox off. Returns that argument, or None for
/// a start as usual (the variable is ignored for an app without a profile).
fn without_own_sandbox(man: &mut panpak_core::Manifest) -> Option<&'static str> {
    without_own_sandbox_if(
        ASKED_WITHOUT_OWN_SANDBOX.get().copied().unwrap_or(false),
        man,
    )
}

fn without_own_sandbox_if(asked: bool, man: &mut panpak_core::Manifest) -> Option<&'static str> {
    let profile = panpak_core::inner_sandbox::of(man)?;
    if !asked {
        return None;
    }
    panpak_core::inner_sandbox::leave_out(man);
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    let name: String = man.app.name.chars().filter(|c| !c.is_control()).collect();
    eprintln!(
        "panpak: {}",
        fill(&tr(m::OWN_SANDBOX_STARTED_WITHOUT), &[("name", name)])
    );
    Some(profile.pages.off)
}

/// An app with its own sandbox (`inner_sandbox`, PANPAK-FORMAT.md §9.10) never starts without the isolated view: there the permission would open
/// nothing, and the filter and the Landlock rules would be those of every app. A converted app that is no browser goes on without it (`own_sandbox_left_out`).
fn own_sandbox_without_view_refused(man: &panpak_core::Manifest, in_view: bool) -> Result<()> {
    if in_view
        || panpak_core::inner_sandbox::of(man).is_none()
        || panpak_core::inner_sandbox::goes_on(man)
    {
        return Ok(());
    }
    Err(needs_view(man))
}

/// The last step before the app: the seccomp filter, then the exec. Nothing may come between the two, and every
/// path that starts an app goes through here (for a converted app with a process above it, `stay_above` has the filter already and starts the app itself), so the filter (and `no_new_privs`) is in place for the app and
/// for everything it runs. `profile` (the shapes of the app's own sandbox) is given only by the inner stub, in the view. Does not return on success.
fn exec_filtered(
    cmd: &mut Command,
    man: &panpak_core::Manifest,
    inet: bool,
    profile: Option<&'static panpak_core::inner_sandbox::Profile>,
) -> Result<()> {
    panpak_core::seccomp::install_for(has_devices(man), inet, profile)?;
    stage("seccomp installed, executing the app");
    let err = cmd.exec(); // Replaces the process.
    bail!("exec failed: {err}")
}

fn has_devices(man: &panpak_core::Manifest) -> bool {
    man.permissions
        .as_ref()
        .is_some_and(|p| p.devices.as_ref().is_some_and(|d| !d.is_empty()))
}

/// See `converted_start::turn_off_namespace_check`. A failure is said and the app starts all the same.
fn turn_off_namespace_check(cache: &Path) {
    if let Err(e) = panpak_core::converted_start::turn_off_namespace_check(cache) {
        eprintln!(
            "panpak: the check for user namespaces of the start script was not turned off: {e}"
        );
    }
}

/// What `enter_view` needs from `real_main`.
struct ViewStart<'a> {
    tree: &'a Path,
    man: &'a panpak_core::Manifest,
    /// Whose folders and names this start uses (PANPAK-FORMAT.md section 6.11).
    space: &'a Space,
    access: &'a Access,
    allow_unfiltered: bool,
    open: Option<&'a (PathBuf, OpenGrant)>,
    runtime_dir: Option<&'a Path>,
    /// The shared lock taken at the start of an installed app (see `start_lock`).
    early_lock: Option<&'a File>,
    /// The work to do when the last copy of the app ends: the `panpak` of the store and the app id (None for a package that is not installed, or when `PANPAK_NO_BACKGROUND` is set).
    exit_job: Option<(PathBuf, String)>,
    /// The `panpak` of the store and the id of an installed app: its starts are counted.
    watch: Option<(PathBuf, String)>,
    /// The start scripts have the check of `converted_start::has_namespace_check`.
    namespace_check: bool,
    /// How many arguments at the end of the command are the person's.
    person_args: usize,
    /// The variable of the start script that turns the sandbox of Qt off, taken away for this start.
    qt_off: Option<(String, String)>,
    /// What the inner stub and the app read from the store: library folders and the loader.
    store_paths: Vec<PathBuf>,
    /// Folders of the system that the view shows empty (`abi::hidden_system_dirs`, read from the farm).
    hidden: Vec<PathBuf>,
    /// The D-Bus layer, being built on another thread since the package was verified (see `dbus_layer`).
    dbus: std::cell::Cell<Option<Result<dbus_layer::Layer>>>,
    /// The `gsettings` query for the dark-theme hint, collected as late as the job allows.
    theme: std::cell::Cell<Option<InterfaceQuery>>,
    /// For the app with the id of the window of Panpak: why it has no channel, or `None` inside when it is the window and gets one.
    window: Option<Option<&'static str>>,
    store: &'a Path,
}

/// Start the app in the isolated view: build the job for the inner stub and replace this
/// process with `bwrap`. Returns only on error.
/// The relative `LD_LIBRARY_PATH` of an app whose package has the links of `panpak_core::libpath` (the one in the root of the
/// tree is the mark), or `None` for a package without them (one with no program: `pack` makes the links for every folder with a program). Before it is used the farm link of the tree is checked: with a
/// farm that cannot be reached the loader would skip the entry and the app would start with other libraries than the ones
/// chosen, with no message.
fn library_path_env(
    store: &Path,
    tree: &Path,
    root: &[u8; 32],
    man: &panpak_core::Manifest,
    plan: &panpak_core::abi::Plan,
) -> Result<Option<std::ffi::OsString>> {
    use panpak_core::libpath;
    let mark = tree.join(libpath::link_name(&man.app.id));
    if !fs::symlink_metadata(&mark).is_ok_and(|m| m.file_type().is_symlink()) {
        return Ok(None);
    }
    let farm = store.join("farms").join(hex(root));
    check_farm(tree, &farm, &hex(root))?;
    Ok(Some(libpath::env_value(
        &man.app.id,
        tree,
        &farm,
        &plan.ld_path,
        plan.own_folder_first,
    )?))
}

/// `library_path_env`, and the refusal of a program without the links: with no mark and an entry that is an ELF program there is no
/// library path to give (the absolute list of earlier versions is gone), so the package is refused and told to be made again.
fn library_path_env_or_refuse(
    store: &Path,
    tree: &Path,
    root: &[u8; 32],
    man: &panpak_core::Manifest,
    plan: &panpak_core::abi::Plan,
) -> Result<Option<std::ffi::OsString>> {
    let v = library_path_env(store, tree, root, man, plan)?;
    if v.is_none() && is_elf(tree, Path::new(&man.app.entry), &man.app.id)? {
        return Err(panpak_core::libpath::no_links_error());
    }
    Ok(v)
}

/// The farm of a tree is `<store>/farms/<root>`, reached through `<tree>/.farm`. Anything else (the link gone or changed, the
/// farm folder gone or a link) stops the start with a message that says what to do.
fn check_farm(tree: &Path, farm: &Path, root_hex: &str) -> Result<()> {
    let link = tree.join(panpak_core::libpath::FARM_LINK);
    let want = panpak_core::libpath::farm_target(root_hex);
    let have = fs::read_link(&link)
        .ok()
        .map(|t| t.to_string_lossy().into_owned());
    let farm_ok = fs::symlink_metadata(farm).is_ok_and(|m| m.is_dir());
    ensure_code!(
        have.as_deref() == Some(want.as_str()) && farm_ok,
        ErrorCode::E2006,
        "the library folder of the app cannot be reached: {} should point to {want} ({}), and {} should be a folder ({}); the app would start with other libraries than the ones chosen. Remove the folder {} (it is made again at the next start) and start the app again",
        link.display(),
        match &have { Some(t) => format!("it points to {t}"), None => "it is missing".to_string() },
        farm.display(),
        if farm_ok { "it is" } else { "it is not" },
        tree.display()
    );
    Ok(())
}

fn enter_view(ctx: &ViewStart, cmd: &mut Command) -> Result<()> {
    let perms = ctx.man.permissions.as_ref();
    let x11 = perms.is_some_and(|p| p.has_x11());
    // `/tmp` of the view is memory: the folder of the app in the system's /dev/shm, or a tmpfs of this copy with a cap. TMPDIR is the folder
    // for large temporary files, on disk, outside the cache of the app (`AppDirs::view_tmp`), at `/var/tmp` in the view: `real_main` set it
    // from the folders as the view shows them.
    // Sockets: the ones the manifest lists and the ones every app gets. Only existing ones.
    let mut sockets = Vec::new();
    for s in perms
        .and_then(|p| p.sockets_allow.as_ref())
        .into_iter()
        .flatten()
    {
        // The PulseAudio socket of the session listed by the manifest: the app has the sound server of Panpak at that place instead.
        if no_session_sound(ctx.access) && panpak_core::is_pulse_socket(s) {
            continue;
        }
        let path = panpak_core::expand_socket_path(s)?;
        // Only a socket itself is put in the view (PANPAK-FORMAT.md §9.2).
        if panpak_core::is_socket_path(&path) {
            sockets.push(path);
        } else if path.symlink_metadata().is_ok() {
            eprintln!(
                "panpak: {s} is not a socket (a folder, a link or a file), left out of the view"
            );
        }
    }
    // The Wayland socket of the app: a socket of its own that the compositor knows as sandboxed, when it can.
    let wayland = wayland_context(ctx);
    stage("Wayland context");
    sockets.extend(
        ctx.access
            .sockets
            .iter()
            .filter(|s| wayland.as_ref().is_none_or(|w| **s != w.display))
            .cloned(),
    );
    // Name resolution. An app with network gets the folders in `/run` of the resolver and of `/etc/resolv.conf`; an app without network only the
    // file that `/etc/resolv.conf` leads to, never the folder of systemd-resolved: that folder holds the socket of the resolver, which looks names
    // up for whoever connects, and below Landlock V9 only the view keeps a socket by path away (THREAT-MODEL.md §3, the network).
    let mut ro_run_dirs = Vec::new();
    if panpak_core::network_requested(perms) {
        for d in [
            Some(PathBuf::from("/run/systemd/resolve")),
            panpak_core::resolv_conf_run_dir(),
        ]
        .into_iter()
        .flatten()
        {
            if d.is_dir() {
                ro_run_dirs.push(d);
            }
        }
    } else if let Some(f) = fs::canonicalize("/etc/resolv.conf")
        .ok()
        .filter(|f| f.starts_with("/run") && f.is_file())
    {
        ro_run_dirs.push(f);
    }
    let runtime_text = ctx
        .runtime_dir
        .and_then(Path::to_str)
        .filter(|t| {
            t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        })
        .map(str::to_string);
    let display = std::env::var("DISPLAY").ok();
    let x11_sockets: Vec<PathBuf> = if x11 {
        view::x11_socket(display.as_deref()).into_iter().collect()
    } else {
        Vec::new()
    };
    // The home folder is an empty tmpfs in the view. Put back only what the app and the inner stub
    // need: the tree, the library folders and the loader of the store, the stub, the private
    // folders and `rw` home paths, the settings Landlock allows to read, the files of `panpak open`
    // and, with X11, the Xauthority file. Paths outside the home folder are mounted too, unless they are in the system folders.
    let home = view_home();
    // The private home of the app (its folders on the host), mounted at the real home. Without a home folder to mount
    // at, or without folders of the app, the view is the old one.
    let app_dirs = match panpak_core::app_dirs(ctx.space) {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("panpak: WARNING: app folders unavailable ({}); no shared /tmp, no stale lock search", panpak_core::err_text(&e));
            None
        }
    };
    let private = home
        .as_ref()
        .zip(app_dirs.as_ref())
        .map(|(h, d)| (h.clone(), d.clone()));
    let in_home = |p: &Path| home.as_ref().is_some_and(|h| p.starts_with(h));
    let real = |p: &Path| {
        if ctx.access.mount_roots.iter().any(|m| m == p) {
            p.to_path_buf()
        } else {
            fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
        }
    };
    let stub = std::env::current_exe().context("path of the stub")?;
    let mut ro_wanted: Vec<PathBuf> = vec![ctx.tree.to_path_buf(), stub.clone()];
    // A path of the store below the tree (the program, an included loader, a folder of libraries) is already in the view with the tree. It is
    // not resolved on the host: a link on its way that led out of the tree would make the view show a path of the host.
    ro_wanted.extend(
        ctx.store_paths
            .iter()
            .filter(|p| !p.starts_with(ctx.tree))
            .cloned(),
    );
    ro_wanted.extend(ctx.access.ro.iter().cloned());
    let mut xauthority = None;
    if x11 {
        xauthority = std::env::var_os("XAUTHORITY")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".Xauthority")))
            .filter(|p| p.is_file());
        ro_wanted.extend(xauthority.clone());
    }
    // The two roots of the app are the home and its cache in the view (`PrivateHome`), not binds at their own paths. A
    // folder that holds the home is never mounted: it would show the real home over the private one.
    let is_root = |p: &Path| {
        private
            .as_ref()
            .is_some_and(|(_, d)| d.roots().contains(&p))
    };
    let covers_home = |p: &Path| private.as_ref().is_some_and(|(h, _)| h.starts_with(p));
    let mut binds: Vec<view::Bind> = ctx
        .access
        .rw
        .iter()
        .filter(|p| !is_root(p))
        .map(|p| view::Bind {
            path: real(p),
            rw: true,
        })
        .filter(|b| !covers_home(&b.path))
        .collect();
    if let Some((path, grant)) = ctx.open {
        // The file that the view mounts by its path (no document portal), or its folder with `--panpak-open-rename`, as it is mounted: never in or
        // holding the folders that Panpak keeps for the apps, never a place that the view makes of its own, never below a folder that the app
        // writes (THREAT-MODEL.md, "Mount points of the view").
        let bound = if grant.rename {
            view::existing_parent(path).map(|p| real(&p))
        } else {
            Some(real(path))
        };
        if let Some(why) = bound.as_deref().and_then(|b| {
            view::open_mount_refusal(b, &panpak_core::private_roots(), ctx.runtime_dir)
        }) {
            bail_code!(ErrorCode::E5001, "refused: {why}");
        }
        // The file is writable in the view only if the grant lets the app write it. The place mounted is the one checked above, for reading
        // too (not resolved again with the other read-only paths below).
        if grant.rename {
            binds.extend(
                bound
                    .map(|path| view::Bind { path, rw: true })
                    .filter(|b| !covers_home(&b.path)),
            );
        } else if grant.write {
            binds.extend(bound.map(|path| view::Bind { path, rw: true }));
        } else {
            binds.extend(
                bound
                    .filter(|p| {
                        p.exists()
                            && (in_home(p)
                                || ctx.runtime_dir.is_some_and(|rt| p.starts_with(rt))
                                || !view::in_system_view(p))
                    })
                    .map(|path| view::Bind { path, rw: false }),
            );
        }
    }
    for p in ro_wanted {
        let p = real(&p);
        // Read-only paths in the system folders of the view are visible as they are; any other is mounted.
        if p.exists()
            && (in_home(&p)
                || ctx.runtime_dir.is_some_and(|rt| p.starts_with(rt))
                || !view::in_system_view(&p))
        {
            binds.push(view::Bind { path: p, rw: false });
        }
    }
    let binds = view::merge_binds(binds);
    // The folder of the compiled Python files is given read-only, by a bind: when it is not bound (it went away between the start's decision and now),
    // the variable goes too, so that the Python of the app never writes `.pyc` files under that path in its private home (PANPAK-FORMAT.md §7.6).
    if let Some(dir) = cmd
        .get_envs()
        .find(|(k, _)| *k == pyccache::VAR)
        .and_then(|(_, v)| v.map(PathBuf::from))
    {
        if !pyccache::bound_read_only(&real(&dir), &binds) {
            cmd.env_remove(pyccache::VAR);
        }
    }
    let (mut mounts, opener_server) = open_channel(ctx, cmd, &stub, runtime_text.as_deref());
    // The filtered session bus, when this system can give it. Before the sockets and the job are
    // fixed: it adds mounts, variables and one path Landlock must allow.
    let dbus = ctx.dbus.take().and_then(|r| match r {
        Ok(l) => Some(l),
        Err(e) => {
            if e.downcast_ref::<dbus_layer::Quiet>().is_none() {
                eprintln!(
                    "panpak: WARNING: no D-Bus for the app (portals, notifications): {}",
                    panpak_core::err_text(&e)
                );
            }
            None
        }
    });
    stage("D-Bus layer");
    let mut symlinks = Vec::new();
    if let Some(w) = &wayland {
        mounts.push(view::Mount {
            src: w.listener.path.clone(),
            dest: w.display.clone(),
            rw: true,
        });
    }
    if let Some(l) = &dbus {
        mounts.extend(l.mounts.iter().cloned());
        symlinks.extend(l.symlinks.iter().cloned());
        for (k, v) in &l.env {
            cmd.env(k, v);
        }
    }
    // The folder of the socket of the sound server of Panpak, read-only, where the client library looks for the socket (PANPAK-FORMAT.md §9.2). Its
    // configuration and its pid file are in another folder, which the view does not show.
    // Where the server lets its clients load modules, or its version is not known, the folder of the filter of this copy is there instead.
    let ours = ctx.access.sound_dir.as_ref().zip(ctx.runtime_dir);
    let mut sound_filter = ours
        .filter(|(d, _)| panpak_core::soundserver::needs_filter(&d.join("native")))
        .map(|(_, rt)| panpak_core::stalelocks::app_runtime_dir(rt, ctx.space))
        .map(|d| soundfilter::SoundFilter::new(d.join(format!("snd-{}", std::process::id()))));
    let sound_dir = ours.map(|(d, rt)| {
        let src = sound_filter.as_ref().map_or(d, |f| &f.dir);
        (src.clone(), rt.join("pulse"))
    });
    // A folder of the filter that could not be made is not mounted: the app starts, without sound.
    if let Some((src, dest)) = sound_dir.as_ref().filter(|(src, _)| src.is_dir()) {
        mounts.push(view::Mount::ro(src.clone(), dest.clone()));
    }
    // /tmp, /dev/shm and TMPDIR are shared by the copies of this app that run together, and by no other app. /tmp only in the
    // system's /dev/shm: without it each copy keeps a tmpfs of its own, never a folder of the small runtime folder.
    // A copy that is not alone and waited too long for the lock to come back stops (`PANPAK-E2012`): with private folders it would run
    // with no lock, unseen by `remove` and by the other copies.
    let shared = match ctx.runtime_dir.zip(app_dirs.as_ref()) {
        None => None,
        // There is no other copy of the window of a question: the ones that bubblewrap makes end with it.
        _ if panpak_core::question::is_one() => None,
        Some((rt, dirs)) => match sharedtmp::prepare(
            &panpak_core::stalelocks::app_runtime_dir(rt, ctx.space),
            &dirs.view_tmp,
            &sharedtmp::system_shm(ctx.space).unwrap_or_else(|| {
                panpak_core::stalelocks::app_runtime_dir(rt, ctx.space).join("shm")
            }),
            sharedtmp::system_tmp(ctx.space).as_deref(),
            &panpak_core::stalelocks::in_use_marker(dirs),
            ctx.early_lock.as_ref().and_then(|f| f.try_clone().ok()),
            // A copy that a runtime before the short folder name started (an update of Panpak while the app runs) uses the same /dev/shm,
            // lock files and mark "in use".
            panpak_core::stalelocks::old_copies_lock_path(rt, ctx.space)
                .ok()
                .as_deref(),
        ) {
            Ok(s) => Some(s),
            Err(e) if e.is::<sharedtmp::LockBusy>() => return Err(lock_busy(e)),
            Err(e) => {
                eprintln!(
                    "panpak: shared /tmp and /dev/shm off, using private ones: {}",
                    panpak_core::err_text(&e)
                );
                None
            }
        },
    };
    // No other copy is alive and the last run did not end normally (it was killed, or the machine went
    // down): lock files it left hold process ids of a view that no longer exists, and the new view starts
    // counting again. After a normal end there is nothing to look for.
    if let (Some(_), Some(dirs)) = (shared.as_ref().filter(|s| s.stale), app_dirs.as_ref()) {
        let roots = panpak_core::stalelocks::roots_of(dirs);
        for gone in
            panpak_core::stalelocks::remove(&roots.iter().map(PathBuf::as_path).collect::<Vec<_>>())
        {
            eprintln!("panpak: removed a stale lock file: {}", gone.display());
        }
    }
    // The first copy that starts on another tree than the one the cache was made on (an update, a rollback) empties the cache: a file of the new tree may have an
    // older time than the cache that was made from the old one, and some caches (ksycoca, the icon caches) only look for files that are newer (PANPAK-FORMAT.md section 6.9).
    if let (Some(_), Some(dirs)) = (shared.as_ref().filter(|s| s.alone), app_dirs.as_ref()) {
        if let Some(tree) = ctx.tree.file_name().and_then(|n| n.to_str()) {
            if let Err(e) = panpak_core::cachewipe::at_start(&dirs.cache, tree) {
                eprintln!(
                    "panpak: the cache of the app was not emptied: {}",
                    panpak_core::err_text(&e)
                );
            }
            if ctx.namespace_check {
                turn_off_namespace_check(&dirs.cache);
            }
        }
    }
    // The private folders searched for stale locks when the last copy ends.
    let end_roots: Vec<PathBuf> = app_dirs
        .as_ref()
        .map(|d| panpak_core::stalelocks::roots_of(d).to_vec())
        .unwrap_or_default();
    // The permission exec_written, and the start: an app that ends with an error after it wrote a program file gets a line in the log.
    let exec_written = ctx
        .man
        .permissions
        .as_ref()
        .and_then(|p| p.exec_written)
        .unwrap_or(false);
    let (app_name, started) = (ctx.man.app.name.clone(), std::time::SystemTime::now());
    // After a "no" in the manifest in memory (protected mode writes one) the log does not name the command.
    let converted = ctx.man.origin.is_some();
    let may_allow =
        converted && ctx.man.permissions.as_ref().and_then(|p| p.exec_written) != Some(false);
    stage("shared folders");
    let mut plan = view::ViewPlan {
        root: view::root_layout(Path::new("/")),
        hidden: ctx.hidden.clone(),
        tmp_size: view::TMP_SIZE,
        shared_tmp: shared.as_ref().and_then(|s| s.mem_tmp.clone()),
        watch_tmp: Some(ctx.man.app.name.clone()),
        // Only a folder that the preparation above made or checked through descriptors, then bound by its path (THREAT-MODEL.md KL-13);
        // without it `/var/tmp` is a tmpfs of this copy.
        var_tmp: shared.as_ref().map(|s| s.disk_tmp.clone()),
        shared_shm: shared.as_ref().map(|s| s.shm.clone()),
        mounts,
        symlinks,
        runtime_dir: ctx.runtime_dir.map(Path::to_path_buf),
        sockets: view::unique(sockets),
        ro_run_dirs: view::unique(ro_run_dirs),
        x11: x11_sockets,
        home_alias: home.as_deref().and_then(view::home_alias),
        home,
        private_home: private.as_ref().map(|(_, d)| view::PrivateHome {
            data: d.root.clone(),
            cache: d.cache.clone(),
        }),
        layers: layers_of(&ctx.access.env),
        binds,
        x11_access: x11,
        no_network: !panpak_core::network_requested(ctx.man.permissions.as_ref()),
        tree_link: Some(ctx.tree.to_path_buf()),
        cameras: ctx.access.cameras.clone(),
        env: Vec::new(),
        // An app with its own sandbox goes through the sandbox helper where it is usable (PANPAK-FORMAT.md §9.10); every other app, and that app
        // started without its own sandbox (the key is taken out of the manifest), through bwrap of the system.
        own_sandbox: panpak_core::inner_sandbox::of(ctx.man).is_some(),
        stub,
        fd: -1,
        systemd_run: None,
    };
    // A mount point that bubblewrap makes in the shared /tmp is made in a folder that the running copies can change: such a view keeps
    // a /tmp of its own (PANPAK-FORMAT.md section 9.4).
    if plan.shared_tmp.is_some() && view::makes_points_in_tmp(&plan) {
        eprintln!("panpak: /tmp is not shared with the other copies of the app: the view mounts files of its own in /tmp");
        plan.shared_tmp = None;
    }
    // What the view refuses to make (`ViewPlan::check`), before the links of the home and the view are made.
    plan.check()?;
    // The links of the private home to the mounts of the view (`view::HomeLink`): made through descriptors, never through a link. They are only
    // for the app: from here on the stub and the inner stub use the paths below the folder of the mounts (`plan.place`), never those links.
    if let Some((_, dirs)) = private.as_ref() {
        homelinks::make_all(&plan, dirs);
    }
    // A path inside the private folders of the app that is not a mount is left out of the rules: the roots already cover it, and its names are
    // the app's to change.
    let seen = |p: &Path| plan.seen(p);
    // Bubblewrap starts the inner stub, and the inner stub reads the tree, from their mounts: never through a name of the private home.
    ensure!(
        seen(&plan.stub).is_some() && seen(ctx.tree).is_some(),
        "the stub or the tree of the app is in the private home of the app and is not mounted in the view"
    );
    // Landlock inside the view also lets the app write in its runtime folder (a tmpfs of its own). The roots of the app there are the home, its
    // cache and the folder of the mounts of the home (THREAT-MODEL.md, "Mount points of the view"): the rules are the same as when those mounts
    // were inside the home.
    let mut job_rw: Vec<PathBuf> = ctx
        .access
        .rw
        .iter()
        .filter(|p| !is_root(p))
        .filter_map(|p| seen(p))
        .collect();
    job_rw.extend(private.as_ref().map(|(h, _)| h.clone()));
    if private.is_some() {
        job_rw.push(PathBuf::from(view::CACHE_MOUNT));
        if plan.home_links().len() > 1 {
            job_rw.push(PathBuf::from(view::HOME_MOUNTS));
        }
    }
    // TMPDIR: the folder on disk is mounted at /var/tmp (not in `access`: a grant there would bind the host's /var/tmp), and a rule is by path.
    job_rw.extend(
        private
            .as_ref()
            .map(|_| PathBuf::from(panpak_core::VIEW_TMP)),
    );
    job_rw.extend(ctx.runtime_dir.map(Path::to_path_buf));
    // With X11 access the app reads the Xauthority file, which is put back into the view above.
    let mut job_ro: Vec<PathBuf> = ctx.access.ro.iter().filter_map(|p| seen(p)).collect();
    job_ro.extend(xauthority.as_deref().and_then(seen));
    if let Some(q) = ctx.theme.take() {
        if let Some(theme) = gtk_dark_theme(Some(q)) {
            cmd.env("GTK_THEME", theme);
        }
        stage("theme answered");
    }
    // The variables that point into the tree (`[env]` of the manifest, `XDG_DATA_DIRS`) name it as the view has it: below `/panpak/home` when the
    // store is in the home, never through the links of the private home, which the app can change (PANPAK-FORMAT.md §9.2).
    let view_tree = plan.place(ctx.tree);
    if view_tree != ctx.tree {
        let found: Vec<(std::ffi::OsString, std::ffi::OsString)> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_owned(), retarget(v?, ctx.tree, &view_tree)?)))
            .collect();
        for (k, v) in found {
            cmd.env(k, v);
        }
    }
    let mut channel = None;
    if let Some(why) = ctx.window {
        let value = match (why, ctx.runtime_dir) {
            (None, Some(_)) if panpak_core::question::is_one() => {
                let c = channel.insert(window::Channel::of_a_question()?);
                format!("{}{}", panpak_core::window::QUESTION, c.fd())
            }
            (None, Some(_)) => channel.insert(window::Channel::new()?).fd().to_string(),
            _ => why.unwrap_or(panpak_core::window::COPY).to_string(),
        };
        cmd.env(panpak_core::window::ENV, value);
    }
    let parts = view::Job::command_of(cmd)?;
    let job = view::Job {
        version: view::JOB_VERSION,
        tree: plan.place(ctx.tree),
        manifest: ctx.man.clone(),
        rw: job_rw,
        ro: job_ro,
        sockets: ctx
            .access
            .sockets
            .iter()
            .cloned()
            .chain(dbus.iter().flat_map(|l| l.landlock_sockets.iter().cloned()))
            // The sockets of the manifest, at the places where the view mounts them: the inner stub does not look for them again by their names.
            .chain(plan.sockets.iter().cloned())
            // A socket that the view does not mount (inside a writable grant, which already gives it) gets no rule of its own: its name there is
            // one that a copy of the app can change.
            .filter(|p| plan.mounted(p))
            .filter_map(|p| seen(&p))
            .collect(),
        allow_unfiltered: ctx.allow_unfiltered,
        home_list: ctx.access.home_list.clone(),
        cameras: ctx.access.cameras.clone(),
        x11_path: ctx.access.x11_path.clone(),
        sound_dir: sound_dir
            .as_ref()
            .map(|(_, dest)| dest)
            .filter(|d| plan.mounted(d))
            .and_then(|d| seen(d)),
        exec: ctx
            .runtime_dir
            .map(|rt| vec![rt.join(opener::BIN_DIR)])
            .unwrap_or_default(),
        open: ctx.open.and_then(|(p, g)| {
            seen(p).map(|path| view::JobOpen {
                path,
                write: g.write,
                rename: g.rename,
            })
        }),
        program: plan.place(&parts.program),
        own_else: own_else(
            ctx.man,
            parts.args.len(),
            ctx.person_args,
            ctx.qt_off.as_ref(),
        ),
        // A browser is verified by its main process, which is then the first one of the view, and stays in the foreground.
        stay: ctx.man.origin.is_some() && verified_profile(ctx.man).is_none(),
        args: parts.args,
        env_set: parts.env_set,
        env_remove: parts.env_remove,
        dbus_wait: dbus.as_ref().map(|l| l.wait.clone()),
    };
    stage("view planned");
    // Bubblewrap, the app and the proxy MUST start in the scope of the app, so this is where the start waits for systemd (if the
    // desktop did not already start the app in one). If the scope fails there is no bus: the inner stub sees the file that
    // the layer leaves and says so to the app.
    let mut dbus = dbus;
    if let Some(l) = dbus.as_mut() {
        l.wait_scope();
        stage("scope ready");
    }
    if let Some(f) = sound_filter.as_mut() {
        start_sound_filter(ctx, f);
    }
    if let (Some(c), Some(runtime)) = (&channel, ctx.runtime_dir) {
        c.serve(ctx.store, runtime)?;
    }
    // The receiver of the open channel, started here so that it is in the scope of the app with the rest (§9.5).
    let opener_server = opener_server.and_then(|p| match p.spawn() {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("panpak: opener channel off: {}", panpak_core::err_text(&e));
            None
        }
    });
    let fd = view::job_memfd(&job)?;
    // A converted app gets the `systemd-run` of the view, which runs the command in place (PANPAK-FORMAT.md §7.9). Inherited by bwrap, like the job.
    let systemd_run = view::systemd_run_for(ctx.man.origin.is_some())?;
    let plan = view::ViewPlan {
        fd,
        systemd_run,
        env: view_env(&job.env_set),
        ..plan
    };
    window::release_start_lock();
    let exit = ctx.exit_job.clone();
    let watch = ctx.watch.clone();
    // The log is the one of the last start only: the one of the start before is gone now.
    if let Some((panpak, id)) = watch.as_ref() {
        forget_start_log(panpak, id);
    }
    let root_name = ctx
        .tree
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let exit_lock = ctx.early_lock.and_then(|f| f.try_clone().ok());
    // An app with its own sandbox: the outer stub stays to verify it (PANPAK-FORMAT.md §9.10).
    let own = verified_profile(ctx.man).map(|profile| view::OwnSandbox {
        profile,
        ask_when_off: panpak_core::inner_sandbox::otherwise(ctx.man)
            == Some(panpak_core::inner_sandbox::Else::Ask),
        not_on: own_sandbox_not_on(ctx.man, watch.clone()),
    });
    // The lock of the shared folders must outlive bwrap, so the outer stub stays whenever there is one, and whenever there is work for the end.
    match (opener_server, shared, dbus, wayland, sound_filter) {
        (None, None, None, None, None)
            if exit.is_none() && watch.is_none() && own.is_none() && channel.is_none() =>
        {
            match view::exec_bwrap(&plan)? {}
        }
        (server, shared, dbus, wayland, sound) => match view::run_bwrap(
            &plan,
            (server, shared, dbus, wayland, sound),
            watch.is_some(),
            move |(_, shared, _, _, _), clean, info, tail| {
                if let Some((panpak, id)) = watch.as_ref() {
                    note_start_end(panpak, id, &root_name, info, tail);
                }
                if !clean && !exec_written {
                    let roots: Vec<&Path> = end_roots.iter().map(PathBuf::as_path).collect();
                    let id = watch.as_ref().filter(|_| may_allow).map(|w| w.1.as_str());
                    let written = wxhint::written_programs(&roots, started);
                    if let Some(m) = wxhint::message(&app_name, &written, converted.then_some(id)) {
                        eprintln!("panpak: {m}");
                    }
                }
                // The last copy to end looks for the lock files it left (see `Shared::ended`). The cost is at exit, not at start.
                let mut last = None;
                if let Some(s) = shared {
                    let t0 = std::time::Instant::now();
                    let roots: Vec<&Path> = end_roots.iter().map(PathBuf::as_path).collect();
                    let (gone, l) = s.ended(clean, &roots);
                    for g in &gone {
                        eprintln!("panpak: removed a stale lock file at exit: {}", g.display());
                    }
                    if panpak_core::debug_enabled() {
                        eprintln!("panpak: debug: exit: {} the last copy, stale lock search {:.2} ms, {} removed", if l { "is" } else { "is not" }, t0.elapsed().as_secs_f64() * 1000.0, gone.len());
                    }
                    last = Some(l);
                }
                // The lock of the copies tells whether any other copy is alive: it is ours alone when the exclusive lock can be taken.
                if let (Some((panpak, id)), Some(lock)) = (exit.as_ref(), exit_lock.as_ref()) {
                    let alone = last.unwrap_or_else(|| flock_try_exclusive(lock));
                    if alone {
                        start_exit_work(lock, panpak, id);
                    }
                }
            },
            own,
            channel,
        )? {},
    }
}

/// The mounts of the layers of the user's environment in the view. The folder of the user is found by its real path (a link in the way is resolved); the place in the view is the path the user knows. Single
/// files are read-only mounts, and the files that are private to the user are empty in the view.
fn layers_of(env: &panpak_core::EnvLayers) -> view::Layers {
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    view::Layers {
        dirs: env
            .dirs
            .iter()
            .map(|p| view::Mount::ro(canon(p), p.clone()))
            .collect(),
        files: env
            .files
            .iter()
            .map(|p| view::Mount::ro(canon(p), p.clone()))
            .collect(),
        hidden: env.hidden.clone(),
    }
}

/// The security context of the app's Wayland socket (see `panpak_core::wayland`).
struct WaylandContext {
    /// Where the host's socket is, and where the app finds its own in the view.
    display: PathBuf,
    /// Kept to the end: dropping it removes the socket and tells the compositor to stop listening.
    listener: panpak_core::wayland::Listener,
}

/// Register a security context with the compositor and return the socket the app is to use instead of the
/// compositor's own. `None` leaves the normal socket in place: no compositor, no support (GNOME's Mutter has
/// none: `panpak doctor` says so), or a failure, which is reported (the app then has the full socket).
fn wayland_context(ctx: &ViewStart) -> Option<WaylandContext> {
    use panpak_core::wayland::{register, Listener, Meta, Outcome};
    use std::os::fd::AsFd;
    let rt = ctx.runtime_dir?;
    let host = panpak_core::implied_sockets(
        None,
        Some(rt),
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
    )
    .into_iter()
    .next()?;
    // The first implied socket is the compositor's only when WAYLAND_DISPLAY is set.
    std::env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|w| !w.is_empty())?;
    if !fs::symlink_metadata(&host)
        .is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()))
    {
        return None;
    }
    let dir = panpak_core::stalelocks::app_runtime_dir(rt, ctx.space);
    let made = (|| -> Result<(Listener, Outcome)> {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("create {}", dir.display()))?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let instance = format!("{}-{}", std::process::id(), nanos);
        // The file is named by the process id only (the compositor gets the whole instance): the path of a socket has at most 107 bytes,
        // and the folder already holds the app id. A socket left there by a copy that was killed under the same process id goes first.
        let path = dir.join(format!("wayland-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let listener = Listener::create(&path)?;
        // The window of a question is of Panpak for the compositor, which finds its name and its picture by this id. Everybody else knows it by its own.
        let app_id = match panpak_core::question::is_one() {
            true => Space::first(ctx.space.id())?.desktop_id(),
            false => ctx.space.desktop_id(),
        };
        let out = register(
            &host,
            listener.socket.as_fd(),
            listener.close_read.as_fd(),
            &Meta {
                app_id: &app_id,
                instance_id: &instance,
            },
        )?;
        Ok((listener, out))
    })();
    match made {
        Ok((listener, panpak_core::wayland::Outcome::Registered)) => Some(WaylandContext {
            display: host,
            listener,
        }),
        Ok((_, panpak_core::wayland::Outcome::Unsupported)) => {
            if panpak_core::debug_enabled() {
                eprintln!("panpak: the compositor has no security context protocol; the app gets the normal Wayland socket");
            }
            None
        }
        Err(e) => {
            eprintln!(
                "panpak: WARNING: no Wayland security context ({}); the app gets the normal socket",
                panpak_core::err_text(&e)
            );
            None
        }
    }
}

/// The path of a socket has at most 107 bytes (`sun_path`). Of the sockets that a start makes in the folder of the app in the runtime folder
/// (`<runtime>/panpak/<32 hex>`, `app_runtime_dir`), the longest are those of
/// the D-Bus layer, made when the session has a bus that the app does not get whole: `/cups-<8 hex>/.cups.sock` with the permission `printing`, else
/// `/proxy-<8 hex>/real` (the router, `/router-2.sock`, and the bus, `/dbus-<8 hex>/.bus` and `a11y`, are shorter); and `/wayland-<pid>`, made when the
/// compositor's socket is there (a process id has at most 7 digits; the one of the sound filter, `/snd-<pid>/native`, is shorter than `/proxy-<8 hex>/real`). The longest of those that this start makes, or `None`. The opener of addresses
/// (`/open.<pid>.sock`) is not counted: when its socket does not fit, only that channel is off (`open_channel`).
fn longest_socket(
    runtime: &Path,
    perms: Option<&panpak_core::Permissions>,
    wayland_display: Option<&str>,
) -> Option<usize> {
    use std::os::unix::fs::FileTypeExt;
    let layer = !panpak_core::allows_session_bus(perms)
        && panpak_core::dbus::session_bus_path().is_some()
        && runtime.join("bus").exists();
    let wayland = wayland_display
        .filter(|w| !w.is_empty())
        .and_then(|w| {
            panpak_core::implied_sockets(None, Some(runtime), Some(w))
                .into_iter()
                .next()
        })
        .is_some_and(|s| fs::symlink_metadata(s).is_ok_and(|m| m.file_type().is_socket()));
    [
        layer.then(|| {
            if dbus_layer::printing(perms) {
                "/cups-00000000/.cups.sock".len()
            } else {
                "/proxy-00000000/real".len()
            }
        }),
        wayland.then(|| "/wayland-4194304".len()),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// `PANPAK-E3004` when the longest socket that the start makes (`longest_socket`) does not fit in the folder of the app in the runtime folder, whose
/// name has a fixed length: only a long runtime folder can make it so.
fn sockets_fit(runtime: &Path, space: &Space, longest: usize) -> Result<()> {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    if panpak_core::stalelocks::app_runtime_dir(runtime, space)
        .as_os_str()
        .len()
        + longest
        <= 107
    {
        return Ok(());
    }
    // SAFETY: getuid has no failure and no side effect.
    let uid = unsafe { libc::getuid() };
    let path: String = runtime
        .display()
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    // The first line is what a notification shows; the second says how.
    Err(panpak_core::coded(
        ErrorCode::E3004,
        format!(
            "{}\n{}",
            tr(m::SOCKET_PATHS_TOO_LONG),
            fill(
                &tr(m::SOCKET_PATHS_HOW),
                &[("path", path), ("uid", uid.to_string())]
            )
        ),
    ))
}

/// A list of paths (`:` between them) with every item that is `from` or below it moved to `to`; None when no item is.
fn retarget(list: &std::ffi::OsStr, from: &Path, to: &Path) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let from = from.as_os_str().as_bytes();
    let mut changed = false;
    let items: Vec<Vec<u8>> = list
        .as_bytes()
        .split(|b| *b == b':')
        .map(|item| match item.strip_prefix(from) {
            Some(rest) if rest.is_empty() || rest.starts_with(b"/") => {
                changed = true;
                [to.as_os_str().as_bytes(), rest].concat()
            }
            _ => item.to_vec(),
        })
        .collect();
    changed.then(|| std::ffi::OsString::from_vec(items.join(&b':')))
}

/// The part of `[host]` that the start looks at (PANPAK-FORMAT.md §3.1.11): what the session gives (the display server, the portals, the bus) and the Landlock ABI.
/// Nothing is read when the package names none of them.
fn start_host_check(man: &panpak_core::Manifest, forced: bool) -> Result<()> {
    if man.host.as_ref().is_some_and(|h| {
        h.display.is_some() || h.landlock.is_some() || h.portals.is_some() || h.bus.is_some()
    }) {
        let facts = panpak_core::host::Facts::detect_for_start(man.host.as_ref());
        panpak_core::host::check_start(man, &facts, forced)?;
        for note in panpak_core::host::start_notes(man, &facts) {
            eprintln!("panpak: {note}");
        }
    }
    Ok(())
}

/// Set up the way to open addresses from the view: the socket and the server (outer side), the stub
/// as `xdg-open` and its relatives (links first in `PATH`, and over the system's own `xdg-open`, so
/// that a full path is covered too), `BROWSER`, and a private `mimeapps.list` for GIO. Needs
/// `xdg-open` of the system (`hostprog`), a `PATH` (the one of the view is made from it) and a plain
/// runtime folder; otherwise nothing is set up and the view has no `xdg-open` that works. Failures
/// only turn the channel off.
fn open_channel(
    ctx: &ViewStart,
    cmd: &mut Command,
    stub: &Path,
    runtime: Option<&str>,
) -> (
    Vec<view::Mount>,
    Option<opener::Pending<opener::SystemXdgOpen>>,
) {
    let none = (Vec::new(), None);
    let (Some(rt), Some(path)) = (runtime, std::env::var_os("PATH")) else {
        return none;
    };
    let Some(real) = panpak_core::hostprog::find("xdg-open") else {
        eprintln!(
            "panpak: {}; the app cannot open addresses",
            panpak_core::hostprog::not_found("xdg-open")
        );
        return none;
    };
    let dir = panpak_core::stalelocks::app_runtime_dir(Path::new(rt), ctx.space);
    // The socket now (the view mounts it); the receiver once the stub is in the final scope of the app (see `start_view`).
    let server = match std::env::current_exe()
        .context("path of the stub")
        .and_then(|exe| {
            opener::Server::bind(
                &dir,
                opener::SystemXdgOpen::of_this_copy(real),
                opener::Launch::Exec(exe),
            )
        }) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("panpak: opener channel off: {}", panpak_core::err_text(&e));
            return none;
        }
    };
    let rtp = Path::new(rt);
    let mut mounts = vec![view::Mount::ro(
        server.socket().to_path_buf(),
        rtp.join(opener::SOCKET),
    )];
    for n in opener::NAMES {
        mounts.push(view::Mount::ro(
            stub.to_path_buf(),
            rtp.join(opener::BIN_DIR).join(n),
        ));
    }
    // Over every `xdg-open` the system has in its PATH, outside the home folder.
    let home = dirs::home_dir();
    for d in std::env::split_paths(&path)
        .filter(|d| d.is_absolute() && home.as_ref().is_none_or(|h| !d.starts_with(h)))
    {
        let p = d.join("xdg-open");
        if fs::symlink_metadata(&p).is_ok() {
            mounts.push(view::Mount::ro(stub.to_path_buf(), p));
        }
    }
    let bin = format!("{rt}/{}", opener::BIN_DIR);
    let old = cmd
        .get_envs()
        .find(|(k, _)| *k == "PATH")
        .and_then(|(_, v)| v.map(|v| v.to_os_string()))
        .unwrap_or(path);
    let mut new = std::ffi::OsString::from(format!("{bin}:"));
    new.push(old);
    cmd.env("PATH", new)
        .env("BROWSER", format!("{bin}/xdg-open"));
    if let Err(e) = write_opener_config(ctx.space, &format!("{bin}/xdg-open")) {
        eprintln!(
            "panpak: GIO opener setup failed: {}",
            panpak_core::err_text(&e)
        );
    }
    (mounts, Some(server))
}

const OPENER_MARKER: &str = "X-Panpak-Generated";

/// The private `mimeapps.list` and `.desktop` file that make GIO (`g_app_info_launch_default_for_uri`,
/// GTK, `gio open`) run the opener of the view for web and mail addresses instead of a browser of the
/// system. A file without the marker is left alone.
fn write_opener_config(space: &Space, exec: &str) -> Result<()> {
    write_opener_config_in(&panpak_core::app_dirs(space)?, exec)
}

fn write_opener_config_in(dirs: &panpak_core::AppDirs, exec: &str) -> Result<()> {
    let ids = [
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "x-scheme-handler/mailto",
        "text/html",
    ];
    let mime: String = ids.iter().map(|m| format!("{m};")).collect();
    let list: String = ids
        .iter()
        .map(|m| format!("{m}=panpak-opener.desktop\n"))
        .collect();
    let files: [(&Path, &[&str], String); 2] = [
        (&dirs.config, &["mimeapps.list"], format!("# {OPENER_MARKER}: written at every start.\n[Default Applications]\n{list}")),
        (
            &dirs.data,
            &["applications", "panpak-opener.desktop"],
            format!("# {OPENER_MARKER}\n[Desktop Entry]\nType=Application\nName=Link opener\nExec={exec} %u\nMimeType={mime}\nNoDisplay=true\nTerminal=false\n"),
        ),
    ];
    for (base, rel, want) in files {
        panpak_core::safefs::write_generated(base, rel, OPENER_MARKER, &want, 0o644)
            .with_context(|| format!("write {}", base.join(rel.join("/")).display()))?;
    }
    Ok(())
}

/// The inner stub: Landlock, then the app. The job comes from the outer stub, which verified the package.
fn run_inner(fd: i32) -> Result<()> {
    let _ = STARTED.set(std::time::Instant::now());
    let mut job = view::read_job(fd)?;
    stage("inner: job read");
    // Before Landlock, which needs the socket of the proxy to be there to allow it.
    if let Some(w) = job.dbus_wait.clone() {
        w.wait(&mut job.env_set, &mut job.env_remove);
        stage("inner: bus layer ready");
    }
    // Before Landlock, whose rules depend on the profile.
    let had_own = panpak_core::inner_sandbox::of(&job.manifest).is_some();
    let tested = job.go_on_without_own_sandbox(panpak_core::inner_sandbox::test_child);
    if had_own && panpak_core::inner_sandbox::of(&job.manifest).is_none() {
        let name = std::ffi::CString::new(panpak_core::inner_sandbox::NAME_NOT_HERE)?;
        // SAFETY: a NUL-terminated name. `stay_above` keeps it, and the program of the app has a name of its own.
        unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
    }
    let access = Access {
        rw: job.rw.clone(),
        ro: job.ro.clone(),
        sockets: job.sockets.clone(),
        in_view: true,
        home_list: job.home_list.clone(),
        exec: job.exec.clone(),
        cameras: job.cameras.clone(),
        x11_path: job.x11_path.clone(),
        sound_dir: job.sound_dir.clone(),
        ..Access::default()
    };
    let open = job.open.as_ref().map(|o| {
        (
            o.path.as_path(),
            OpenGrant {
                write: o.write,
                rename: o.rename,
            },
        )
    });
    sandbox(
        &job.tree,
        &job.manifest,
        &access,
        job.allow_unfiltered,
        open,
    )?;
    stage("inner: Landlock applied");
    // In the probe of a start script (PANPAK-FORMAT.md §7.5) the view is made: say it on the descriptor of the record before the script runs, so that the
    // outer stub tells a fault of the machine (no mark) from a script that ran no program. At other starts the job has no such variable: nothing is done.
    if let Some(fd) = job
        .env_set
        .iter()
        .find(|(k, _)| k == panpak_core::envrecord::RECORD_FD_VAR)
        .and_then(|(_, v)| v.parse::<i32>().ok())
        .filter(|fd| *fd > 2)
    {
        let mark = panpak_core::envrecord::START_MARK;
        // SAFETY: a write of a buffer of this length on a descriptor the outer stub gave for it; a failed write only leaves the mark out.
        let _ = unsafe { libc::write(fd, mark.as_ptr().cast(), mark.len()) };
    }
    // An app with its own sandbox (PANPAK-FORMAT.md §9.10): a test child makes a user namespace in the view before the app starts. The cause of a
    // failure is a permission of the system, and the person is told as for a package that needs the view.
    let profile = panpak_core::inner_sandbox::of(&job.manifest);
    if let Some(p) = profile {
        if !tested && !panpak_core::inner_sandbox::test_child(p.probe) {
            return Err(needs_view(&job.manifest));
        }
        stage("inner: a user namespace can be made in the view");
    }
    if job.stay {
        return stay_above(&mut job.to_command(), &job.manifest, profile);
    }
    exec_filtered(&mut job.to_command(), &job.manifest, true, profile)
}

extern "C" fn left_to_the_app(_: libc::c_int) {}

/// Start a converted app and stay above it, as the first process of the view, which ends the view when it goes. Some start commands leave the app in the background and
/// end at once, with success (VSCodium): the view then lives as long as a process that can talk to the display does (`leftover`). Any other end of the command ends the
/// view, as without this process.
/// The filter comes first and holds for this process too: one without it, in the view, is one that the app could use.
fn stay_above(
    cmd: &mut Command,
    man: &panpak_core::Manifest,
    profile: Option<&'static panpak_core::inner_sandbox::Profile>,
) -> Result<()> {
    // SAFETY: prctl with integers. This process has the environment of the session, with the variables that are taken away from the app: not dumpable, so the app cannot
    // read it in /proc. The exec of the app makes the app's own process as any other. The processes that the command leaves become children of this one.
    let closed = unsafe {
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
    };
    ensure!(
        closed,
        "PR_SET_DUMPABLE: {}",
        std::io::Error::last_os_error()
    );
    panpak_core::seccomp::install_for(has_devices(man), true, profile)?;
    // A signal that the app sends to its whole group (`kill 0`) is for the app. A handler, not "ignore", which the app would inherit; a signal that is ignored already
    // stays so.
    for sig in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler does nothing.
        unsafe {
            if libc::signal(sig, left_to_the_app as extern "C" fn(libc::c_int) as usize)
                == libc::SIG_IGN
            {
                libc::signal(sig, libc::SIG_IGN);
            }
        }
    }
    stage("seccomp installed, starting the app");
    let began = std::time::Instant::now();
    let child = cmd.spawn().context("start the app")?.id() as i32;
    loop {
        let mut st = 0;
        // SAFETY: waitpid writes the status it is given.
        let pid = unsafe { libc::waitpid(-1, &mut st, 0) };
        if pid == child {
            let code = if libc::WIFEXITED(st) {
                libc::WEXITSTATUS(st)
            } else {
                128 + libc::WTERMSIG(st)
            };
            if code != 0
                || began.elapsed().as_secs_f64() >= panpak_core::converted_start::HANDOVER_SECS
            {
                std::process::exit(code);
            }
            leftover::stay(&man.app.name.escape_debug().to_string());
            std::process::exit(0);
        } else if pid < 0
            && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
        {
            // No process is left.
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_copies_of_libxcb_in_the_tree_are_read_through_the_tree() {
        use super::*;
        use panpak_core::xcbpath::{Sign, MAX_APP_COPIES};
        let dir =
            std::env::temp_dir().join(format!("panpak-stub-xcbcopies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("lib")).unwrap();
        std::fs::write(dir.join("outside.so"), b"\0unix:\0").unwrap();
        std::fs::write(tree.join("lib/new.so"), b"\0unix:\0").unwrap();
        std::fs::write(tree.join("lib/old.so"), b"\0unix\0").unwrap();
        std::os::unix::fs::symlink("../../outside.so", tree.join("lib/out.so")).unwrap();
        let copy = |p: &str| Entry {
            path: PathBuf::from(p),
            mode: 0o644,
            kind: Kind::File { chunks: vec![] },
            info: panpak_core::FileInfo {
                soname: Some("libxcb.so.1".into()),
                ..Default::default()
            },
        };
        let sign = |ps: &[&str]| {
            app_sign(
                Sign::ReadsPath,
                &tree,
                &ps.iter().map(|p| copy(p)).collect::<Vec<_>>(),
            )
        };
        // A copy with the sign keeps the scope; one without it, one that leads out of the tree, or one that is missing turn it off.
        assert_eq!(sign(&["lib/new.so"]), Sign::ReadsPath);
        assert_eq!(sign(&["lib/new.so", "lib/old.so"]), Sign::AppCopy);
        assert_eq!(sign(&["lib/out.so"]), Sign::AppCopy);
        assert_eq!(sign(&["lib/missing.so"]), Sign::AppCopy);
        // More copies than the bound: off, even when each has the sign.
        let many: Vec<String> = (0..=MAX_APP_COPIES)
            .map(|i| format!("lib/n{i}.so"))
            .collect();
        for p in &many {
            std::fs::write(tree.join(p), b"\0unix:\0").unwrap();
        }
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(sign(&refs[..MAX_APP_COPIES]), Sign::ReadsPath);
        assert_eq!(sign(&refs), Sign::AppCopy);
        // Without the system's sign the tree is not opened: a tree that does not exist gives the system's sign.
        assert_eq!(
            app_sign(Sign::NoSign, &dir.join("absent"), &[copy("lib/new.so")]),
            Sign::NoSign
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_scope_of_an_x11_app_follows_display_and_the_library_of_the_system() {
        use panpak_core::xcbpath::Sign;
        // No DISPLAY: nothing to reach, the scope stays on, DISPLAY stays unset, and the library is not read.
        assert_eq!(
            x11_display_choice("", || panic!("read")),
            (Some(String::new()), None)
        );
        assert_eq!(
            x11_display_choice(":0", || Sign::ReadsPath),
            (Some("/tmp/.X11-unix/X0".into()), None)
        );
        let (p, why) = x11_display_choice("remote:0", || Sign::ReadsPath);
        assert!(p.is_none() && why.unwrap().starts_with("DISPLAY is not a local display"));
        let (p, why) = x11_display_choice(":0", || Sign::NoLibrary);
        assert_eq!(
            (p, why),
            (None, Some(Sign::NoLibrary.why_not().to_string()))
        );
    }

    #[test]
    fn a_runtime_folder_the_view_cannot_use_is_told_also_for_a_start_that_opens_a_file() {
        // PANPAK-E3003 and PANPAK-E3004 hold the runtime folder in their second line only: the first line, what the notification shows,
        // names no path, so a start of a document from the desktop is told too.
        let long = std::path::PathBuf::from(format!("/run/{}", "r".repeat(90)));
        for e in [
            super::view::runtime_dir_refused(&long),
            super::sockets_fit(&long, &super::Space::first("org.example.App").unwrap(), 20)
                .unwrap_err(),
        ] {
            assert!(super::names_no_file(&e), "{e:#}");
            let text = panpak_core::render(&e, panpak_core::ErrorCode::E2000);
            let first = text.lines().next().unwrap();
            assert!(
                !first.contains("rrrr"),
                "the first line names the folder: {first}"
            );
            assert!(text.contains("rrrr"), "the second line names it: {text}");
        }
        assert!(!super::names_no_file(&panpak_core::coded(
            panpak_core::ErrorCode::E5001,
            "open: not a regular file".to_string()
        )));
    }

    #[test]
    fn every_name_the_stub_sets_is_never_recorded() {
        // The names the stub sets or removes on the command of the app, read from its own sources (the part before their tests): each must be one that the
        // record of the start script never takes (PANPAK-FORMAT.md §7.5), or one of the lists the runtime only extends. A name the stub starts to set fails here
        // until it is put in `panpak_core::envrecord::SET_BY_RUNTIME` (or `EXTENDED_BY_RUNTIME`), so a script can never override it at a start with the record.
        use panpak_core::envrecord::{never_recorded, EXTENDED_BY_RUNTIME};
        let sources = [
            ("main.rs", include_str!("main.rs")),
            ("dbus_layer.rs", include_str!("dbus_layer.rs")),
            ("view.rs", include_str!("view.rs")),
            ("opener.rs", include_str!("opener.rs")),
        ];
        let mut found = std::collections::BTreeSet::new();
        for (file, src) in sources {
            let code = src
                .split("\n#[cfg(test)]\nmod tests {")
                .next()
                .unwrap_or(src);
            // The forms the names take where the stub sets them: a call on the command, a pair of the D-Bus layer's list (at any indent), a name pushed or
            // given to the inner stub's lists. A name in a constant (AGENT_VARS) is added below.
            for pat in [
                ".env(\"",
                ".env_remove(\"",
                "push((\"",
                ".push(\"",
                "(\"",
                "env: \"",
            ] {
                for (i, _) in code.match_indices(pat) {
                    let rest = &code[i + pat.len()..];
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                        .collect();
                    if name.len() >= 3
                        && name.starts_with(|c: char| c.is_ascii_uppercase())
                        && rest[name.len()..].starts_with('"')
                    {
                        found.insert((file, name));
                    }
                }
            }
        }
        found.extend(super::AGENT_VARS.iter().map(|n| ("main.rs", n.to_string())));
        for sure in [
            "QT_QPA_PLATFORMTHEME",
            "GIO_USE_VFS",
            "GTK_USE_PORTAL",
            "IBUS_USE_PORTAL",
            "AT_SPI_BUS_ADDRESS",
            "PATH",
            "XDG_DATA_DIRS",
            "TMPDIR",
            "SSH_AUTH_SOCK",
        ] {
            assert!(
                found.iter().any(|(_, n)| n == sure),
                "the scan of the sources did not find {sure}: {found:?}"
            );
        }
        let left: Vec<_> = found
            .iter()
            .filter(|(_, n)| !never_recorded(n) && !EXTENDED_BY_RUNTIME.contains(&n.as_str()))
            .collect();
        assert!(
            left.is_empty(),
            "set by the stub and recordable from a start script: {left:?}"
        );
    }

    #[test]
    fn the_log_of_a_start_that_failed_is_new_private_headed_by_panpak_and_follows_no_link() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let d = std::env::temp_dir().join(format!("panpak-startlog-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        // a link where the temporary file goes (and a file that it points to): the link is removed, not followed
        let victim = d.join("victim");
        fs::write(&victim, b"keep").unwrap();
        symlink(&victim, d.join(START_LOG_TMP)).unwrap();
        // an old log with a wide mode is replaced, not reused
        fs::write(d.join(START_LOG), b"old").unwrap();
        fs::set_permissions(d.join(START_LOG), fs::Permissions::from_mode(0o666)).unwrap();
        write_start_log(&d, b"boom\nsecond\n");
        let text = fs::read_to_string(d.join(START_LOG)).unwrap();
        assert!(text.starts_with("# Panpak: "), "{text}");
        assert!(text.ends_with("boom\nsecond\n") && !text.contains("old"));
        assert_eq!(
            fs::metadata(d.join(START_LOG))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::read(&victim).unwrap(),
            b"keep",
            "the file behind the link was not written"
        );
        assert!(!d.join(START_LOG_TMP).exists(), "no temporary file is left");
        let _ = fs::remove_dir_all(&d);
    }

    /// What `start-failed` gets is the log, from its start, and only for reading: a write through it fails, and the descriptor is opened read-only.
    #[test]
    fn the_log_given_to_start_failed_is_read_only() {
        use std::io::{Read, Write};
        let d = std::env::temp_dir().join(format!("panpak-startlog-ro-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let mut f = write_start_log(&d, b"boom\n").expect("the log");
        // SAFETY: fcntl only reads the flags of a descriptor owned by `f`.
        let flags = unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&f), libc::F_GETFL) };
        assert_eq!(
            flags & libc::O_ACCMODE,
            libc::O_RDONLY,
            "the descriptor can write"
        );
        assert!(
            f.write_all(b"from the notice").is_err(),
            "a write through the descriptor went through"
        );
        let mut text = String::new();
        f.read_to_string(&mut text).unwrap();
        assert!(
            text.starts_with("# Panpak: ") && text.ends_with("boom\n"),
            "{text}"
        );
        assert_eq!(
            fs::read_to_string(d.join(START_LOG)).unwrap(),
            text,
            "the descriptor is not the log of that name"
        );
        let _ = fs::remove_dir_all(&d);
    }

    use super::*;
    use ed25519_dalek::Signer;
    use panpak_core::{encode_footer, encode_index, Footer, FOOTER_LEN, MAGIC};

    fn test_keypair() -> (ed25519_dalek::SigningKey, String) {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let vk = sk.verifying_key();
        (sk, format!("ed25519:{}", hex(vk.as_bytes())))
    }

    /// TOML of test panpaks, with [runtime].stub_hash matching the fake stub.
    fn fake_toml(key: &str, manifest_extra: &str) -> Vec<u8> {
        let stub_hash = hex(blake3::hash(b"FAKE-STUB").as_bytes());
        let rec = "5a".repeat(32);
        // The `[format]` table is made as `pack` makes it: the list of critical fields comes from what the manifest uses.
        let plain = format!(
            "[app]\nid = \"org.example.hello\"\nname = \"Hello\"\nversion = \"0.1.0\"\nentry = \"bin/hello\"\n[release]\nrevision = 1\n{manifest_extra}[runtime]\nstub_hash = \"{stub_hash}\"\n[trust]\nroot = [\"{key}\"]\nthreshold = 1\nrecovery = \"blake3:{rec}\"\n"
        );
        let critical = panpak_core::critical_paths(&toml::from_str(&plain).unwrap())
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "[app]\nid = \"org.example.hello\"\nname = \"Hello\"\nversion = \"0.1.0\"\nentry = \"bin/hello\"\n[release]\nrevision = 1\n{manifest_extra}[format]\nmin_panpak = 1\ncritical = [{critical}]\ncompression = \"zstd\"\nchunking = \"fastcdc:16384:65536:262144\"\npacked_by = \"test\"\n[runtime]\nstub_hash = \"{stub_hash}\"\n[trust]\nroot = [\"{key}\"]\nthreshold = 1\nrecovery = \"blake3:{rec}\"\n"
        )
        .into_bytes()
    }

    #[test]
    fn programs_under_t_are_refused_without_the_view_and_others_are_not() {
        let (_, key) = test_keypair();
        let man: panpak_core::Manifest =
            toml::from_str(std::str::from_utf8(&fake_toml(&key, "")).unwrap()).unwrap();
        // An ELF64 with one PT_INTERP segment right after its program header.
        let elf = |interp: &[u8]| {
            let mut b = vec![0u8; 120];
            b[0..4].copy_from_slice(b"\x7fELF");
            b[4] = 2;
            b[5] = 1;
            b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
            b[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
            b[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
            b[64..68].copy_from_slice(&3u32.to_le_bytes());
            b[72..80].copy_from_slice(&120u64.to_le_bytes());
            b[96..104].copy_from_slice(&(interp.len() as u64).to_le_bytes());
            b.extend_from_slice(interp);
            b
        };
        let tree = tmpdir("needs-view");
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/t"), elf(b"/t/lib/ld.so\0")).unwrap();
        fs::write(tree.join("bin/abs"), elf(b"/lib64/ld-linux-x86-64.so.2\0")).unwrap();
        let entry = |p: &str| Entry {
            path: PathBuf::from(p),
            mode: 0o755,
            kind: Kind::File { chunks: vec![] },
            info: panpak_core::FileInfo {
                flags: panpak_core::FILE_ELF,
                ..Default::default()
            },
        };
        let under_t = vec![entry("bin/t"), entry("bin/abs")];
        let plain = vec![entry("bin/abs")];
        // In the view nothing is read: a tree that does not exist gives no error.
        assert!(
            without_view_refused(&man, Path::new("/nonexistent-tree"), &under_t, true).is_ok(),
            "in the view /t is there and nothing is read"
        );
        let e = without_view_refused(&man, &tree, &under_t, false).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&e, ErrorCode::E0000),
            ErrorCode::E2009,
            "{e:#}"
        );
        let text = format!("{e:#}");
        // In the language of the person (the test may run in another one): the name, the way to the details, and none of the details.
        assert!(
            text.starts_with("Hello ")
                && text.contains("panpak doctor")
                && !text.contains("/t")
                && !text.contains("loader"),
            "the details are for doctor: {text}"
        );
        assert!(
            without_view_refused(&man, &tree, &plain, false).is_ok(),
            "a package with no program under /t starts without the view as before"
        );
        let _ = fs::remove_dir_all(&tree);
    }

    #[test]
    fn an_app_with_its_own_sandbox_starts_only_in_the_view() {
        let (_, key) = test_keypair();
        let mut man: panpak_core::Manifest =
            toml::from_str(std::str::from_utf8(&fake_toml(&key, "")).unwrap()).unwrap();
        assert!(
            own_sandbox_without_view_refused(&man, false).is_ok(),
            "no inner_sandbox: as before"
        );
        man.permissions = Some(panpak_core::Permissions {
            inner_sandbox: Some("chromium".into()),
            ..Default::default()
        });
        assert!(own_sandbox_without_view_refused(&man, true).is_ok());
        let e = own_sandbox_without_view_refused(&man, false).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&e, ErrorCode::E0000),
            ErrorCode::E2009,
            "{e:#}"
        );
        assert!(format!("{e:#}").contains("panpak doctor"), "{e:#}");
        // A value that this panpak does not know has no profile: the validation refuses it before (`update panpak`), and nothing is opened.
        man.permissions = Some(panpak_core::Permissions {
            inner_sandbox: Some("unknown".into()),
            ..Default::default()
        });
        assert!(panpak_core::inner_sandbox::of(&man).is_none());
    }

    #[test]
    fn a_converted_app_that_is_no_browser_starts_as_its_author_made_it_where_its_sandbox_cannot_come_on(
    ) {
        let (_, key) = test_keypair();
        let of = |otherwise: &str| -> panpak_core::Manifest {
            let mut m: panpak_core::Manifest = toml::from_str(&format!(
                "{}\n[origin]\nconverted_from = \"t.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n",
                std::str::from_utf8(&fake_toml(&key, "")).unwrap()
            ))
            .unwrap();
            m.permissions = Some(panpak_core::Permissions {
                inner_sandbox: Some("chromium".into()),
                inner_sandbox_else: Some(otherwise.into()),
                ..Default::default()
            });
            m
        };
        let own = |m: &panpak_core::Manifest| panpak_core::inner_sandbox::of(m).is_some();
        for (v, arg) in [("as-it-is", None), ("no-sandbox", Some("--no-sandbox"))] {
            assert!(own_sandbox_without_view_refused(&of(v), false).is_ok());
            // In the view, with the permission of the system: it keeps its sandbox.
            let mut m = of(v);
            assert_eq!(own_sandbox_left_out(&mut m, true, || false), None);
            assert!(own(&m), "{v}");
            for (in_view, needs) in [(false, false), (true, true)] {
                let mut m = of(v);
                assert_eq!(own_sandbox_left_out(&mut m, in_view, || needs), arg, "{v}");
                assert!(!own(&m), "{v}");
            }
            // Found only in the view: the switch goes before the arguments of the person.
            let e = own_else(&of(v), 3, 1, Some(&("Q".into(), "1".into()))).unwrap();
            assert_eq!((e.at, e.arg.as_deref()), (2, arg));
            assert_eq!(e.env, Some(("Q".into(), "1".into())));
        }
        // Qt: the variable of the start script goes away only where the app has its sandbox.
        let mut left_out = of("as-it-is");
        panpak_core::inner_sandbox::leave_out(&mut left_out);
        let set = |m: &panpak_core::Manifest| {
            let mut c = Command::new("x");
            c.env(QT_SANDBOX_OFF, "1");
            let taken = take_qt_switch(m, &mut c);
            let kept = c
                .get_envs()
                .any(|(k, v)| k == QT_SANDBOX_OFF && v.is_some());
            (taken.is_some(), kept)
        };
        assert_eq!(set(&of("as-it-is")), (true, false));
        assert_eq!(set(&left_out), (false, true));
        // Only a browser is verified, and so closed.
        assert!(
            verified_profile(&of("as-it-is")).is_none()
                && verified_profile(&of("no-sandbox")).is_none()
        );
        assert!(verified_profile(&of("ask")).is_some());
        // A browser never goes on by itself.
        let mut m = of("ask");
        assert!(own_sandbox_without_view_refused(&m, false).is_err());
        assert_eq!(own_sandbox_left_out(&mut m, true, || true), None);
        assert!(own(&m) && own_else(&m, 3, 1, None).is_none());
    }

    #[test]
    fn proc_is_writable_only_in_the_view_and_only_with_a_profile() {
        use landlock::AccessFs;
        let (_, key) = test_keypair();
        let plain: panpak_core::Manifest =
            toml::from_str(std::str::from_utf8(&fake_toml(&key, "")).unwrap()).unwrap();
        let mut own = plain.clone();
        own.permissions = Some(panpak_core::Permissions {
            inner_sandbox: Some("chromium".into()),
            ..Default::default()
        });
        for abi in [
            landlock::ABI::V1,
            landlock::ABI::V3,
            landlock::ABI::V6,
            landlock::ABI::V9,
        ] {
            let read = AccessFs::from_read(abi);
            assert_eq!(
                proc_rights(abi, true, &plain),
                read,
                "no profile, in the view"
            );
            assert_eq!(proc_rights(abi, false, &plain), read, "no profile, no view");
            assert_eq!(
                proc_rights(abi, false, &own),
                read,
                "a profile without the view opens nothing"
            );
            let r = proc_rights(abi, true, &own);
            assert!(r.contains(AccessFs::WriteFile), "{abi:?}");
            assert_eq!(
                r.contains(AccessFs::Truncate),
                abi >= landlock::ABI::V3,
                "{abi:?}: Truncate exists from V3"
            );
            // Never the right to make, remove or link files, nor to run them.
            assert_eq!(
                r & !(read | AccessFs::WriteFile | AccessFs::Truncate),
                landlock::BitFlags::empty(),
                "{abi:?}"
            );
        }
    }

    const CHROMIUM_PROBE: u32 = panpak_core::inner_sandbox::CHROMIUM.probe;

    /// The shapes are named in the profiles and nowhere else (the owner's requirement of 2026-12-14): the code of the filter and of the stub names
    /// no namespace kind.
    #[test]
    fn no_shape_is_named_outside_the_profiles() {
        let code = |text: &'static str| text.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        let stub = code(include_str!("main.rs"));
        let filter = code(include_str!("../../panpak-core/src/seccomp.rs"));
        for kind in [
            "CLONE_NEWPID",
            "CLONE_NEWNET",
            "CLONE_NEWIPC",
            "CLONE_NEWUTS",
            "CLONE_NEWCGROUP",
            "CLONE_NEWNS",
        ] {
            assert!(!stub.contains(kind), "the stub names {kind}");
            assert!(!filter.contains(kind), "the filter names {kind}");
        }
        assert!(
            !filter.contains("CLONE_NEWUSER"),
            "the filter names CLONE_NEWUSER"
        );
        assert!(
            !stub.contains("CLONE_NEWUSER"),
            "the stub names CLONE_NEWUSER (the test child is inner_sandbox::test_child)"
        );
    }

    #[test]
    fn the_id_and_the_mark_go_to_bwrap_and_nothing_else_of_the_app() {
        let e = |k: &str, v: &str| (k.to_string(), v.to_string());
        let app = [
            e("PANPAK_APP_ID", "org.x"),
            e("LD_LIBRARY_PATH", "/t/lib"),
            e("PANPAK_OWN_SANDBOX", "off-by-you"),
            e("GTK_THEME", "Adwaita:dark"),
        ];
        assert_eq!(
            super::view_env(&app),
            [
                e("PANPAK_APP_ID", "org.x"),
                e("PANPAK_OWN_SANDBOX", "off-by-you")
            ]
        );
        assert_eq!(super::view_env(&app[1..2]), []);
    }

    #[test]
    fn a_start_without_protection_drops_the_profile_and_turns_the_sandbox_of_the_app_off() {
        let (_, key) = test_keypair();
        let plain: panpak_core::Manifest =
            toml::from_str(std::str::from_utf8(&fake_toml(&key, "")).unwrap()).unwrap();
        let mut own = plain.clone();
        own.permissions = Some(panpak_core::Permissions {
            inner_sandbox: Some("chromium".into()),
            ..Default::default()
        });
        // Not asked: as usual.
        let mut m = own.clone();
        assert_eq!(without_own_sandbox_if(false, &mut m), None);
        assert!(panpak_core::inner_sandbox::of(&m).is_some());
        // Asked: no profile for this start (so no shape, no right on /proc, no verification), and the argument of the profile.
        let mut m = own.clone();
        assert_eq!(without_own_sandbox_if(true, &mut m), Some("--no-sandbox"));
        assert!(panpak_core::inner_sandbox::of(&m).is_none());
        assert_eq!(
            seccomp_program_of(&m),
            seccomp_program_of(&plain),
            "the filter of an app without inner_sandbox"
        );
        // An app without a profile ignores the variable.
        let mut m = plain.clone();
        assert_eq!(without_own_sandbox_if(true, &mut m), None);
    }

    fn seccomp_program_of(m: &panpak_core::Manifest) -> Vec<panpak_core::seccomp::Insn> {
        panpak_core::seccomp::build_for(false, true, panpak_core::inner_sandbox::of(m)).unwrap()
    }

    #[test]
    fn the_test_child_of_a_user_namespace_ends_with_an_answer() {
        // The answer depends on the system (user namespaces, the restrictions of the security module); it must come, and be the same twice.
        assert_eq!(
            panpak_core::inner_sandbox::test_child(CHROMIUM_PROBE),
            panpak_core::inner_sandbox::test_child(CHROMIUM_PROBE)
        );
    }

    /// Input for `sign_and_assemble` (struct instead of 8 positional params).
    struct AssembleIn<'a> {
        dir: &'a Path,
        name: &'a str,
        sk: &'a ed25519_dalek::SigningKey,
        key: &'a str,
        chunks: &'a [Chunk],
        chunk_blobs: &'a [Vec<u8>],
        entries: &'a [Entry],
        manifest_extra: &'a str,
    }

    fn sign_and_assemble(p: AssembleIn) -> PathBuf {
        let raw_index = encode_index(p.chunks, p.entries);
        let root = *blake3::hash(&raw_index).as_bytes();
        let toml = fake_toml(p.key, p.manifest_extra);
        let sig =
            p.sk.sign(&panpak_core::package_message(1, 0, &root, &toml))
                .to_bytes();

        let comp_index = zstd::encode_all(&raw_index[..], 0).unwrap();
        let stub = b"FAKE-STUB";
        let index_off =
            stub.len() as u64 + p.chunk_blobs.iter().map(|b| b.len()).sum::<usize>() as u64;
        let man_off = index_off + comp_index.len() as u64;
        let mut out = Vec::new();
        out.extend_from_slice(stub);
        for b in p.chunk_blobs {
            out.extend_from_slice(b);
        }
        out.extend_from_slice(&comp_index);
        out.extend_from_slice(&toml);
        out.extend_from_slice(&panpak_core::encode_sig_block(&sig));
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off,
            index_len: comp_index.len() as u64,
            man_off,
            man_len: toml.len() as u64,
            root,
        };
        out.extend_from_slice(&encode_footer(&ft));
        assert_eq!(&out[out.len() - 80..out.len() - 72], MAGIC);
        assert_eq!(
            out.len() as u64 - 80,
            man_off + toml.len() as u64 + panpak_core::MIN_SIG_BLOCK
        );

        let path = p.dir.join(p.name);
        fs::write(&path, &out).unwrap();
        path
    }

    /// Minimal valid .panpak file: empty index, no chunks.
    fn fake_panpak(
        dir: &Path,
        sk: &ed25519_dalek::SigningKey,
        key: &str,
    ) -> (PathBuf, Vec<u8>, [u8; 32]) {
        let raw_index = encode_index(&[], &[]);
        let root = *blake3::hash(&raw_index).as_bytes();
        let path = sign_and_assemble(AssembleIn {
            dir,
            name: "fake.panpak",
            sk,
            key,
            chunks: &[],
            chunk_blobs: &[],
            entries: &[],
            manifest_extra: "",
        });
        let toml = fake_toml(key, "");
        (path, toml, root)
    }

    /// .panpak file with one real single-chunk file: for materialize tests.
    fn fake_panpak_with_file(
        dir: &Path,
        data: &[u8],
    ) -> (PathBuf, [u8; 32], Vec<Chunk>, Vec<Entry>) {
        let (sk, key) = test_keypair();
        let comp = zstd::encode_all(data, 3).unwrap();
        let chunks = vec![Chunk {
            hash: *blake3::hash(data).as_bytes(),
            off: b"FAKE-STUB".len() as u64,
            comp: comp.len() as u32,
            raw: data.len() as u32,
        }];
        let entries = vec![Entry {
            path: PathBuf::from("bin/hello"),
            mode: 0o755,
            kind: Kind::File { chunks: vec![0] },
            info: Default::default(),
        }];
        let raw_index = encode_index(&chunks, &entries);
        let root = *blake3::hash(&raw_index).as_bytes();
        let path = sign_and_assemble(AssembleIn {
            dir,
            name: "one.panpak",
            sk: &sk,
            key: &key,
            chunks: &chunks,
            chunk_blobs: &[comp],
            entries: &entries,
            manifest_extra: "",
        });
        (path, root, chunks, entries)
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("panpak-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Fixture directory outside the paths covered by broad rules
    /// (`/tmp`, appdata, tree): needed to prove the `open` rule covers
    /// only the exact file. `/var/tmp` stays default-deny.
    fn outside_tmpdir(tag: &str) -> PathBuf {
        let dir = PathBuf::from("/var/tmp").join(format!("panpak-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Fixture: signed .panpak (manifest_extra for [permissions]...), tree
    /// materialized, appdata. Returns (dir, panpak, tree, appdata).
    fn fixture_tree(tag: &str, manifest_extra: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let dir = tmpdir(tag);
        let (panpak, tree, appdata) = fixture_tree_in(&dir, manifest_extra);
        (dir, panpak, tree, appdata)
    }

    /// Variant on a pre-existing dir (does not delete it: needed to bind
    /// sockets inside store/ before signing the manifest that lists them.
    fn fixture_tree_in(dir: &Path, manifest_extra: &str) -> (PathBuf, PathBuf, PathBuf) {
        let (sk, key) = test_keypair();
        let data = b"do-not-modify";
        let comp = zstd::encode_all(&data[..], 3).unwrap();
        let chunks = vec![Chunk {
            hash: *blake3::hash(&data[..]).as_bytes(),
            off: b"FAKE-STUB".len() as u64,
            comp: comp.len() as u32,
            raw: data.len() as u32,
        }];
        let entries = vec![Entry {
            path: PathBuf::from("bin/hello"),
            mode: 0o755,
            kind: Kind::File { chunks: vec![0] },
            info: Default::default(),
        }];
        let panpak = sign_and_assemble(AssembleIn {
            dir,
            name: "t.panpak",
            sk: &sk,
            key: &key,
            chunks: &chunks,
            chunk_blobs: &[comp],
            entries: &entries,
            manifest_extra,
        });
        let store = dir.join("store");
        let mut f = File::open(&panpak).unwrap();
        let ft = read_footer(&mut f).unwrap();
        let tree = materialize(&mut f, &store, &ft.root, &chunks, &entries).unwrap();
        let appdata = dir.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        (panpak, tree, appdata)
    }

    /// Run `body` in a forked child (the parent stays free);
    /// return the lines written to `results` (inside a writable dir).
    fn fork_lines<F>(results: &Path, body: F) -> String
    where
        F: FnOnce(&mut Vec<String>) -> Result<(), &'static str>,
    {
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            let code: Result<(), &'static str> = (|| {
                let mut res = Vec::new();
                body(&mut res)?;
                fs::write(results, res.concat()).map_err(|_| "results")?;
                Ok(())
            })();
            unsafe { libc::_exit(i32::from(code.is_err()) * 42) };
        }
        let mut status = 0;
        loop {
            let w = unsafe { libc::waitpid(pid, &mut status, 0) };
            if w == pid {
                break;
            }
            assert!(w >= 0, "waitpid failed");
        }
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "child failed (status={status})"
        );
        fs::read_to_string(results).unwrap()
    }

    /// Panpak manifest + sandbox applied in the child. Returns (man).
    fn child_sandboxed(
        res: &mut Vec<String>,
        panpak: &Path,
        tree: &Path,
        appdata: &Path,
        open: Option<(&Path, OpenGrant)>,
    ) -> Result<panpak_core::Manifest, &'static str> {
        let mut f = File::open(panpak).map_err(|_| "open panpak")?;
        let ft = read_footer(&mut f).map_err(|_| "footer")?;
        let (man, _) = verify(&mut f, &ft).map_err(|_| "verify")?;
        let access = Access {
            rw: vec![appdata.to_path_buf()],
            ..Access::default()
        };
        let st = apply_landlock(tree, &access, &man, false, open).map_err(|_| "apply")?;
        if st.ruleset == landlock::RulesetStatus::NotEnforced {
            return Err("notenforced");
        }
        let _ = res;
        Ok(man)
    }

    fn denied(res: &mut Vec<String>, name: &str, failed: bool) {
        res.push(format!(
            "{name}={}\n",
            if failed { "deny" } else { "ALLOW" }
        ));
    }

    /// Skip explicitly (with reason) the test `name` if the kernel ABI is too old.
    fn require_abi(min: landlock::ABI, name: &str) -> bool {
        match panpak_core::detect_abi() {
            Ok(a) if a >= min => true,
            other => {
                crate::skip::skip(name, &format!("Landlock {other:?}, the test needs {min:?}"))
            }
        }
    }

    #[test]
    fn sandbox_network_denied_by_default_and_allowlist() {
        if !crate::testutil::alone() {
            return;
        }
        use std::net::TcpListener;
        if !require_abi(
            landlock::ABI::V4,
            "sandbox_network_denied_by_default_and_allowlist",
        ) {
            return;
        }
        // Parent listener on loopback: the child tries to connect.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (dir, panpak, tree, appdata) = fixture_tree("net-deny", "");
        unsafe { std::env::set_var("PANPAK_TPORT", port.to_string()) };
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
            let p: u16 = std::env::var("PANPAK_TPORT").unwrap().parse().unwrap();
            denied(
                res,
                "tcp_default",
                std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                    std::time::Duration::from_secs(2),
                )
                .is_err(),
            );
            Ok(())
        });
        assert!(res.contains("tcp_default=deny"), "TCP not filtered:\n{res}");
        // listener stays alive for the allow part (same port in allowlist).

        // With an allowlist on the port: the connect passes, the others do not.
        let extra = format!("[permissions]\nnetwork = true\nnetwork_allow_tcp = [{port}]\n");
        let (dir2, panpak2, tree2, appdata2) = fixture_tree("net-allow", &extra);
        unsafe { std::env::set_var("PANPAK_TPORT2", port.to_string()) };
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let other = listener2.local_addr().unwrap().port();
        unsafe { std::env::set_var("PANPAK_TPORT_OTHER", other.to_string()) };
        let res2 = fork_lines(&appdata2.join("r.txt"), |res| {
            let _man = child_sandboxed(res, &panpak2, &tree2, &appdata2, None)?;
            let p: u16 = std::env::var("PANPAK_TPORT2").unwrap().parse().unwrap();
            let o: u16 = std::env::var("PANPAK_TPORT_OTHER")
                .unwrap()
                .parse()
                .unwrap();
            let conn_listed = std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                std::time::Duration::from_secs(2),
            );
            let ok_listed = conn_listed.is_ok();
            res.push(format!(
                "tcp_allow={}\n",
                if ok_listed { "ok" } else { "FAIL" }
            ));
            if !ok_listed {
                res.push(format!("tcp_allow_err={conn_listed:?}\n"));
            }
            denied(
                res,
                "tcp_other",
                std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], o)),
                    std::time::Duration::from_secs(2),
                )
                .is_err(),
            );
            Ok(())
        });
        assert!(
            res2.contains("tcp_allow=ok"),
            "allowlist does not grant access:\n{res2}"
        );
        assert!(
            res2.contains("tcp_other=deny"),
            "unlisted port open:\n{res2}"
        );

        // `network = true` without ports: no filter, every port connects.
        let (dir3, panpak3, tree3, appdata3) =
            fixture_tree("net-any", "[permissions]\nnetwork = true\n");
        unsafe { std::env::set_var("PANPAK_TPORT3", port.to_string()) };
        let res3 = fork_lines(&appdata3.join("r.txt"), |res| {
            let _man = child_sandboxed(res, &panpak3, &tree3, &appdata3, None)?;
            let p: u16 = std::env::var("PANPAK_TPORT3").unwrap().parse().unwrap();
            let o: u16 = std::env::var("PANPAK_TPORT_OTHER")
                .unwrap()
                .parse()
                .unwrap();
            for (tag, port) in [("tcp_any_first", p), ("tcp_any_second", o)] {
                let c = std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                    std::time::Duration::from_secs(2),
                );
                res.push(format!("{tag}={}\n", if c.is_ok() { "ok" } else { "FAIL" }));
            }
            Ok(())
        });
        assert!(
            res3.contains("tcp_any_first=ok") && res3.contains("tcp_any_second=ok"),
            "network = true without ports must not filter:\n{res3}"
        );
        drop(listener);
        drop(listener2);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
        let _ = fs::remove_dir_all(&dir3);
    }

    /// A file that the app wrote is not started directly, unless the package says `exec_written`: a program copied into the folders of the
    /// app, into `/tmp` or into the shared `/dev/shm` is refused (EACCES); the same program in the tree and in `/usr` runs.
    #[test]
    fn a_program_the_app_wrote_is_not_executed_unless_exec_written_is_asked_for() {
        if !crate::testutil::alone() {
            return;
        }
        let run = |extra: &str, tag: &str| -> String {
            let (dir, panpak, tree, appdata) = fixture_tree(tag, extra);
            let res = fork_lines(&appdata.join("r.txt"), |res| {
                let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
                let try_run = |res: &mut Vec<String>, name: &str, folder: &Path| {
                    let target = folder.join(format!("wx-{}", std::process::id()));
                    let copied = fs::copy("/usr/bin/true", &target).is_ok();
                    let ran = copied && Command::new(&target).status().is_ok_and(|s| s.success());
                    let _ = fs::remove_file(&target);
                    res.push(format!(
                        "{name}={}\n",
                        if !copied {
                            "nocopy"
                        } else if ran {
                            "run"
                        } else {
                            "refused"
                        }
                    ));
                };
                try_run(res, "exec_data", &appdata);
                try_run(res, "exec_tmp", Path::new("/tmp"));
                let system = Command::new("/usr/bin/true")
                    .status()
                    .is_ok_and(|s| s.success());
                res.push(format!(
                    "exec_system={}\n",
                    if system { "run" } else { "refused" }
                ));
                Ok(())
            });
            let _ = fs::remove_dir_all(&dir);
            res
        };
        let default = run("", "wx-default");
        assert!(
            default.contains("exec_data=refused"),
            "a program written in the folder of the app was executed:\n{default}"
        );
        assert!(
            default.contains("exec_tmp=refused"),
            "a program written in /tmp was executed:\n{default}"
        );
        assert!(
            default.contains("exec_system=run"),
            "a program of the system no longer runs:\n{default}"
        );
        let asked = run("[permissions]\nexec_written = true\n", "wx-asked");
        assert!(
            asked.contains("exec_data=run") && asked.contains("exec_tmp=run"),
            "exec_written does not allow it:\n{asked}"
        );
    }

    /// Protected mode at a start: the manifest in memory loses the network and the direct start of the programs the app wrote when the installed revision is below the floor
    /// seen for the app, keeps them when the person turned the internet back on (the programs still go), and is left alone in every other case.
    #[test]
    fn a_version_below_the_floor_starts_without_the_network_and_without_written_programs() {
        let root =
            std::env::temp_dir().join(format!("panpak-protected-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let appdir = root.join("apps/org.example.hello");
        fs::create_dir_all(&appdir).unwrap();
        let pinned = |key: &str| {
            panpak_core::trust::modify(&appdir, |s| {
                s.roots = vec![key.to_string()];
                s.recovery = Some(format!("blake3:{}", "ab".repeat(32)));
            })
            .unwrap()
        };
        let (ours, theirs) = (
            "ed25519:8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c",
            "ed25519:8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394",
        );
        pinned(ours);
        let manifest = || -> panpak_core::Manifest {
            let text = fake_toml(
                ours,
                "[permissions]\nnetwork = true\nnetwork_allow_tcp = [443]\nexec_written = true\n",
            );
            toml::from_str(std::str::from_utf8(&text).unwrap()).unwrap()
        };
        let net = |m: &panpak_core::Manifest| {
            let p = m.permissions.as_ref().unwrap();
            (p.network, p.network_allow_tcp.clone(), p.exec_written)
        };
        let asked = (Some(true), Some(vec![443]), Some(true));
        let mut m = manifest();
        assert_eq!(protected_start(&mut m, &root, None).unwrap(), None);
        assert_eq!(net(&m), asked, "no floor seen: left alone");
        panpak_core::release::note_floor(&appdir, 1).unwrap();
        let mut m = manifest();
        assert_eq!(protected_start(&mut m, &root, None).unwrap(), None);
        assert_eq!(
            net(&m),
            asked,
            "the floor is the installed revision: left alone"
        );
        panpak_core::release::note_floor(&appdir, 2).unwrap();
        let mut m = manifest();
        assert_eq!(
            protected_start(&mut m, &root, None).unwrap(),
            Some(Protected::NoInternet)
        );
        assert_eq!(net(&m), (Some(false), None, Some(false)));
        panpak_core::release::set_internet_back_on(&appdir, true).unwrap();
        let mut m = manifest();
        assert_eq!(
            protected_start(&mut m, &root, None).unwrap(),
            Some(Protected::InternetBackOn)
        );
        assert_eq!(net(&m), (Some(true), Some(vec![443]), Some(false)));
        // The floor is that of the author who signed the installed app: a package of another key is not judged by it.
        pinned(theirs);
        let mut m = manifest();
        assert_eq!(protected_start(&mut m, &root, None).unwrap(), None);
        assert_eq!(net(&m), asked);
        // A record that cannot be read is not one without a floor: the start ends.
        fs::write(appdir.join(panpak_core::trust::FILE), "format=2\n").unwrap();
        assert!(protected_start(&mut manifest(), &root, None).is_err());
        // The start of an installed app gives the record that it has read; a floor that was set aside does not hold.
        let mut state = panpak_core::trust::State::parse("floor=2\n");
        let mut m = manifest();
        assert_eq!(
            protected_start(&mut m, &root, Some(&state)).unwrap(),
            Some(Protected::InternetBackOn)
        );
        state.waived_floor = 2;
        let mut m = manifest();
        assert_eq!(protected_start(&mut m, &root, Some(&state)).unwrap(), None);
        assert_eq!(net(&m), asked);
        fs::remove_dir_all(&appdir).unwrap();
        assert_eq!(protected_start(&mut manifest(), &root, None).unwrap(), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_tcp_filter_is_left_to_the_network_namespace_of_a_view_without_network() {
        // In the view an app that asks for no network has a network namespace with only `lo`: the filter of ports is not applied.
        assert!(loopback_only_view(true, false));
        // With any network asked for, the filter is the allow-list.
        assert!(!loopback_only_view(true, true));
        // Without the view (no bubblewrap) the filter is the only barrier: it stays.
        assert!(!loopback_only_view(false, false));
        assert!(!loopback_only_view(false, true));
    }

    #[test]
    fn sandbox_scope_signals_and_abstract_sockets() {
        if !crate::testutil::alone() {
            return;
        }
        if !require_abi(
            landlock::ABI::V6,
            "sandbox_scope_signals_and_abstract_sockets",
        ) {
            return;
        }
        let parent_pid = std::process::id();
        unsafe { std::env::set_var("PANPAK_PARENT_PID", parent_pid.to_string()) };
        // Parent abstract socket: the (scoped) child must not connect.
        let aname = format!("\0panpak-scope-{}", parent_pid);
        let afd = unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
            assert!(fd >= 0, "socket failed");
            let mut addr: libc::sockaddr_un = std::mem::zeroed();
            addr.sun_family = libc::AF_UNIX as u16;
            let bytes = aname.as_bytes();
            for (i, b) in bytes.iter().enumerate() {
                addr.sun_path[i] = *b as i8;
            }
            let len = (std::mem::size_of::<libc::sa_family_t>() + bytes.len()) as u32;
            assert_eq!(
                libc::bind(fd, &addr as *const _ as *const libc::sockaddr, len),
                0,
                "abstract bind failed"
            );
            assert_eq!(libc::listen(fd, 5), 0);
            fd
        };
        let (dir, panpak, tree, appdata) = fixture_tree("scope", "");
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
            // Signals: to self ok, to the parent (out of scope) denied.
            let self_ok = unsafe { libc::kill(std::process::id() as i32, 0) == 0 };
            res.push(format!(
                "sig_self={}\n",
                if self_ok { "ok" } else { "FAIL" }
            ));
            let ppid: i32 = std::env::var("PANPAK_PARENT_PID").unwrap().parse().unwrap();
            denied(res, "sig_parent", unsafe { libc::kill(ppid, 0) } != 0);
            // Abstract: connection denied by the scope.
            let cfd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
            let aname = format!("\0panpak-scope-{ppid}");
            let conn_ok = unsafe {
                let mut addr: libc::sockaddr_un = std::mem::zeroed();
                addr.sun_family = libc::AF_UNIX as u16;
                for (i, b) in aname.as_bytes().iter().enumerate() {
                    addr.sun_path[i] = *b as i8;
                }
                let len = (std::mem::size_of::<libc::sa_family_t>() + aname.len()) as u32;
                libc::connect(cfd, &addr as *const _ as *const libc::sockaddr, len) == 0
            };
            unsafe { libc::close(cfd) };
            denied(res, "abstract_conn", !conn_ok);
            Ok(())
        });
        assert!(res.contains("sig_self=ok"), "self-signal failed:\n{res}");
        assert!(
            res.contains("sig_parent=deny"),
            "out-of-scope signal allowed:\n{res}"
        );
        assert!(
            res.contains("abstract_conn=deny"),
            "abstract socket reachable:\n{res}"
        );
        unsafe { libc::close(afd) };
        let _ = dir;
    }

    #[test]
    fn x11_keeps_signal_scope() {
        if !crate::testutil::alone() {
            return;
        }
        if !require_abi(landlock::ABI::V6, "x11_keeps_signal_scope") {
            return;
        }
        let (dir, pkg, tree, appdata) = fixture_tree("x11-signal", "[permissions]\nx11 = true\n");
        let parent = std::process::id() as i32;
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            child_sandboxed(res, &pkg, &tree, &appdata, None)?;
            denied(res, "signal_parent", unsafe { libc::kill(parent, 0) } != 0);
            Ok(())
        });
        assert!(res.contains("signal_parent=deny"), "{res}");
        let _ = dir;
    }

    #[test]
    fn sandbox_unix_allow_path() {
        if !crate::testutil::alone() {
            return;
        }
        if !require_abi(landlock::ABI::V9, "sandbox_unix_allow_path") {
            return;
        }
        use std::os::unix::net::UnixListener;
        // Socket under store/ (outside every RW rule): denied without allow,
        // allowed with allow.
        for (tag, listed) in [("deny", false), ("allow", true)] {
            let dir = tmpdir(&format!("ux-{tag}"));
            // Outside /tmp, which the sandbox may write: a socket there passes without any socket rule.
            let outside = PathBuf::from(format!("/var/tmp/panpak-ux-{}-{tag}", std::process::id()));
            fs::create_dir_all(&outside).unwrap();
            let sock = outside.join("sock");
            let dsock = outside.join("dsock");
            let _listener = UnixListener::bind(&sock).unwrap();
            let _dgram = std::os::unix::net::UnixDatagram::bind(&dsock).unwrap();
            let extra = if listed {
                format!(
                    "[permissions]\nsockets_allow = [\"{}\", \"{}\"]\n",
                    sock.display(),
                    dsock.display()
                )
            } else {
                String::new()
            };
            let (panpak, tree, appdata) = fixture_tree_in(&dir, &extra);
            let var = format!("PANPAK_USOCK_{tag}");
            unsafe { std::env::set_var(&var, sock.to_str().unwrap()) };
            let dvar = format!("PANPAK_UDSOCK_{tag}");
            unsafe { std::env::set_var(&dvar, dsock.to_str().unwrap()) };
            let expect = if listed { "ok" } else { "deny" };
            let res = fork_lines(&appdata.join("r.txt"), |res| {
                let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
                let p = std::env::var(&var).unwrap();
                let ok = std::os::unix::net::UnixStream::connect(p).is_ok();
                res.push(format!("ux_{tag}={}\n", if ok { "ok" } else { "deny" }));
                let d = std::env::var(&dvar).unwrap();
                let ok = std::os::unix::net::UnixDatagram::unbound()
                    .and_then(|u| u.connect(d))
                    .is_ok();
                res.push(format!("uxd_{tag}={}\n", if ok { "ok" } else { "deny" }));
                Ok(())
            });
            assert!(
                res.contains(&format!("uxd_{tag}={expect}")),
                "unix datagram socket {tag}: {res}"
            );
            let _ = fs::remove_dir_all(&outside);
            assert!(
                res.contains(&format!("ux_{tag}={expect}")),
                "unix socket {tag}: {res}"
            );
            let _ = dir;
        }
    }

    /// .panpak file with arbitrary symlinks (+ one real file for valid targets).
    fn fake_panpak_with_links(
        dir: &Path,
        name: &str,
        links: &[(&str, &str)],
    ) -> (PathBuf, [u8; 32], Vec<Chunk>, Vec<Entry>) {
        let (sk, key) = test_keypair();
        let data = b"content";
        let comp = zstd::encode_all(&data[..], 3).unwrap();
        let chunks = vec![Chunk {
            hash: *blake3::hash(&data[..]).as_bytes(),
            off: b"FAKE-STUB".len() as u64,
            comp: comp.len() as u32,
            raw: data.len() as u32,
        }];
        let mut entries = vec![Entry {
            path: PathBuf::from("bin/hello"),
            mode: 0o755,
            kind: Kind::File { chunks: vec![0] },
            info: Default::default(),
        }];
        for (p, t) in links {
            entries.push(Entry {
                path: PathBuf::from(p),
                mode: 0o777,
                kind: Kind::Link(t.to_string()),
                info: Default::default(),
            });
        }
        let raw_index = encode_index(&chunks, &entries);
        let root = *blake3::hash(&raw_index).as_bytes();
        let path = sign_and_assemble(AssembleIn {
            dir,
            name,
            sk: &sk,
            key: &key,
            chunks: &chunks,
            chunk_blobs: &[comp],
            entries: &entries,
            manifest_extra: "",
        });
        (path, root, chunks, entries)
    }

    #[test]
    fn verify_accepts_valid_file() {
        let dir = tmpdir("ok");
        let (sk, key) = test_keypair();
        let (path, _toml, root) = fake_panpak(&dir, &sk, &key);
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert_eq!(ft.root, root);
        let (man, raw) = verify(&mut f, &ft).unwrap();
        assert_eq!(man.app.id, "org.example.hello");
        assert_eq!(blake3::hash(&raw).as_bytes(), &root);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_rejects_tampered_manifest() {
        let dir = tmpdir("tamper");
        let (sk, key) = test_keypair();
        let (path, toml, _root) = fake_panpak(&dir, &sk, &key);
        let mut bytes = fs::read(&path).unwrap();
        let pos = bytes.windows(toml.len()).position(|w| w == toml).unwrap();
        bytes[pos + 10] ^= 0x01;
        fs::write(&path, &bytes).unwrap();
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert!(verify(&mut f, &ft).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_rejects_non_adjacent_layout() {
        let dir = tmpdir("layout");
        let (sk, key) = test_keypair();
        let (path, _toml, _root) = fake_panpak(&dir, &sk, &key);
        let mut bytes = fs::read(&path).unwrap();
        let mut f = File::open(&path).unwrap();
        let ft0 = read_footer(&mut f).unwrap();
        // Ghost byte between index and manifest, with man_off bumped by +1:
        // index_off+index_len != man_off stays violated.
        bytes.insert((ft0.index_off + ft0.index_len) as usize, 0xFF);
        let fpos = bytes.len() - FOOTER_LEN as usize + 32;
        bytes[fpos..fpos + 8].copy_from_slice(&(ft0.man_off + 1).to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert!(verify(&mut f, &ft).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A fake package whose signature block is replaced by `block` (the file is rewritten and its footer is kept).
    /// What makes the block: the signature of the right message, the manifest and the root.
    type BlockMaker<'a> = &'a dyn Fn(&[u8; 64], &[u8], &[u8; 32]) -> Vec<u8>;

    fn with_block(tag: &str, block: BlockMaker) -> (PathBuf, PathBuf) {
        let dir = tmpdir(tag);
        let (sk, key) = test_keypair();
        let (path, toml, root) = fake_panpak(&dir, &sk, &key);
        let bytes = fs::read(&path).unwrap();
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        let sig = sk
            .sign(&panpak_core::package_message(1, 0, &root, &toml))
            .to_bytes();
        let mut out = bytes[..(ft.man_off + ft.man_len) as usize].to_vec();
        out.extend_from_slice(&block(&sig, &toml, &root));
        out.extend_from_slice(&bytes[bytes.len() - FOOTER_LEN as usize..]);
        let p2 = dir.join("rewritten.panpak");
        fs::write(&p2, &out).unwrap();
        (dir, p2)
    }

    fn entry(ty: u16, flags: u16, data: &[u8]) -> Vec<u8> {
        let mut e = Vec::new();
        e.extend_from_slice(&ty.to_le_bytes());
        e.extend_from_slice(&flags.to_le_bytes());
        e.extend_from_slice(&(data.len() as u32).to_le_bytes());
        e.extend_from_slice(data);
        e
    }

    fn verify_file(p: &Path) -> anyhow::Result<()> {
        let mut f = File::open(p).unwrap();
        let ft = read_footer(&mut f)?;
        verify(&mut f, &ft).map(|_| ())
    }

    fn code_of(e: &anyhow::Error) -> panpak_core::ErrorCode {
        panpak_core::code_of(e, panpak_core::ErrorCode::E1000)
    }

    #[test]
    fn a_signature_over_the_old_unlabeled_message_is_refused() {
        // manifest || root, as signed before the labels: a good signature of the wrong message.
        let (sk, _) = test_keypair();
        let (dir, p) = with_block("old-msg", &|_, toml, root| {
            let mut old = toml.to_vec();
            old.extend_from_slice(root);
            panpak_core::encode_sig_block(&sk.sign(&old).to_bytes())
        });
        assert_eq!(
            code_of(&verify_file(&p).unwrap_err()),
            panpak_core::ErrorCode::E1001
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_footer_version_and_flags_are_covered_by_the_signature() {
        let dir = tmpdir("covered");
        let (sk, key) = test_keypair();
        let (path, _toml, _root) = fake_panpak(&dir, &sk, &key);
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        verify(&mut f, &ft).unwrap();
        // A footer that says another version or flags (set by hand: the reader refuses them at the footer today, and the day it does not,
        // the signature still does).
        for (v, fl) in [(1u32, 1u32), (2, 0), (1, 0x8000_0000)] {
            let altered = Footer {
                version: v,
                flags: fl,
                ..ft.clone()
            };
            assert_eq!(
                code_of(&verify(&mut f, &altered).unwrap_err()),
                panpak_core::ErrorCode::E1001,
                "version {v} flags {fl:#x}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_signature_block_takes_unknown_entries_by_their_critical_bit() {
        // A good block: the package signature alone.
        let (dir, p) = with_block("blk-good", &|sig, _, _| panpak_core::encode_sig_block(sig));
        verify_file(&p).unwrap();
        let _ = fs::remove_dir_all(&dir);
        // An unknown entry that is not critical is ignored, before or after the signature.
        let (dir, p) = with_block("blk-noncrit", &|sig, _, _| {
            let mut b = entry(9, 0, b"a proof of some kind");
            b.extend_from_slice(&panpak_core::encode_sig_block(sig));
            b.extend_from_slice(&entry(10, 0, b""));
            b
        });
        verify_file(&p).unwrap();
        let _ = fs::remove_dir_all(&dir);
        // An unknown entry marked critical refuses the file and says what to do.
        let (dir, p) = with_block("blk-crit", &|sig, _, _| {
            let mut b = panpak_core::encode_sig_block(sig);
            b.extend_from_slice(&entry(9, 1, b"x"));
            b
        });
        let e = verify_file(&p).unwrap_err();
        assert_eq!(code_of(&e), panpak_core::ErrorCode::E0002);
        assert!(format!("{e:#}").contains("update panpak"), "{e:#}");
        let _ = fs::remove_dir_all(&dir);
        // The reserved types 2, 3 and 4 are unknown too: critical refuses.
        for ty in [2u16, 3, 4] {
            let (dir, p) = with_block("blk-reserved", &|sig, _, _| {
                let mut b = panpak_core::encode_sig_block(sig);
                b.extend_from_slice(&entry(ty, 1, b"x"));
                b
            });
            assert_eq!(
                code_of(&verify_file(&p).unwrap_err()),
                panpak_core::ErrorCode::E0002,
                "type {ty}"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_malformed_signature_block_is_refused() {
        type Make = Box<dyn Fn(&[u8; 64]) -> Vec<u8>>;
        type Case = (&'static str, Make);
        let cases: Vec<Case> = vec![
            (
                "two package signatures",
                Box::new(|s| {
                    [
                        panpak_core::encode_sig_block(s),
                        panpak_core::encode_sig_block(s),
                    ]
                    .concat()
                }),
            ),
            (
                "no package signature",
                Box::new(|_| entry(9, 0, &[0u8; 80])),
            ),
            (
                "package signature not critical",
                Box::new(|s| entry(1, 0, s)),
            ),
            (
                "package signature of 63 bytes",
                Box::new(|s| entry(1, 1, &s[..63])),
            ),
            (
                "flags not defined",
                Box::new(|s| [panpak_core::encode_sig_block(s), entry(9, 2, b"")].concat()),
            ),
            (
                "an extra byte after the entries",
                Box::new(|s| [panpak_core::encode_sig_block(s), vec![0u8]].concat()),
            ),
            (
                "an entry longer than the block",
                Box::new(|s| {
                    let mut b = panpak_core::encode_sig_block(s);
                    b.extend_from_slice(&entry(9, 0, &[0u8; 4])[..9]);
                    b
                }),
            ),
            (
                "a block over 64 KiB",
                Box::new(|s| {
                    [
                        panpak_core::encode_sig_block(s),
                        entry(9, 0, &vec![0u8; 64 * 1024]),
                    ]
                    .concat()
                }),
            ),
            ("the old 64 bytes with no block", Box::new(|s| s.to_vec())),
        ];
        for (name, make) in cases {
            let (dir, p) = with_block("blk-bad", &|sig, _, _| make(sig));
            let e = verify_file(&p).unwrap_err();
            assert!(
                matches!(
                    code_of(&e),
                    panpak_core::ErrorCode::E0003 | panpak_core::ErrorCode::E0002
                ),
                "{name}: {e:#}"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn verify_rejects_replaced_stub() {
        // Altered stub (first bytes): the signature stays valid but the file
        // must NOT be runnable/installable.
        let dir = tmpdir("stub-tamper");
        let data = b"hello-panpak-contents";
        let (path, _root, chunks, _entries) = fake_panpak_with_file(&dir, data);
        let mut bytes = fs::read(&path).unwrap();
        bytes[3] ^= 0xFF; // inside b"FAKE-STUB"
        fs::write(&path, &bytes).unwrap();
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        // The signature covers manifest+root: still valid (no stub in it).
        let (man, _raw) = verify(&mut f, &ft).unwrap();
        // But the stub identity check fails: no execution.
        let stub_len = chunks.iter().map(|c| c.off).min().unwrap_or(ft.index_off);
        assert!(panpak_core::verify_stub_range(&mut f, stub_len, &man).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Give back the write bit on folders so that a materialized tree can be removed.
    fn make_writable(p: &Path) {
        if let Ok(m) = fs::symlink_metadata(p) {
            if m.is_dir() {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
                for e in fs::read_dir(p).into_iter().flatten().flatten() {
                    make_writable(&e.path());
                }
            }
        }
    }

    /// A package of `n` small files, each with a chunk of its own.
    fn many_files_panpak(dir: &Path, n: usize) -> (PathBuf, [u8; 32], Vec<Chunk>, Vec<Entry>) {
        let (sk, key) = test_keypair();
        let (mut chunks, mut blobs, mut entries) = (Vec::new(), Vec::new(), Vec::new());
        let mut off = b"FAKE-STUB".len() as u64;
        for i in 0..n {
            let data = format!("file number {i} of the regression package").into_bytes();
            let comp = zstd::encode_all(&data[..], 3).unwrap();
            chunks.push(Chunk {
                hash: *blake3::hash(&data).as_bytes(),
                off,
                comp: comp.len() as u32,
                raw: data.len() as u32,
            });
            off += comp.len() as u64;
            blobs.push(comp);
            entries.push(Entry {
                path: PathBuf::from(format!("d{}/f{i}", i % 7)),
                mode: 0o644,
                kind: Kind::File {
                    chunks: vec![i as u32],
                },
                info: Default::default(),
            });
        }
        let raw_index = encode_index(&chunks, &entries);
        let root = *blake3::hash(&raw_index).as_bytes();
        let path = sign_and_assemble(AssembleIn {
            dir,
            name: "many.panpak",
            sk: &sk,
            key: &key,
            chunks: &chunks,
            chunk_blobs: &blobs,
            entries: &entries,
            manifest_extra: "",
        });
        (path, root, chunks, entries)
    }

    /// Defect 19: several starts at once on a store that is not materialized yet. They shared one
    /// `.partial` folder, and one removed it while another was writing (PANPAK-E2000, ENOENT).
    #[test]
    fn parallel_first_starts_all_succeed_and_build_the_tree_once() {
        let dir = tmpdir("mat-par");
        let (path, root, chunks, entries) = many_files_panpak(&dir, 400);
        let store = dir.join("store");
        for round in 0..3 {
            let store = store.join(format!("r{round}"));
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
            let results: Vec<Result<PathBuf>> = std::thread::scope(|sc| {
                let hs: Vec<_> = (0..8)
                    .map(|_| {
                        let (b, path, chunks, entries, store) =
                            (barrier.clone(), &path, &chunks, &entries, &store);
                        sc.spawn(move || {
                            let mut f = File::open(path).unwrap();
                            b.wait();
                            materialize(&mut f, store, &root, chunks, entries)
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            for r in &results {
                assert!(
                    r.is_ok(),
                    "round {round}: {:?}",
                    r.as_ref().err().map(|e| format!("{e:#}"))
                );
            }
            let tree = results[0].as_ref().unwrap().clone();
            assert!(results.iter().all(|r| r.as_ref().unwrap() == &tree));
            assert!(tree.join(".complete").exists());
            assert_eq!(
                fs::read(tree.join("d3/f10")).unwrap(),
                b"file number 10 of the regression package"
            );
            let left: Vec<_> = fs::read_dir(store.join("trees"))
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains("partial"))
                .collect();
            assert!(left.is_empty(), "temporary folders left behind: {left:?}");
        }
        make_writable(&dir);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_rebuilds_file_and_verifies_chunks() {
        let dir = tmpdir("mat-ok");
        let data = b"hello-panpak-contents";
        let (path, root, chunks, entries) = fake_panpak_with_file(&dir, data);
        let mut f = File::open(&path).unwrap();
        let tree = materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap();
        assert_eq!(fs::read(tree.join("bin/hello")).unwrap(), data);
        assert!(tree.join(".complete").exists());
        // A folder has the time of its list and a file the time of its content, both in the one span; the mark keeps the fixed time.
        use std::os::unix::fs::MetadataExt;
        for p in [tree.clone(), tree.join("bin")] {
            let t = fs::symlink_metadata(&p).unwrap().mtime();
            assert!(
                (TREE_MTIME..TREE_MTIME + FILE_TIME_SPAN as i64).contains(&t),
                "{}: {t}",
                p.display()
            );
        }
        assert_eq!(
            fs::symlink_metadata(tree.join(".complete"))
                .unwrap()
                .mtime(),
            TREE_MTIME
        );
        let t = fs::symlink_metadata(tree.join("bin/hello"))
            .unwrap()
            .mtime();
        assert!(
            (TREE_MTIME..TREE_MTIME + FILE_TIME_SPAN as i64).contains(&t),
            "{t}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Chunks held in memory, by hash: a source for the tests of `materialize_from`.
    struct MemChunks(std::collections::HashMap<[u8; 32], Vec<u8>>);

    impl ChunkSource for MemChunks {
        fn raw<'a>(
            &self,
            c: &Chunk,
            _dec: &mut ChunkDecoder,
            scratch: &'a mut Vec<u8>,
        ) -> Result<&'a [u8]> {
            let data = self
                .0
                .get(&c.hash)
                .context("no such chunk in the test source")?;
            scratch.clear();
            scratch.extend_from_slice(data);
            panpak_core::verify_chunk(c, scratch)?;
            Ok(scratch)
        }
    }

    /// An index and a source for files made of the given lists of chunks of `size` bytes each (the content of chunk `n` is `n` repeated with
    /// a changing byte, so that two chunks are never alike): `(name, mode, chunk numbers)`.
    fn mem_package(
        files: &[(&str, u32, &[u8])],
        size: usize,
    ) -> (Vec<Chunk>, Vec<Entry>, MemChunks) {
        let mut chunks: Vec<Chunk> = Vec::new();
        let mut data = std::collections::HashMap::new();
        let mut entries = Vec::new();
        for (name, mode, numbers) in files {
            let mut ids = Vec::new();
            for &n in *numbers {
                let bytes: Vec<u8> = (0..size)
                    .map(|i| {
                        (i as u8)
                            .wrapping_mul(7)
                            .wrapping_add(n)
                            .wrapping_add((i >> 8) as u8)
                    })
                    .collect();
                let hash = *blake3::hash(&bytes).as_bytes();
                let id = match chunks.iter().position(|c| c.hash == hash) {
                    Some(id) => id,
                    None => {
                        chunks.push(Chunk {
                            hash,
                            off: 0,
                            comp: 1,
                            raw: size as u32,
                        });
                        data.insert(hash, bytes);
                        chunks.len() - 1
                    }
                };
                ids.push(id as u32);
            }
            entries.push(Entry {
                path: PathBuf::from(name),
                mode: *mode,
                kind: Kind::File { chunks: ids },
                info: Default::default(),
            });
        }
        (chunks, entries, MemChunks(data))
    }

    #[test]
    fn a_file_is_rebuilt_from_a_patch_only_when_the_patch_and_the_old_file_match_their_signed_hashes(
    ) {
        let dir = tmpdir("patch-rebuild");
        let old_tree = dir.join("old");
        fs::create_dir_all(old_tree.join("bin")).unwrap();
        let mut s = 99u64;
        let base: Vec<u8> = (0..400_000)
            .map(|_| {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (s >> 33) as u8
            })
            .collect();
        let mut new = base.clone();
        for i in (0..new.len()).step_by(7000) {
            new[i] ^= 0x33;
        }
        fs::write(old_tree.join("bin/app"), &base).unwrap();
        // The chunks of the new file, as the index lists them.
        let mut chunks = Vec::new();
        let mut ids = Vec::new();
        for part in new.chunks(60_000) {
            ids.push(chunks.len() as u32);
            chunks.push(Chunk {
                hash: *blake3::hash(part).as_bytes(),
                off: 0,
                comp: 1,
                raw: part.len() as u32,
            });
        }
        let comp = panpak_core::patch::make(&base, &new, 9).unwrap();
        let p = panpak_core::patch::PatchRef {
            base: *blake3::hash(&base).as_bytes(),
            off: 0,
            len: comp.len() as u32,
            hash: *blake3::hash(&comp).as_bytes(),
        };
        let dl = dir.join("dl");
        fs::create_dir_all(dl.join("patches")).unwrap();
        fs::write(dl.join("patches").join(hex(&p.hash)), &comp).unwrap();
        let old_files: std::collections::HashSet<PathBuf> =
            [PathBuf::from("bin/app"), PathBuf::from("bin/libapp.so.1")]
                .into_iter()
                .collect();
        let old_names =
            panpak_core::patch::libraries_by_name(old_files.iter().map(|p| p.as_path()));
        let old_tree_fs = panpak_core::treefs::Tree::open(&old_tree).unwrap();
        let ps = PatchSource {
            dir: &dl,
            old_tree: &old_tree_fs,
            old_files: &old_files,
            old_names: &old_names,
        };
        let job = FileJob {
            dst: dir.join("x"),
            ids: &ids,
            mode: 0o755,
            rel: Path::new("bin/app"),
            patch: Some(p),
        };
        let run = |ps: &PatchSource, p: &panpak_core::patch::PatchRef| {
            let mut out = File::create(dir.join("out")).unwrap();
            rebuild_by_patch(ps, p, &job, &chunks, &mut out)
                .map(|()| fs::read(dir.join("out")).unwrap())
        };
        assert_eq!(run(&ps, &p).unwrap(), new);
        // A library that the new version renamed: the patch starts from the old name (the same file, found by its name without the version).
        fs::write(old_tree.join("bin/libapp.so.1"), &base).unwrap();
        let renamed = FileJob {
            dst: dir.join("y"),
            ids: &ids,
            mode: 0o755,
            rel: Path::new("bin/libapp.so.2"),
            patch: Some(p),
        };
        let mut out = File::create(dir.join("out2")).unwrap();
        rebuild_by_patch(&ps, &p, &renamed, &chunks, &mut out).unwrap();
        assert_eq!(fs::read(dir.join("out2")).unwrap(), new);
        // A patch file that is not the one that the index signs: refused before the decompressor sees it.
        let mut bad = comp.clone();
        bad[comp.len() / 2] ^= 1;
        fs::write(dl.join("patches").join(hex(&p.hash)), &bad).unwrap();
        assert!(format!("{:#}", run(&ps, &p).unwrap_err()).contains("does not match its hash"));
        fs::write(dl.join("patches").join(hex(&p.hash)), &comp).unwrap();
        // The installed file is not the one the patch starts from.
        let mut other = base.clone();
        other[10] ^= 1;
        fs::remove_file(old_tree.join("bin/app")).unwrap();
        fs::write(old_tree.join("bin/app"), &other).unwrap();
        assert!(format!("{:#}", run(&ps, &p).unwrap_err())
            .contains("not the one the patch starts from"));
        // The index says another content than the patch makes: the chunk check stops it.
        fs::write(old_tree.join("bin/app"), &base).unwrap();
        let mut wrong = chunks.clone();
        wrong[2].hash = [9u8; 32];
        let mut out = File::create(dir.join("out")).unwrap();
        assert!(rebuild_by_patch(&ps, &p, &job, &wrong, &mut out).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_file_is_a_blob_of_the_store_shared_by_trees_and_checked_when_it_is_reused() {
        use std::os::unix::fs::MetadataExt;
        let dir = tmpdir("large-shared");
        let store = dir.join("store");
        let numbers: Vec<u8> = (0..40).collect();
        let (c1, e1, s1) = mem_package(&[("lib/big.so", 0o755, &numbers)], 300_000);
        let t1 = materialize_from(&s1, &store, &[1u8; 32], &c1, &e1).unwrap();
        // The same file under another name and in another tree, and a source that has no chunks: nothing is decoded, the inode is the same.
        let (c2, e2, _s2) = mem_package(&[("other/dir/renamed.so", 0o755, &numbers)], 300_000);
        let empty = MemChunks(std::collections::HashMap::new());
        let t2 = materialize_from(&empty, &store, &[2u8; 32], &c2, &e2).unwrap();
        let (a, b) = (
            fs::metadata(t1.join("lib/big.so")).unwrap(),
            fs::metadata(t2.join("other/dir/renamed.so")).unwrap(),
        );
        assert_eq!(
            a.ino(),
            b.ino(),
            "one copy of the large file for both trees"
        );
        assert!(a.nlink() >= 3, "the blob and the two trees");
        assert_eq!(a.permissions().mode() & 0o777, 0o555);
        // No work folder is left in the store.
        assert!(fs::read_dir(store.join("blobs"))
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().starts_with(".work-")));
        // A large blob that is damaged is not inherited: with the chunks it is made again, without them the start fails.
        let blob = fs::read_dir(store.join("blobs"))
            .unwrap()
            .flatten()
            .find(|e| e.metadata().unwrap().len() > 8 << 20)
            .unwrap()
            .path();
        fs::set_permissions(&blob, fs::Permissions::from_mode(0o644)).unwrap();
        let mut bad = fs::read(&blob).unwrap();
        bad[1_000_000] ^= 0x01;
        fs::write(&blob, &bad).unwrap();
        assert!(materialize_from(&empty, &store, &[3u8; 32], &c2, &e2).is_err());
        let t4 = materialize_from(&s1, &store, &[4u8; 32], &c2, &e2).unwrap();
        let good = fs::read(t4.join("other/dir/renamed.so")).unwrap();
        assert_ne!(good, bad);
        assert_eq!(good.len(), 12_000_000);
        assert_ne!(
            fs::metadata(t4.join("other/dir/renamed.so")).unwrap().ino(),
            a.ino(),
            "a new blob, not the damaged one"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_has_the_time_of_its_content_the_same_in_every_tree_and_another_for_another_content() {
        use std::os::unix::fs::MetadataExt;
        let dir = tmpdir("content-time");
        let store = dir.join("store");
        // Version 1 and version 2 of an app: `keep` is the same, `change` is not, a folder and a link are there.
        let (c1, e1, s1) = mem_package(
            &[("lib/keep", 0o644, &[1, 2]), ("lib/change", 0o644, &[3])],
            1000,
        );
        let t1 = materialize_from(&s1, &store, &[1u8; 32], &c1, &e1).unwrap();
        let (c2, e2, s2) = mem_package(
            &[("lib/keep", 0o644, &[1, 2]), ("lib/change", 0o644, &[4])],
            1000,
        );
        let t2 = materialize_from(&s2, &store, &[2u8; 32], &c2, &e2).unwrap();
        let m = |t: &Path, f: &str| fs::symlink_metadata(t.join(f)).unwrap().mtime();
        assert_eq!(
            m(&t1, "lib/keep"),
            m(&t2, "lib/keep"),
            "the same content, the same time"
        );
        assert_ne!(
            m(&t1, "lib/change"),
            m(&t2, "lib/change"),
            "another content, another time"
        );
        // A folder has the time of its list: another list, another time.
        assert_ne!(
            m(&t1, "lib"),
            m(&t2, "lib"),
            "a folder whose list changed has another time"
        );
        for (t, f) in [
            (&t1, "lib/keep"),
            (&t1, "lib/change"),
            (&t2, "lib/change"),
            (&t1, "lib"),
            (&t2, "lib"),
        ] {
            let v = m(t, f);
            assert!(
                (TREE_MTIME..TREE_MTIME + FILE_TIME_SPAN as i64).contains(&v),
                "{f}: {v}"
            );
        }
        // The same list in another version and another store gives the same time.
        let (c3, e3, s3) = mem_package(
            &[("lib/keep", 0o644, &[1, 2]), ("lib/change", 0o644, &[3])],
            1000,
        );
        let t3 = materialize_from(&s3, &dir.join("store3"), &[3u8; 32], &c3, &e3).unwrap();
        assert_eq!(m(&t1, "lib"), m(&t3, "lib"), "the same list, the same time");
        // The time is the one of the name of the blob (so the same through the hard link), and it is the same on every run.
        assert_eq!(
            fs::metadata(t1.join("lib/keep")).unwrap().ino(),
            fs::metadata(t2.join("lib/keep")).unwrap().ino()
        );
        assert_eq!(content_mtime("00000000aaaa-644"), TREE_MTIME);
        assert_eq!(content_mtime("00000001aaaa-644"), TREE_MTIME + 1);
        assert_eq!(
            content_mtime("ffffffffaaaa-644"),
            TREE_MTIME + (0xffff_ffffu64 % FILE_TIME_SPAN) as i64
        );
        assert_eq!(
            content_mtime("zz"),
            TREE_MTIME,
            "a name that is not a hash gives the earliest time"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cache_of_a_folder_is_never_older_than_the_folder_or_any_folder_below() {
        use std::os::unix::fs::MetadataExt;
        let dir = tmpdir("cache-time");
        let (c, e, s) = mem_package(
            &[
                ("icons/hicolor/icon-theme.cache", 0o644, &[9]),
                ("icons/hicolor/16x16/apps/a.png", 0o644, &[1]),
                ("icons/hicolor/32x32/apps/b.png", 0o644, &[2]),
                ("icons/other/c.png", 0o644, &[3]),
            ],
            1000,
        );
        let tree = materialize_from(&s, &dir.join("store"), &[5u8; 32], &c, &e).unwrap();
        let m = |f: &str| fs::symlink_metadata(tree.join(f)).unwrap().mtime();
        let cache = m("icons/hicolor/icon-theme.cache");
        for d in [
            "icons/hicolor",
            "icons/hicolor/16x16",
            "icons/hicolor/16x16/apps",
            "icons/hicolor/32x32",
            "icons/hicolor/32x32/apps",
        ] {
            assert!(cache >= m(d), "the cache is older than {d}");
        }
        assert_eq!(
            cache,
            [
                "icons/hicolor",
                "icons/hicolor/16x16",
                "icons/hicolor/16x16/apps",
                "icons/hicolor/32x32",
                "icons/hicolor/32x32/apps"
            ]
            .iter()
            .map(|d| m(d))
            .max()
            .unwrap()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_start_that_does_not_fit_stops_before_it_writes() {
        let dir = tmpdir("room");
        let (c, e, s) = mem_package(&[("x", 0o644, &[1, 2, 3])], 1000);
        let store = dir.join("store");
        // `ensure_room` is what `make_files` calls with the size of the blobs that are not in the store.
        fs::create_dir_all(store.join("blobs")).unwrap();
        let err = ensure_room(&store.join("blobs"), u64::MAX / 2).unwrap_err();
        let said = format!("{err:#}");
        assert!(said.contains("not enough space in"), "{said}");
        assert!(said.contains("Nothing was changed."), "{said}");
        assert!(ensure_room(&store.join("blobs"), 0).is_ok());
        assert!(ensure_room(&store.join("blobs"), 1000).is_ok());
        // And a start that fits makes its tree.
        assert!(materialize_from(&s, &store, &[7u8; 32], &c, &e).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_file_is_made_by_several_threads_and_reads_back_whole() {
        let dir = tmpdir("large");
        // 40 chunks of 300,000 bytes: 12 MB, above the size that one thread assembles in memory; and a small file next to it.
        let numbers: Vec<u8> = (0..40).collect();
        let (chunks, entries, src) = mem_package(
            &[("big", 0o755, &numbers), ("small", 0o644, &[3, 4])],
            300_000,
        );
        let root = [9u8; 32];
        let tree = materialize_from(&src, &dir.join("store"), &root, &chunks, &entries).unwrap();
        let mut want = Vec::new();
        for &id in match &entries[0].kind {
            Kind::File { chunks } => chunks,
            _ => unreachable!(),
        } {
            want.extend_from_slice(src.0.get(&chunks[id as usize].hash).unwrap());
        }
        assert_eq!(
            fs::read(tree.join("big")).unwrap(),
            want,
            "the parts are written at their places"
        );
        assert_eq!(
            fs::metadata(tree.join("big")).unwrap().permissions().mode() & 0o777,
            0o555,
            "executable, not writable"
        );
        assert_eq!(fs::read(tree.join("small")).unwrap().len(), 600_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn blobs_are_named_by_the_chunks_and_a_file_that_is_there_is_only_linked() {
        let (chunks, entries, _src) = mem_package(
            &[
                ("a", 0o644, &[1, 2]),
                ("b", 0o644, &[1, 2]),
                ("c", 0o755, &[1, 2]),
                ("d", 0o644, &[2, 1]),
            ],
            1000,
        );
        let ids = |i: usize| match &entries[i].kind {
            Kind::File { chunks } => chunks.clone(),
            _ => unreachable!(),
        };
        assert_eq!(
            blob_name(&chunks, &ids(0), 0o644),
            blob_name(&chunks, &ids(1), 0o644),
            "same chunks, same blob"
        );
        assert_ne!(
            blob_name(&chunks, &ids(0), 0o644),
            blob_name(&chunks, &ids(2), 0o755),
            "the mode is part of the name"
        );
        assert_ne!(
            blob_name(&chunks, &ids(0), 0o644),
            blob_name(&chunks, &ids(3), 0o644),
            "the order of the chunks is part of the name"
        );
        let dir = tmpdir("blobs");
        let store = dir.join("store");
        let (c1, e1, s1) = mem_package(&[("lib", 0o644, &[1, 2, 3])], 4000);
        let t1 = materialize_from(&s1, &store, &[1u8; 32], &c1, &e1).unwrap();
        // A second tree with the same file (and one more): the file is the same inode, and nothing was decoded for it (a source that has no
        // chunks at all serves the file that is there).
        let (c2, e2, s2) = mem_package(&[("lib", 0o644, &[1, 2, 3])], 4000);
        let empty = MemChunks(std::collections::HashMap::new());
        let t2 = materialize_from(&empty, &store, &[2u8; 32], &c2, &e2).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::metadata(t1.join("lib")).unwrap().ino(),
            fs::metadata(t2.join("lib")).unwrap().ino()
        );
        assert_eq!(
            fs::read(t2.join("lib")).unwrap(),
            fs::read(t1.join("lib")).unwrap()
        );
        // A blob that is damaged is never inherited by a tree: it is replaced when the chunks are there, and the start fails when they are not.
        let blob = fs::read_dir(store.join("blobs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::set_permissions(&blob, fs::Permissions::from_mode(0o644)).unwrap();
        let mut bad = fs::read(&blob).unwrap();
        bad[0] ^= 0xff;
        fs::write(&blob, &bad).unwrap();
        assert!(
            materialize_from(&empty, &store, &[3u8; 32], &c2, &e2).is_err(),
            "a damaged blob and no chunks to make it again: nothing is linked"
        );
        let t4 = materialize_from(&s2, &store, &[4u8; 32], &c2, &e2).unwrap();
        assert_ne!(fs::read(t4.join("lib")).unwrap(), bad);
        assert_eq!(fs::read(t4.join("lib")).unwrap().len(), 12_000);
        assert_eq!(blake3::hash(&fs::read(t4.join("lib")).unwrap()), {
            let mut all = Vec::new();
            for n in [1u8, 2, 3] {
                all.extend_from_slice(
                    s2.0.values()
                        .find(|v| v[0] == (0u8.wrapping_add(n)))
                        .unwrap(),
                );
            }
            blake3::hash(&all)
        });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_update_takes_the_chunks_it_has_from_the_old_tree_and_the_rest_from_the_download() {
        let dir = tmpdir("staged");
        let store = dir.join("store");
        // Version 1 has chunks 1 2 3 in one file and 4 in another. Version 2 keeps the first file but for chunk 2, which changes to 5.
        let (c1, e1, s1) = mem_package(&[("lib", 0o644, &[1, 2, 3]), ("other", 0o644, &[4])], 5000);
        let old_tree = materialize_from(&s1, &store, &[1u8; 32], &c1, &e1).unwrap();
        let (c2, e2, s2) = mem_package(&[("lib", 0o644, &[1, 5, 3]), ("other", 0o644, &[4])], 5000);
        // The download folder holds the compressed chunk that the old tree does not have.
        let new_hash = *blake3::hash(s2.0.values().find(|v| v[0] == 5).unwrap()).as_bytes();
        let comp = zstd::encode_all(&s2.0[&new_hash][..], 3).unwrap();
        let mut c2 = c2;
        for c in c2.iter_mut() {
            if c.hash == new_hash {
                c.comp = comp.len() as u32;
            }
        }
        let dl = dir.join("download");
        fs::create_dir_all(&dl).unwrap();
        // Not there yet: an error that names the chunk.
        let staged = StagedChunks::new(Some(dl.clone()), Some((old_tree.as_path(), &c1, &e1)));
        let err = materialize_from(&staged, &store, &[2u8; 32], &c2, &e2).unwrap_err();
        assert!(format!("{err:#}").contains(&hex(&new_hash)), "{err:#}");
        // The chunk comes, but with the wrong size: refused.
        fs::write(dl.join(hex(&new_hash)), &comp[..comp.len() - 1]).unwrap();
        assert!(materialize_from(&staged, &store, &[2u8; 32], &c2, &e2).is_err());
        fs::write(dl.join(hex(&new_hash)), &comp).unwrap();
        let new_tree = materialize_from(&staged, &store, &[2u8; 32], &c2, &e2).unwrap();
        let mut want = Vec::new();
        for n in [1u8, 5, 3] {
            want.extend_from_slice(s2.0.values().find(|v| v[0] == n).unwrap());
        }
        assert_eq!(fs::read(new_tree.join("lib")).unwrap(), want);
        // A damaged file of the old tree is not used for the chunks it holds: they must come from the download.
        let mut damaged = fs::read(old_tree.join("other")).unwrap();
        damaged[10] ^= 1;
        fs::set_permissions(old_tree.join("other"), fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(old_tree.join("other"), &damaged).unwrap();
        let (c4, e4, _s4) = mem_package(&[("again", 0o644, &[4, 9])], 5000);
        let staged = StagedChunks::new(Some(dl.clone()), Some((old_tree.as_path(), &c1, &e1)));
        let err = materialize_from(&staged, &store, &[3u8; 32], &c4, &e4).unwrap_err();
        assert!(
            format!("{err:#}").contains("neither in the installed files nor in"),
            "{err:#}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_record_without_its_tree_stops_with_a_code_that_says_how_to_go_on() {
        let dir = tmpdir("no-tree");
        let err = existing_tree(&dir, &[7u8; 32]).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&err, ErrorCode::E2000),
            ErrorCode::E2007
        );
        assert!(format!("{err}").contains("panpak repair"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_makes_the_farm_link_and_check_farm_accepts_only_that() {
        let dir = tmpdir("farm-link");
        let (path, root, chunks, entries) = fake_panpak_with_file(&dir, b"x");
        let mut f = File::open(&path).unwrap();
        let store = dir.join("store");
        let tree = materialize(&mut f, &store, &root, &chunks, &entries).unwrap();
        let rh = hex(&root);
        let link = tree.join(panpak_core::libpath::FARM_LINK);
        assert_eq!(
            fs::read_link(&link).unwrap().to_str().unwrap(),
            format!("../../farms/{rh}")
        );
        let farm = store.join("farms").join(&rh);
        let code = |e: anyhow::Error| panpak_core::code_of(&e, ErrorCode::E2000);
        // The farm folder is made by the resolution; until then the link leads nowhere, and the check says so.
        assert_eq!(
            code(check_farm(&tree, &farm, &rh).unwrap_err()),
            ErrorCode::E2006
        );
        fs::create_dir_all(&farm).unwrap();
        check_farm(&tree, &farm, &rh).unwrap();
        // The farm is a link to another folder: refused.
        fs::remove_dir(&farm).unwrap();
        fs::create_dir_all(dir.join("other")).unwrap();
        std::os::unix::fs::symlink(dir.join("other"), &farm).unwrap();
        let err = check_farm(&tree, &farm, &rh).unwrap_err();
        assert_eq!(code(err), ErrorCode::E2006);
        fs::remove_file(&farm).unwrap();
        fs::create_dir_all(&farm).unwrap();
        // The link of the tree is another one, or gone: refused, with the path of the tree in the message.
        let mut p = fs::symlink_metadata(&tree).unwrap().permissions();
        p.set_mode(0o755);
        fs::set_permissions(&tree, p).unwrap();
        fs::remove_file(&link).unwrap();
        let err = check_farm(&tree, &farm, &rh).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&err, ErrorCode::E2000),
            ErrorCode::E2006
        );
        let text = format!("{err}");
        assert!(
            text.contains("is missing") && text.contains(&tree.display().to_string()),
            "{text}"
        );
        std::os::unix::fs::symlink("../../farms/other", &link).unwrap();
        assert_eq!(
            code(check_farm(&tree, &farm, &rh).unwrap_err()),
            ErrorCode::E2006
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_library_path_is_relative_and_there_is_no_absolute_list() {
        let dir = tmpdir("ld-env");
        let man: panpak_core::Manifest = toml::from_str(
            "[app]\nid = \"org.example.app\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/a\"\n",
        )
        .unwrap();
        let (path, root, chunks, entries) = fake_panpak_with_file(&dir, b"x");
        let mut f = File::open(&path).unwrap();
        let store = dir.join("store");
        let tree = materialize(&mut f, &store, &root, &chunks, &entries).unwrap();
        let rh = hex(&root);
        let farm = store.join("farms").join(&rh);
        fs::create_dir_all(&farm).unwrap();
        let mut plan = panpak_core::abi::Plan {
            loader: None,
            ld_path: vec![farm.clone(), tree.join("lib")],
            own_folder_first: false,
        };
        // No mark in the root of the tree: no value at all (there is no absolute list any more).
        assert!(library_path_env(&store, &tree, &root, &man, &plan)
            .unwrap()
            .is_none());
        // With the mark (a link in the root named for the id) the value is relative to the program.
        let mut p = fs::symlink_metadata(&tree).unwrap().permissions();
        p.set_mode(0o755);
        fs::set_permissions(&tree, p).unwrap();
        let name = panpak_core::libpath::link_name("org.example.app");
        std::os::unix::fs::symlink(".", tree.join(&name)).unwrap();
        let v = library_path_env(&store, &tree, &root, &man, &plan)
            .unwrap()
            .unwrap();
        assert_eq!(
            v.to_str().unwrap(),
            format!("/$ORIGIN/{name}/.farm:/$ORIGIN/{name}/lib")
        );
        // The libraries of the folders of the programs are the chosen ones: the folder of the program comes first.
        plan.own_folder_first = true;
        let v = library_path_env(&store, &tree, &root, &man, &plan)
            .unwrap()
            .unwrap();
        assert_eq!(
            v.to_str().unwrap(),
            format!("/$ORIGIN:/$ORIGIN/{name}/.farm:/$ORIGIN/{name}/lib")
        );
        // A program (an ELF entry) with no mark is refused: no absolute list to fall back on.
        let plan0 = panpak_core::abi::Plan {
            loader: None,
            ld_path: vec![farm.clone()],
            own_folder_first: false,
        };
        let man_elf: panpak_core::Manifest = toml::from_str(
            "[app]\nid = \"org.example.elf\"\nname = \"A\"\nversion = \"1\"\nentry = \"prog\"\n",
        )
        .unwrap();
        fs::write(tree.join("prog"), b"\x7fELF....").unwrap();
        let err = library_path_env_or_refuse(&store, &tree, &root, &man_elf, &plan0).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&err, ErrorCode::E2000),
            ErrorCode::E0009
        );
        assert!(format!("{err:#}").contains("make it again"), "{err:#}");
        // A script with no mark has no value, and is not refused.
        let man_script: panpak_core::Manifest = toml::from_str("[app]\nid = \"org.example.script\"\nname = \"A\"\nversion = \"1\"\nentry = \"bin/hello\"\n").unwrap();
        assert!(
            library_path_env_or_refuse(&store, &tree, &root, &man_script, &plan0)
                .unwrap()
                .is_none()
        );
        // And a damaged farm link stops the start instead of giving a value that leads nowhere.
        fs::remove_file(tree.join(".farm")).unwrap();
        let err = library_path_env(&store, &tree, &root, &man, &plan).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&err, ErrorCode::E2000),
            ErrorCode::E2006
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verification_errors_have_stable_codes() {
        let code = |e: anyhow::Error| panpak_core::code_of(&e, ErrorCode::E2000);
        let dir = tmpdir("codes");
        let (sk, key) = test_keypair();
        let (path, _toml, _root) = fake_panpak(&dir, &sk, &key);
        let good = fs::read(&path).unwrap();
        // Valid package verifies.
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert!(verify(&mut f, &ft).is_ok());
        // Flip a byte of the signature (the 64 bytes before the footer).
        let mut bad = good.clone();
        let n = bad.len();
        bad[n - 80 - 1] ^= 0x01;
        let p2 = dir.join("badsig.panpak");
        fs::write(&p2, &bad).unwrap();
        let mut f = File::open(&p2).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert_eq!(code(verify(&mut f, &ft).unwrap_err()), ErrorCode::E1001);
        // Wrong root in the footer (signature is over manifest || root).
        let mut bad = good.clone();
        bad[n - 80 + 48] ^= 0x01;
        let p3 = dir.join("badroot.panpak");
        fs::write(&p3, &bad).unwrap();
        let mut f = File::open(&p3).unwrap();
        let ft = read_footer(&mut f).unwrap();
        assert_eq!(code(verify(&mut f, &ft).unwrap_err()), ErrorCode::E1001);
        // Wrong magic.
        let mut bad = good.clone();
        bad[n - 80] ^= 0x01;
        let p4 = dir.join("badmagic.panpak");
        fs::write(&p4, &bad).unwrap();
        let mut f = File::open(&p4).unwrap();
        assert_eq!(code(read_footer(&mut f).unwrap_err()), ErrorCode::E0001);
        // A stub that differs from the signed one.
        let mut f = File::open(&path).unwrap();
        let ft = read_footer(&mut f).unwrap();
        let (man, _) = verify(&mut f, &ft).unwrap();
        let e = panpak_core::verify_stub_range(&mut f, 8, &man).unwrap_err();
        assert_eq!(code(e), ErrorCode::E1002);
        // A chunk that does not match its hash.
        let c = Chunk {
            hash: [1u8; 32],
            off: 0,
            comp: 1,
            raw: 3,
        };
        assert_eq!(
            code(panpak_core::verify_chunk(&c, b"abc").unwrap_err()),
            ErrorCode::E0005
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_rejects_corrupt_chunk() {
        let dir = tmpdir("mat-bad");
        let data = b"hello-panpak-contents-longer-for-cdc";
        let (path, root, chunks, entries) = fake_panpak_with_file(&dir, data);
        // Corrupts one byte of the compressed chunk: hash or zstd must fail.
        let mut bytes = fs::read(&path).unwrap();
        let off = chunks[0].off as usize;
        bytes[off + 2] ^= 0xFF;
        fs::write(&path, &bytes).unwrap();
        let mut f = File::open(&path).unwrap();
        assert!(materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_rejects_absolute_symlink() {
        let dir = tmpdir("link-abs");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "a.panpak", &[("evil", "/etc/passwd")]);
        let mut f = File::open(&path).unwrap();
        assert!(materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_rejects_parent_symlink() {
        let dir = tmpdir("link-dotdot");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "d.panpak", &[("sub/evil", "../../x")]);
        let mut f = File::open(&path).unwrap();
        assert!(materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_rejects_composite_symlink_chain() {
        // Individually harmless ("b/passwd", ".."), together they escape the root.
        let dir = tmpdir("link-chain");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "c.panpak", &[("a", "b/passwd"), ("b", "..")]);
        let mut f = File::open(&path).unwrap();
        assert!(materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Two links that are each inside lead out together: `x/b` leads to the root, and the `..` after it in `x/a` steps above
    /// it. A check that resolves `..` on the names (`x/b/../y` = `x/y`) accepted them; the kernel follows `b` first. The deeper
    /// pair climbs any number of levels. Each is refused, and nothing is left in the store's trees.
    #[test]
    fn materialize_rejects_links_that_leave_together() {
        for (tag, links) in [
            ("pair", vec![("x/b", ".."), ("x/a", "b/../y")]),
            (
                "deep",
                vec![("d1/d2/d3/b", "../../.."), ("d1/d2/d3/a", "b/../../../y")],
            ),
            ("dir", vec![("x/b", ".."), ("x/a", "b/../outside/f")]),
            // Through `.farm`, which install adds to the root and which leads out of the tree.
            ("farm", vec![("x/b", ".."), ("x/a", "b/.farm/../../..")]),
        ] {
            let dir = tmpdir(&format!("link-pair-{tag}"));
            let (path, root, chunks, entries) = fake_panpak_with_links(&dir, "p.panpak", &links);
            let mut f = File::open(&path).unwrap();
            let e =
                materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).expect_err(tag);
            assert!(
                format!("{e:#}").contains("symlink chain escapes root"),
                "{tag}: {e:#}"
            );
            assert!(!dir.join("store/trees").join(hex(&root)).exists(), "{tag}");
            let _ = fs::remove_dir_all(&dir);
        }
        // A loop of links.
        let dir = tmpdir("link-pair-loop");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "l.panpak", &[("l1", "l2"), ("l2", "l1")]);
        let mut f = File::open(&path).unwrap();
        let e = materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap_err();
        assert!(
            format!("{e:#}").contains("symlink chain too long or cyclic"),
            "{e:#}"
        );
        let _ = fs::remove_dir_all(&dir);
        // A link named `.complete` (the runtime's mark), even one to a name that does not exist: refused, nothing made through it.
        let dir = tmpdir("link-complete");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "c.panpak", &[(".complete", "made")]);
        let mut f = File::open(&path).unwrap();
        let e = materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap_err();
        assert!(format!("{e:#}").contains("keeps for its mark"), "{e:#}");
        let _ = fs::remove_dir_all(&dir);
        // A link that only leads to the root, and one through it that stays inside, are kept.
        let dir = tmpdir("link-pair-ok");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "k.panpak", &[("x/b", ".."), ("x/a", "b/x/b")]);
        let mut f = File::open(&path).unwrap();
        materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    /// The entry of an installed tree changed by hand into a link out of the tree is not opened, and the start says how to repair the app.
    #[test]
    fn an_entry_that_leads_out_of_the_tree_is_not_started() {
        let dir = tmpdir("entry-out");
        let tree = dir.join("tree");
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(dir.join("outside"), b"\x7fELF and more").unwrap();
        std::os::unix::fs::symlink("../../outside", tree.join("bin/app")).unwrap();
        let e = is_elf(&tree, Path::new("bin/app"), "org.example.app").unwrap_err();
        assert_eq!(
            e.to_string(),
            "bin/app: a link on the way leads out of the tree of the app, so the program is not started; repair the app with: panpak repair org.example.app"
        );
        fs::write(tree.join("bin/real"), b"\x7fELF and more").unwrap();
        assert!(is_elf(&tree, Path::new("bin/real"), "org.example.app").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_accepts_relative_symlink() {
        let dir = tmpdir("link-ok");
        let (path, root, chunks, entries) =
            fake_panpak_with_links(&dir, "o.panpak", &[("latest", "bin/hello")]);
        let mut f = File::open(&path).unwrap();
        let tree = materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap();
        assert_eq!(
            fs::read_link(tree.join("latest")).unwrap(),
            PathBuf::from("bin/hello")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_accepts_inner_parent_symlink() {
        // Leading "../" staying inside the root (real Kdenlive case):
        // usr/translations/x -> ../share/... == usr/share/...
        let dir = tmpdir("link-inside");
        let (path, root, chunks, entries) = fake_panpak_with_links(
            &dir,
            "i.panpak",
            &[(
                "usr/translations/karchive6_qt.qm",
                "../share/locale/ru/LC_MESSAGES/karchive6_qt.qm",
            )],
        );
        let mut f = File::open(&path).unwrap();
        let tree = materialize(&mut f, &dir.join("store"), &root, &chunks, &entries).unwrap();
        assert_eq!(
            fs::read_link(tree.join("usr/translations/karchive6_qt.qm")).unwrap(),
            PathBuf::from("../share/locale/ru/LC_MESSAGES/karchive6_qt.qm")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn abi_parse_ldconfig_and_glob() {
        let sample = "ldconfig mock\n\tlibgtk-3.so.0 (libc6,x86-64) => /lib/x86_64-linux-gnu/libgtk-3.so.0\n\tlibc.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libc.so.6\n";
        let m = abi::parse_ldconfig(sample);
        assert_eq!(
            m["libgtk-3.so.0"],
            PathBuf::from("/lib/x86_64-linux-gnu/libgtk-3.so.0")
        );
        assert!(abi::glob_match("libGL*", "libGL.so.1"));
        assert!(!abi::glob_match("libGL*", "libEGL.so.1"));
        assert!(!abi::glob_match("*vulkan*", "libvulkan.so.1")); // Prefix/suffix only.
        assert!(abi::glob_match("libc.so.6", "libc.so.6"));
    }

    #[test]
    fn abi_decide_host_bundle_prefer() {
        use abi::{decide, Source};
        use std::collections::HashMap;
        let host: HashMap<String, PathBuf> = [("a.so", "/lib/a.so"), ("gl.so", "/lib/gl.so")]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let bund: HashMap<String, PathBuf> = [
            ("a.so", "lib/a.so"),
            ("b.so", "lib/b.so"),
            ("gl.so", "lib/gl.so"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        // The included copy wins when the package has one; the system copy when it does not.
        let d = decide(
            &["a.so".into(), "b.so".into(), "c.so".into()],
            &[],
            &[],
            &host_c(&host),
            &bund,
        )
        .unwrap();
        assert!(d.contains(&("a.so".into(), Source::Bundled("lib/a.so".into()))));
        assert!(d.contains(&("b.so".into(), Source::Bundled("lib/b.so".into()))));
        assert!(d.contains(&("c.so".into(), Source::Host("/lib/c.so".into()))));
        // prefer_host present even in the bundle: stays host.
        let d = decide(&["gl.so".into()], &["gl*".to_string()], &[], &host, &bund).unwrap();
        assert!(d.contains(&("gl.so".into(), Source::Host("/lib/gl.so".into()))));
        // prefer_host missing on the host: error, never substituted.
        assert!(decide(
            &["missing.so".into()],
            &["missing*".to_string()],
            &[],
            &host,
            &bund
        )
        .is_err());
        // needs missing everywhere: error.
        assert!(decide(&["nope.so".into()], &[], &[], &host, &bund).is_err());
        // A library that only modules ask for: left out when nothing provides it, not an error.
        let d = decide(&["nope.so".into()], &[], &["nope*".into()], &host, &bund).unwrap();
        assert!(d.is_empty());
    }

    /// `host` plus a library `c.so` that the bundle does not have.
    fn host_c(
        host: &std::collections::HashMap<String, PathBuf>,
    ) -> std::collections::HashMap<String, PathBuf> {
        let mut h = host.clone();
        h.insert("c.so".into(), "/lib/c.so".into());
        h
    }

    /// A table of cases for the bundle-first rule: (libraries needed, in the system, in the bundle,
    /// expected source of the first one). `H` system, `B` bundled.
    #[test]
    fn abi_bundle_first_table() {
        use abi::{decide, decide_with, Source};
        use std::collections::HashMap;
        let map = |names: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            names
                .iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let who = |name: &str, host: &[&str], bund: &[&str]| -> char {
            let d = decide(
                &[name.to_string()],
                &[],
                &[],
                &map(host, "/usr/lib"),
                &map(bund, "lib"),
            )
            .unwrap();
            match &d.iter().find(|(n, _)| n == name).expect("decided").1 {
                Source::Host(_) => 'H',
                Source::Bundled(_) => 'B',
            }
        };
        // (name, in the system, in the bundle, expected)
        let table: &[(&str, &[&str], &[&str], char)] = &[
            (
                "libSoundTouch.so.1",
                &["libSoundTouch.so.1"],
                &["libSoundTouch.so.1"],
                'B',
            ),
            ("libfoo.so.1", &["libfoo.so.1"], &[], 'H'),
            ("libfoo.so.1", &[], &["libfoo.so.1"], 'B'),
            // glibc: the system wins even when the bundle has the library but no libc.
            ("libm.so.6", &["libm.so.6"], &["libm.so.6"], 'H'),
            (
                "libpthread.so.0",
                &["libpthread.so.0"],
                &["libpthread.so.0"],
                'H',
            ),
            (
                "libnss_files.so.2",
                &["libnss_files.so.2"],
                &["libnss_files.so.2"],
                'H',
            ),
            ("libm.so.6", &[], &["libm.so.6"], 'B'),
            // Graphics stack: the system wins, and the bundle is the fallback (libglvnd moves as one family: `abi_glvnd_family_table`).
            (
                "libvulkan.so.1",
                &["libvulkan.so.1"],
                &["libvulkan.so.1"],
                'H',
            ),
            ("libgbm.so.1", &["libgbm.so.1"], &["libgbm.so.1"], 'H'),
            ("libdrm.so.2", &["libdrm.so.2"], &["libdrm.so.2"], 'H'),
            (
                "libdrm_amdgpu.so.1",
                &["libdrm_amdgpu.so.1"],
                &["libdrm_amdgpu.so.1"],
                'H',
            ),
            (
                "libnvidia-glcore.so.550",
                &["libnvidia-glcore.so.550"],
                &["libnvidia-glcore.so.550"],
                'H',
            ),
            (
                "libxcb-dri3.so.0",
                &["libxcb-dri3.so.0"],
                &["libxcb-dri3.so.0"],
                'H',
            ),
            // The libraries internal to Mesa are on neither list (the build refuses them): a package made by hand that carries one uses its copy.
            ("libglapi.so.0", &["libglapi.so.0"], &["libglapi.so.0"], 'B'),
            (
                "libxcb-dri2.so.0",
                &["libxcb-dri2.so.0"],
                &["libxcb-dri2.so.0"],
                'B',
            ),
            ("libvulkan.so.1", &[], &["libvulkan.so.1"], 'B'),
            // The Wayland client libraries go with the host's EGL: always the system copy, the bundle only as the fallback.
            (
                "libwayland-client.so.0",
                &["libwayland-client.so.0"],
                &["libwayland-client.so.0"],
                'H',
            ),
            (
                "libwayland-egl.so.1",
                &["libwayland-egl.so.1"],
                &["libwayland-egl.so.1"],
                'H',
            ),
            (
                "libwayland-cursor.so.0",
                &["libwayland-cursor.so.0"],
                &["libwayland-cursor.so.0"],
                'H',
            ),
            (
                "libwayland-client.so.0",
                &[],
                &["libwayland-client.so.0"],
                'B',
            ),
            // Not on the list: the included copy wins.
            (
                "libasound.so.2",
                &["libasound.so.2"],
                &["libasound.so.2"],
                'B',
            ),
            (
                "libfreetype.so.6",
                &["libfreetype.so.6"],
                &["libfreetype.so.6"],
                'B',
            ),
        ];
        for (name, host, bund, want) in table {
            assert_eq!(
                who(name, host, bund),
                *want,
                "{name} host={host:?} bundle={bund:?}"
            );
        }
        // libstdc++ and libgcc_s follow the choice made from the symbol versions; the bundled
        // copy without a choice; the only copy when there is just one.
        let both = |prefs: &HashMap<String, bool>, n: &str| -> char {
            let d = decide_with(
                &[n.to_string()],
                &[],
                &[],
                &map(&[n], "/usr/lib"),
                &map(&[n], "lib"),
                prefs,
            )
            .unwrap();
            if matches!(d[0].1, Source::Host(_)) {
                'H'
            } else {
                'B'
            }
        };
        let none = HashMap::new();
        let host_pref = HashMap::from([
            ("libstdc++.so.6".to_string(), true),
            ("libgcc_s.so.1".to_string(), false),
        ]);
        assert_eq!(both(&none, "libstdc++.so.6"), 'B');
        assert_eq!(both(&host_pref, "libstdc++.so.6"), 'H');
        assert_eq!(both(&host_pref, "libgcc_s.so.1"), 'B');
        assert_eq!(who("libstdc++.so.6", &["libstdc++.so.6"], &[]), 'H');
        assert_eq!(who("libstdc++.so.6", &[], &["libstdc++.so.6"]), 'B');
        // prefer_host: always the system.
        assert!(
            !decide(
                &["libSoundTouch.so.1".into()],
                &[],
                &["libSoundTouch*".into()],
                &map(&["libSoundTouch.so.1"], "/usr/lib"),
                &map(&["libSoundTouch.so.1"], "lib")
            )
            .unwrap()
            .is_empty(),
            "present: decided as usual"
        );
        let d = decide(
            &["libSoundTouch.so.1".into()],
            &["libSoundTouch*".into()],
            &[],
            &map(&["libSoundTouch.so.1"], "/usr/lib"),
            &map(&["libSoundTouch.so.1"], "lib"),
        )
        .unwrap();
        assert!(matches!(d[0].1, Source::Host(_)));
        // A bundle with its own glibc (B-world) keeps everything in the bundle, graphics included
        // (it is the case of a package for musl or an old system; prefer_host opts out).
        let d = decide(
            &["libc.so.6".into(), "libGL.so.1".into(), "libz.so.1".into()],
            &[],
            &[],
            &map(&["libc.so.6", "libGL.so.1", "libz.so.1"], "/usr/lib"),
            &map(&["libc.so.6", "libGL.so.1", "libz.so.1"], "lib"),
        )
        .unwrap();
        assert!(
            d.iter().all(|(_, s)| matches!(s, Source::Bundled(_))),
            "{d:?}"
        );
    }

    /// libglvnd: the members (libGLdispatch and every name that the package carries or asks for) all from the system when it has all of them,
    /// otherwise all from the package; never a mix, also for the names that nothing asked for (they are in the farm for a `dlopen`).
    #[test]
    fn abi_glvnd_family_table() {
        use abi::{decide, Source, GLVND_FAMILY};
        use std::collections::HashMap;
        let map = |names: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            names
                .iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let all: Vec<&str> = GLVND_FAMILY.to_vec();
        let ubuntu: Vec<&str> = all
            .iter()
            .copied()
            .filter(|n| *n != "libOpenGL.so.0")
            .collect();
        let no_gles1: Vec<&str> = all
            .iter()
            .copied()
            .filter(|n| *n != "libGLESv1_CM.so.1")
            .collect();
        // The five that the AppImage of FreeCAD carries, and a system that has them and libGLESv2 but not libGLESv1_CM (this host).
        let five: Vec<&str> = all[..5].to_vec();
        let five_and_gles2: Vec<&str> = all
            .iter()
            .copied()
            .filter(|n| *n != "libGLESv1_CM.so.1")
            .collect();
        let five_without_opengl: Vec<&str> = five
            .iter()
            .copied()
            .filter(|n| *n != "libOpenGL.so.0")
            .collect();
        // The sources of the seven names, in the order of GLVND_FAMILY ('-' when not decided), or "error".
        let sources = |needs: &[&str], host: &[&str], bund: &[&str]| -> String {
            let needs: Vec<String> = needs.iter().map(|n| n.to_string()).collect();
            let mut host = host.to_vec();
            host.push("libz.so.1");
            match decide(&needs, &[], &[], &map(&host, "/usr/lib"), &map(bund, "lib")) {
                Err(_) => "error".to_string(),
                Ok(d) => GLVND_FAMILY
                    .iter()
                    .map(|g| match d.iter().find(|(n, _)| n == g) {
                        Some((_, Source::Host(_))) => 'H',
                        Some((_, Source::Bundled(_))) => 'B',
                        None => '-',
                    })
                    .collect(),
            }
        };
        // (case, needs, in the system, in the package, expected sources of the seven names)
        type Case<'a> = (
            &'a str,
            &'a [&'a str],
            &'a [&'a str],
            &'a [&'a str],
            &'a str,
        );
        let table: &[Case] = &[
            ("complete system: all from the system", &["libOpenGL.so.0"], &all, &all, "HHHHHHH"),
            ("complete system, the app needs EGL only: all from the system", &["libEGL.so.1"], &all, &all, "HHHHHHH"),
            ("incomplete system (no libOpenGL): all from the package", &["libOpenGL.so.0"], &ubuntu, &all, "BBBBBBB"),
            ("incomplete system, the app needs only names the system has: all from the package", &["libGL.so.1"], &ubuntu, &all, "BBBBBBB"),
            ("no dispatcher on the system: all from the package", &["libEGL.so.1"], &[], &all, "BBBBBBB"),
            ("a system with one member missing, one that nothing asks for (libGLESv1_CM): all from the package", &["libEGL.so.1"], &no_gles1, &all, "BBBBBBB"),
            ("nothing asks for it, the package carries it, complete system: all from the system", &["libz.so.1"], &all, &all, "HHHHHHH"),
            ("nothing asks for it, the package carries it, incomplete system: all from the package", &["libz.so.1"], &ubuntu, &all, "BBBBBBB"),
            ("an old package without the family, complete system: libGLdispatch and the name from the system", &["libGL.so.1"], &all, &[], "HH-----"),
            ("an old package without the family, incomplete system that has the name: libGLdispatch and the name from the system", &["libGL.so.1"], &ubuntu, &[], "HH-----"),
            ("(1) a package with a part of the family, the system has all those members: all from the system", &five, &five_and_gles2, &five, "HHHHH--"),
            ("(2) a package with a part of the family, the system misses one of them: all from the package", &five, &five_without_opengl, &five, "BBBBB--"),
            ("(3) a member that the app asks for is neither in the package nor on the system: the start is refused", &["libGLESv2.so.2"], &five, &five, "error"),
            ("an old package without the family, the name is missing: error", &["libOpenGL.so.0"], &ubuntu, &[], "error"),
            ("a part of the family in the package, incomplete system: error, never a mix", &["libOpenGL.so.0"], &ubuntu, &["libOpenGL.so.0"], "error"),
        ];
        for (case, needs, host, bund, want) in table {
            assert_eq!(sources(needs, host, bund), *want, "{case}");
        }
        // (3) says which library is missing, with the message of a missing library.
        let e = decide(
            &["libGLESv2.so.2".into()],
            &[],
            &[],
            &map(&five, "/usr/lib"),
            &map(&five, "lib"),
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("libGLESv2.so.2 missing on the host and not included in the tree"),
            "{e}"
        );
        // A package with its own glibc keeps its own dispatchers.
        let mut bund = all.clone();
        bund.push("libc.so.6");
        let needs = vec!["libc.so.6".to_string(), "libGL.so.1".to_string()];
        let d = decide(
            &needs,
            &[],
            &[],
            &map(&bund, "/usr/lib"),
            &map(&bund, "lib"),
        )
        .unwrap();
        assert!(
            d.iter().all(|(_, s)| matches!(s, Source::Bundled(_))),
            "{d:?}"
        );
        // Each name is decided once (a second decision by the rule of each name would make the farm mix: `apply` keeps the last link).
        let needs: Vec<String> = ["libOpenGL.so.0", "libEGL.so.1", "libz.so.1"]
            .iter()
            .map(|n| n.to_string())
            .collect();
        let mut host_z = all.clone();
        host_z.push("libz.so.1");
        let mut ubuntu_z = ubuntu.clone();
        ubuntu_z.push("libz.so.1");
        for (host, side) in [(&host_z, "host"), (&ubuntu_z, "bundle")] {
            let d = decide(&needs, &[], &[], &map(host, "/usr/lib"), &map(&all, "lib")).unwrap();
            for g in GLVND_FAMILY {
                let found: Vec<_> = d.iter().filter(|(n, _)| n == g).collect();
                assert_eq!(found.len(), 1, "{g} decided {} times ({side})", found.len());
                let from_host = matches!(found[0].1, Source::Host(_));
                assert_eq!(from_host, side == "host", "{g} ({side})");
            }
        }
        // A choice of the symbol check on a name of the family is ignored: the family stays with the side decided.
        let prefs: HashMap<String, bool> = [("libOpenGL.so.0".to_string(), false)].into();
        let d = abi::decide_with(
            &needs,
            &[],
            &[],
            &map(&host_z, "/usr/lib"),
            &map(&all, "lib"),
            &prefs,
        )
        .unwrap();
        assert!(
            d.iter()
                .filter(|(n, _)| GLVND_FAMILY.contains(&n.as_str()))
                .all(|(_, s)| matches!(s, Source::Host(_))),
            "{d:?}"
        );
        // prefer_host on the whole family: all the members from the system, also the ones the package carries and nothing asked for.
        let pref: Vec<String> = vec!["libGL*".into(), "libOpenGL*".into(), "libEGL*".into()];
        let d = decide(
            &["libEGL.so.1".into()],
            &pref,
            &[],
            &map(&all, "/usr/lib"),
            &map(&all, "lib"),
        )
        .unwrap();
        assert_eq!(
            d.iter()
                .filter(|(n, s)| GLVND_FAMILY.contains(&n.as_str()) && matches!(s, Source::Host(_)))
                .count(),
            7,
            "{d:?}"
        );
        assert!(decide(
            &["libEGL.so.1".into()],
            &pref,
            &[],
            &map(&ubuntu, "/usr/lib"),
            &map(&all, "lib")
        )
        .unwrap_err()
        .to_string()
        .contains("prefer_host but missing on the host"));
        // A member that only a module asks for and that neither side has does not stop the start.
        let d = decide(
            &["libGL.so.1".into(), "libGLESv1_CM.so.1".into()],
            &[],
            &["libGLESv1_CM.so.1".into()],
            &map(&five, "/usr/lib"),
            &map(&five, "lib"),
        )
        .unwrap();
        assert!(
            !d.iter().any(|(n, _)| n == "libGLESv1_CM.so.1")
                && d.iter().any(|(n, _)| n == "libGL.so.1"),
            "{d:?}"
        );
        // prefer_host on a part of the family that the package carries: an error.
        let e = decide(
            &["libGL.so.1".into()],
            &["libGL.so.1".into()],
            &[],
            &map(&all, "/usr/lib"),
            &map(&all, "lib"),
        )
        .unwrap_err();
        assert!(e.to_string().contains("moves whole"), "{e}");
    }

    /// GLib, GTK, GStreamer and FFmpeg move whole: all included or all from the system.
    #[test]
    fn abi_atomic_families_table() {
        use abi::{decide, family_of, Source};
        use std::collections::HashMap;
        let map = |names: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            names
                .iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let needs =
            |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        let sources = |names: &[&str], host: &[&str], bund: &[&str]| -> String {
            decide(
                &needs(names),
                &[],
                &[],
                &map(host, "/usr/lib"),
                &map(bund, "lib"),
            )
            .unwrap()
            .iter()
            .map(|(_, s)| {
                if matches!(s, Source::Host(_)) {
                    'H'
                } else {
                    'B'
                }
            })
            .collect()
        };
        let glib = ["libglib-2.0.so.0", "libgobject-2.0.so.0", "libgio-2.0.so.0"];
        // The bundle has every GLib library the app needs: the bundle.
        assert_eq!(sources(&glib, &glib, &glib), "BBB");
        // The bundle has only libglib (older) and the system all three: the whole family from the system.
        assert_eq!(sources(&glib, &glib, &glib[..1]), "HHH");
        // Neither side has the whole family: per library, the included one first (mix only if unavoidable).
        assert_eq!(sources(&glib, &glib[1..], &glib[..1]), "BHH");
        // Only the system has them: the system.
        assert_eq!(sources(&glib, &glib, &[]), "HHH");
        // GTK with GDK, GdkPixbuf, ATK, Pango, Cairo.
        let gtk = [
            "libgtk-3.so.0",
            "libgdk-3.so.0",
            "libgdk_pixbuf-2.0.so.0",
            "libatk-1.0.so.0",
            "libpango-1.0.so.0",
            "libcairo.so.2",
        ];
        assert_eq!(sources(&gtk, &gtk, &gtk), "BBBBBB");
        assert_eq!(sources(&gtk, &gtk, &gtk[..3]), "HHHHHH");
        let gtk4 = ["libgtk-4.so.1", "libgdk_pixbuf-2.0.so.0"];
        assert_eq!(sources(&gtk4, &gtk4, &gtk4[1..]), "HH");
        // GStreamer: libgst*.
        let gst = [
            "libgstreamer-1.0.so.0",
            "libgstbase-1.0.so.0",
            "libgstvideo-1.0.so.0",
        ];
        assert_eq!(sources(&gst, &gst, &gst[..2]), "HHH");
        assert_eq!(sources(&gst, &gst, &gst), "BBB");
        // FFmpeg: all or nothing.
        let ff = [
            "libavcodec.so.60",
            "libavformat.so.60",
            "libavutil.so.58",
            "libswscale.so.7",
        ];
        assert_eq!(sources(&ff, &ff, &ff[..3]), "HHHH");
        assert_eq!(sources(&ff, &ff, &ff), "BBBB");
        // A library of no family is not tied to them.
        assert_eq!(
            sources(
                &["libz.so.1", "libglib-2.0.so.0"],
                &["libz.so.1", "libglib-2.0.so.0"],
                &["libz.so.1"]
            ),
            "BH"
        );
        // Membership.
        for (n, fam) in [
            ("libglib-2.0.so.0", Some("GLib")),
            ("libgmodule-2.0.so.0", Some("GLib")),
            ("libgtk-x11-2.0.so.0", Some("GTK")),
            ("libgdk-3.so.0", Some("GTK")),
            ("libatspi.so.0", Some("GTK")),
            ("libpangocairo-1.0.so.0", Some("GTK")),
            ("libgstapp-1.0.so.0", Some("GStreamer")),
            ("libavfilter.so.9", Some("FFmpeg")),
            ("libswresample.so.4", Some("FFmpeg")),
            ("libQt6Core.so.6", Some("Qt6")),
            ("libKF5Auth.so.5", Some("Qt5")),
            ("libz.so.1", None),
            ("libcairo.so.1", None),
        ] {
            assert_eq!(family_of(n), fam, "{n}");
        }
    }

    /// A choice from the symbol check: it moves a library that has two copies, but never the ones the
    /// system must win, and not in a bundle with its own glibc.
    #[test]
    fn abi_symbol_check_choices_are_applied_with_limits() {
        use abi::{decide_with, Source};
        use std::collections::HashMap;
        let map = |names: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            names
                .iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let both = ["libfoo.so.1", "libvulkan.so.1", "libm.so.6"];
        let needs: Vec<String> = both.iter().map(|n| n.to_string()).collect();
        let prefs: HashMap<String, bool> = both.iter().map(|n| (n.to_string(), true)).collect();
        let d = decide_with(
            &needs,
            &[],
            &[],
            &map(&both, "/usr/lib"),
            &map(&both, "lib"),
            &prefs,
        )
        .unwrap();
        // libfoo follows the choice (system); libvulkan and libm are the system's anyway.
        assert!(d.iter().all(|(_, s)| matches!(s, Source::Host(_))));
        let back: HashMap<String, bool> = both.iter().map(|n| (n.to_string(), false)).collect();
        let d = decide_with(
            &needs,
            &[],
            &[],
            &map(&both, "/usr/lib"),
            &map(&both, "lib"),
            &back,
        )
        .unwrap();
        // The choice "bundled" is honoured for libfoo only: libvulkan and libm stay with the system.
        assert!(
            matches!(d[0].1, Source::Bundled(_))
                && matches!(d[1].1, Source::Host(_))
                && matches!(d[2].1, Source::Host(_)),
            "{d:?}"
        );
        // prefer_host is stronger than a choice.
        let d = decide_with(
            &needs,
            &["libfoo*".into()],
            &[],
            &map(&both, "/usr/lib"),
            &map(&both, "lib"),
            &back,
        )
        .unwrap();
        assert!(matches!(d[0].1, Source::Host(_)));
        // A library that only modules ask for is decided like any other when something provides it; it is left out only when nothing does.
        let d = decide_with(
            &needs,
            &[],
            &["libfoo*".into()],
            &map(&both, "/usr/lib"),
            &map(&both, "lib"),
            &prefs,
        )
        .unwrap();
        assert!(d.iter().any(|(n, _)| n == "libfoo.so.1"));
        // A bundle with its own glibc ignores the choices: everything is the bundle's.
        let w = ["libc.so.6", "libfoo.so.1"];
        let wn: Vec<String> = w.iter().map(|n| n.to_string()).collect();
        let d = decide_with(&wn, &[], &[], &map(&w, "/usr/lib"), &map(&w, "lib"), &prefs).unwrap();
        assert!(
            d.iter().all(|(_, s)| matches!(s, Source::Bundled(_))),
            "{d:?}"
        );
    }

    #[test]
    fn abi_glibc_family_is_atomic() {
        use abi::{decide, Source};
        use std::collections::HashMap;
        // Bundle with complete 2.36 glibc, host with 2.39: the whole family goes
        // from the bundle (loader included), never mixed.
        let host: HashMap<String, PathBuf> = [
            ("libc.so.6", "/lib/libc.so.6"),
            ("libm.so.6", "/lib/libm.so.6"),
            ("gtk.so", "/lib/gtk.so"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        let bund: HashMap<String, PathBuf> = [
            ("libc.so.6", "lib/libc.so.6"),
            ("libm.so.6", "lib/libm.so.6"),
            ("gtk.so", "lib/gtk.so"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        let d = decide(
            &["libc.so.6".into(), "libm.so.6".into(), "gtk.so".into()],
            &[],
            &[],
            &host,
            &bund,
        )
        .unwrap();
        assert!(d.contains(&("libc.so.6".into(), Source::Bundled("lib/libc.so.6".into()))));
        assert!(d.contains(&("libm.so.6".into(), Source::Bundled("lib/libm.so.6".into()))));
        // B-world: gtk too (in the bundle) comes from the bundle, not the host.
        assert!(d.contains(&("gtk.so".into(), Source::Bundled("lib/gtk.so".into()))));
        // Incomplete family in the bundle: explicit error, no silent mix.
        let mut incomplete = bund.clone();
        incomplete.remove("libm.so.6");
        assert!(decide(&["libm.so.6".into()], &[], &[], &host, &incomplete).is_err());
        // Without libc in the bundle: normal behavior (host).
        let mut no_libc = bund.clone();
        no_libc.remove("libc.so.6");
        no_libc.remove("libm.so.6");
        let d = decide(&["libc.so.6".into()], &[], &[], &host, &no_libc).unwrap();
        assert!(d.contains(&("libc.so.6".into(), Source::Host("/lib/libc.so.6".into()))));
    }

    #[test]
    fn abi_qt_family_is_atomic() {
        use abi::{decide, Source};
        use std::collections::HashMap;
        // Bundle with complete Qt6, host with partial/old Qt6: the whole family goes
        // from the bundle, never mixed (private symbols are not
        // compatible across builds: Qt_PRIVATE_API).
        let host: HashMap<String, PathBuf> = [
            ("libQt6Core.so.6", "/lib/libQt6Core.so.6"),
            ("libQt6Xml.so.6", "/lib/libQt6Xml.so.6"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        let bund: HashMap<String, PathBuf> = [
            ("libQt6Core.so.6", "lib/libQt6Core.so.6"),
            ("libQt6Xml.so.6", "lib/libQt6Xml.so.6"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        let d = decide(
            &["libQt6Core.so.6".into(), "libQt6Xml.so.6".into()],
            &[],
            &[],
            &host,
            &bund,
        )
        .unwrap();
        assert!(d.contains(&(
            "libQt6Core.so.6".into(),
            Source::Bundled("lib/libQt6Core.so.6".into())
        )));
        assert!(d.contains(&(
            "libQt6Xml.so.6".into(),
            Source::Bundled("lib/libQt6Xml.so.6".into())
        )));
        // Bundle without QtCore (thin bundle on system Qt): everything from the host.
        let thin: HashMap<String, PathBuf> = [("libQt6Xml.so.6", "lib/libQt6Xml.so.6")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
            .collect();
        let d = decide(
            &["libQt6Core.so.6".into(), "libQt6Xml.so.6".into()],
            &[],
            &[],
            &host,
            &thin,
        )
        .unwrap();
        assert!(d.contains(&(
            "libQt6Core.so.6".into(),
            Source::Host("/lib/libQt6Core.so.6".into())
        )));
        assert!(d.contains(&(
            "libQt6Xml.so.6".into(),
            Source::Host("/lib/libQt6Xml.so.6".into())
        )));
        // prefer_host stays supreme even inside the family.
        let d = decide(
            &["libQt6Core.so.6".into()],
            &["libQt6Core*".to_string()],
            &[],
            &host,
            &bund,
        )
        .unwrap();
        assert!(d.contains(&(
            "libQt6Core.so.6".into(),
            Source::Host("/lib/libQt6Core.so.6".into())
        )));
        // Incomplete bundle (a KF member missing) but complete host:
        // the whole family from the host, never mixed.
        let mut partial = bund.clone();
        partial.remove("libQt6Xml.so.6");
        let d = decide(
            &["libQt6Core.so.6".into(), "libQt6Xml.so.6".into()],
            &[],
            &[],
            &host,
            &partial,
        )
        .unwrap();
        assert!(d.contains(&(
            "libQt6Core.so.6".into(),
            Source::Host("/lib/libQt6Core.so.6".into())
        )));
        assert!(d.contains(&(
            "libQt6Xml.so.6".into(),
            Source::Host("/lib/libQt6Xml.so.6".into())
        )));
    }

    #[test]
    fn split_stub_flags_open() {
        let dir = tmpdir("flags");
        let file = dir.join("a.txt");
        fs::write(&file, b"x").unwrap();
        let canon = fs::canonicalize(&file).unwrap();
        let args = vec![
            "--network-unfiltered".to_string(),
            "--panpak-open".to_string(),
            file.to_string_lossy().into_owned(),
            "--".to_string(),
            "x".to_string(),
        ];
        let (unfiltered, open, app) = split_stub_flags(args).unwrap();
        // The mark of the menu entry never reaches the app; a file of that name, after it, does.
        let mark = panpak_core::fullaccess::FROM_DESKTOP;
        let (_, none, kept) =
            split_stub_flags([mark, "/home/u/x", mark].map(String::from).to_vec()).unwrap();
        assert!(none.is_none() && kept == ["/home/u/x", mark]);
        assert!(unfiltered);
        assert_eq!(
            open,
            Some((
                canon.clone(),
                OpenGrant {
                    write: true,
                    rename: false
                }
            ))
        );
        assert_eq!(app, vec!["--".to_string(), "x".to_string()]);
        assert!(split_stub_flags(vec!["--panpak-open".to_string()]).is_err());
        // A folder is not a file: refused, for reading too.
        for extra in [None, Some("--panpak-open-readonly")] {
            let mut a = vec![
                "--panpak-open".to_string(),
                dir.to_string_lossy().into_owned(),
            ];
            a.extend(extra.map(str::to_string));
            let e = format!("{:#}", split_stub_flags(a).unwrap_err());
            assert!(e.contains("not a regular file"), "{e}");
        }
        // Protected mode: a start that opens a file the app may change, or whose flags cannot be read, is not told that the app is kept in.
        let f = file.to_string_lossy().into_owned();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(opens_writable(&s(&["--panpak-open", &f])));
        assert!(opens_writable(&s(&[
            "--panpak-open",
            &f,
            "--panpak-open-rename"
        ])));
        assert!(!opens_writable(&s(&[
            "--panpak-open",
            &f,
            "--panpak-open-readonly"
        ])));
        assert!(!opens_writable(&s(&[
            "--panpak-open",
            &f,
            "--panpak-open-readonly",
            "--panpak-open-readonly"
        ])));
        assert!(!opens_writable(&s(&["one", "two"])));
        assert!(
            opens_writable(&s(&["--panpak-open"])),
            "a reading that fails"
        );
        assert!(
            opens_writable(&s(&[
                "--panpak-open",
                &dir.to_string_lossy(),
                "--panpak-open-readonly"
            ])),
            "a folder"
        );
        assert!(split_stub_flags(vec!["--panpak-open-readonly".to_string()]).is_err());
        assert!(split_stub_flags(vec!["--panpak-open-rename".to_string()]).is_err());
        let ro = split_stub_flags(vec![
            "--panpak-open".to_string(),
            file.to_string_lossy().into_owned(),
            "--panpak-open-readonly".to_string(),
        ])
        .unwrap();
        assert_eq!(
            ro.1,
            Some((
                canon.clone(),
                OpenGrant {
                    write: false,
                    rename: false
                }
            )),
            "read only on request"
        );
        assert!(split_stub_flags(vec![
            "--panpak-open".to_string(),
            file.to_string_lossy().into_owned(),
            "--panpak-open-readonly".to_string(),
            "--panpak-open-rename".to_string()
        ])
        .is_err());
        let old = split_stub_flags(vec![
            "--panpak-open".to_string(),
            file.to_string_lossy().into_owned(),
            "--panpak-open-write".to_string(),
        ])
        .unwrap_err();
        assert!(panpak_core::render(&old, ErrorCode::E2000)
            .contains("--panpak-open-write is no longer needed"));
        // Usage messages: say what is missing, no internal traces.
        let e = split_stub_flags(vec!["--panpak-open".to_string()]).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&e, ErrorCode::E2000),
            ErrorCode::E5002,
            "open"
        );
        let e = split_stub_flags(vec!["--panpak-open-readonly".to_string()]).unwrap_err();
        assert_eq!(
            panpak_core::code_of(&e, ErrorCode::E2000),
            ErrorCode::E5001,
            "readonly"
        );
        let m = panpak_core::render(&e, ErrorCode::E2000);
        assert!(
            !m.contains("Os {") && !m.contains("panicked"),
            "internal trace: {m}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_open_file_only_that_one() {
        if !crate::testutil::alone() {
            return;
        }
        // Fixture outside /tmp/appdata/tree: the `open` rule must
        // cover only the exact file, even in the same folder.
        let (dir, panpak, tree, appdata) = fixture_tree("open-ro", "");
        let outside = outside_tmpdir("open-ro");
        let docs = outside.join("docs");
        fs::create_dir_all(&docs).unwrap();
        // The granted file contains spaces and special characters.
        let note = docs.join("spaces and (parens) [1].txt");
        fs::write(&note, b"content\n").unwrap();
        let sibling = docs.join("secret.txt");
        fs::write(&sibling, b"top-secret\n").unwrap();
        // Symlink to a non-granted path (same folder, other file).
        std::os::unix::fs::symlink(&sibling, docs.join("link-outside")).unwrap();
        // Hardlink to a NON-granted inode (same file as the sibling, other path):
        // stays denied like the target.
        std::fs::hard_link(&sibling, docs.join("secret-copy")).unwrap();
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(
                res,
                &panpak,
                &tree,
                &appdata,
                Some((
                    &note,
                    OpenGrant {
                        write: false,
                        rename: false,
                    },
                )),
            )?;
            let ok = |p: &std::path::Path| std::fs::read(p).is_ok();
            let no = |p: &std::path::Path| std::fs::read(p).is_err();
            res.push(format!(
                "open_granted={}\n",
                if ok(&note) { "ok" } else { "FAIL" }
            ));
            denied(res, "open_sibling", no(&sibling));
            denied(res, "open_symlink_out", no(&docs.join("link-outside")));
            denied(res, "open_hardlink_alias", no(&docs.join("secret-copy")));
            // Write denied (RO): both on the granted file and elsewhere.
            let no_w = std::fs::OpenOptions::new().write(true).open(&note).is_err();
            denied(res, "write_granted_ro", no_w);
            let no_create = std::fs::File::create(docs.join("new.txt")).is_err();
            denied(res, "create_sibling", no_create);
            Ok(())
        });
        assert!(
            res.contains("open_granted=ok"),
            "granted file with spaces/special characters unreadable:\n{res}"
        );
        for op in [
            "open_sibling",
            "open_symlink_out",
            "open_hardlink_alias",
            "write_granted_ro",
            "create_sibling",
        ] {
            assert!(
                res.contains(&format!("{op}=deny")),
                "{op} NOT blocked:\n{res}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn sandbox_open_file_is_saved_in_place_by_default_and_its_folder_stays_closed() {
        if !crate::testutil::alone() {
            return;
        }
        use std::io::Write as _;
        let (dir, panpak, tree, appdata) = fixture_tree("open-rw", "");
        let outside = outside_tmpdir("open-rw");
        let target = outside.join("written.txt");
        fs::write(&target, b"v0\n").unwrap();
        let elsewhere = outside.join("elsewhere.txt");
        fs::write(&elsewhere, b"x\n").unwrap();
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(
                res,
                &panpak,
                &tree,
                &appdata,
                Some((
                    &target,
                    OpenGrant {
                        write: true,
                        rename: false,
                    },
                )),
            )?;
            let ok_w = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&target)
                .and_then(|mut o| o.write_all(b"v1\n").map(|_| ()))
                .is_ok();
            res.push(format!(
                "write_granted={}\n",
                if ok_w { "ok" } else { "FAIL" }
            ));
            let no_elsewhere = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&elsewhere)
                .is_err();
            denied(res, "write_elsewhere", no_elsewhere);
            denied(res, "read_elsewhere", std::fs::read(&elsewhere).is_err());
            // Save in place (what a program does with Ctrl+S): rewrite the file and flush it. The default grant is this file and no more.
            let saved = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&target)
                .and_then(|mut o| o.write_all(b"v2\n").and_then(|_| o.sync_all()))
                .is_ok();
            res.push(format!(
                "save_in_place={}\n",
                if saved { "ok" } else { "FAIL" }
            ));
            // A save by a temporary file and a rename needs the folder: not given (only `--write-rename` gives it).
            denied(
                res,
                "temp_file_in_folder",
                std::fs::File::create(outside.join("written.txt.tmp")).is_err(),
            );
            denied(
                res,
                "rename_over_file",
                std::fs::rename(&elsewhere, &target).is_err(),
            );
            denied(res, "remove_file", std::fs::remove_file(&target).is_err());
            Ok(())
        });
        assert!(
            res.contains("write_granted=ok"),
            "granted write failed:\n{res}"
        );
        assert!(
            res.contains("write_elsewhere=deny"),
            "write elsewhere allowed:\n{res}"
        );
        assert!(
            res.contains("read_elsewhere=deny"),
            "read elsewhere allowed:\n{res}"
        );
        assert!(
            res.contains("save_in_place=ok"),
            "the file could not be saved in place:\n{res}"
        );
        for op in ["temp_file_in_folder", "rename_over_file", "remove_file"] {
            assert!(
                res.contains(&format!("{op}=deny")),
                "{op} NOT blocked:\n{res}"
            );
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"v2\n");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn sandbox_open_rename_without_reading_neighbours() {
        if !crate::testutil::alone() {
            return;
        }
        use std::io::Write as _;
        // Atomic-save pattern (temp+rename): granted only with rename,
        // no reading/listing of neighbors.
        let (dir, panpak, tree, appdata) = fixture_tree("open-rename", "");
        let outside = outside_tmpdir("open-rename");
        let target = outside.join("doc.txt");
        fs::write(&target, b"v0\n").unwrap();
        let sibling = outside.join("neighbour.txt");
        fs::write(&sibling, b"private\n").unwrap();
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(
                res,
                &panpak,
                &tree,
                &appdata,
                Some((
                    &target,
                    OpenGrant {
                        write: false,
                        rename: true,
                    },
                )),
            )?;
            // Atomic save on the granted file: create tmp, write, rename.
            let tmp = outside.join("doc.txt.tmp");
            let created = std::fs::File::create(&tmp).is_ok();
            let written = created
                && std::fs::OpenOptions::new()
                    .write(true)
                    .open(&tmp)
                    .and_then(|mut o| o.write_all(b"v1\n").map(|_| ()))
                    .is_ok();
            let renamed = written && std::fs::rename(&tmp, &target).is_ok();
            res.push(format!(
                "atomic_save={}\n",
                if renamed { "ok" } else { "FAIL" }
            ));
            denied(res, "sib_read", std::fs::read(&sibling).is_err());
            denied(res, "sib_list", std::fs::read_dir(&outside).is_err());
            Ok(())
        });
        assert!(res.contains("atomic_save=ok"), "atomic save failed:\n{res}");
        assert!(res.contains("sib_read=deny"), "neighbor readable:\n{res}");
        assert!(
            res.contains("sib_list=deny"),
            "directory can be listed:\n{res}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"v1\n");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn sandbox_open_rename_denied_without_flag() {
        if !crate::testutil::alone() {
            return;
        }
        // Without rename, the temp+rename pattern is denied (fail-closed).
        let (dir, panpak, tree, appdata) = fixture_tree("open-norename", "");
        let outside = outside_tmpdir("open-norename");
        let target = outside.join("doc.txt");
        fs::write(&target, b"v0\n").unwrap();
        let res = fork_lines(&appdata.join("r.txt"), |res| {
            let _man = child_sandboxed(
                res,
                &panpak,
                &tree,
                &appdata,
                Some((
                    &target,
                    OpenGrant {
                        write: true,
                        rename: false,
                    },
                )),
            )?;
            let tmp = outside.join("doc.txt.tmp");
            denied(res, "tmp_create", std::fs::File::create(&tmp).is_err());
            Ok(())
        });
        assert!(
            res.contains("tmp_create=deny"),
            "temp can be created without rename:\n{res}"
        );
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn private_tmp_writable_and_var_tmp_denied() {
        if !crate::testutil::alone() {
            return;
        }
        use std::io::Write as _;
        // Under sandbox: SQLite-style (O_EXCL 0600 like etilqs_*) ok in the
        // private tmp folder, denied in /var/tmp (default-deny).
        let (dir, panpak, tree, appdata) = fixture_tree("private-tmp-sandbox", "");
        let private_tmp = appdata.join("tmp");
        fs::create_dir_all(&private_tmp).unwrap();
        let results = appdata.join("results.txt");
        let res = fork_lines(&results, |res| {
            let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
            let probe = private_tmp.join("etilqs_probe");
            let ok_tmp = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&probe)
                .and_then(|mut o| o.write_all(b"x").map(|_| ()))
                .is_ok();
            res.push(format!(
                "privatetmp={}\n",
                if ok_tmp { "ok" } else { "FAIL" }
            ));
            denied(
                res,
                "vartmp",
                File::create(format!("/var/tmp/panpak-privatetmp-{}", std::process::id())).is_err(),
            );
            Ok(())
        });
        assert!(
            res.contains("privatetmp=ok"),
            "private tmp not writable:\n{res}"
        );
        assert!(
            res.contains("vartmp=deny"),
            "/var/tmp writable in sandbox:\n{res}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The ioctl right on devices (Landlock V5): refused on the plain nodes, kept on the terminal and the GPU.
    #[test]
    fn sandbox_device_ioctl_only_where_named() {
        if !crate::testutil::alone() {
            return;
        }
        if !require_abi(landlock::ABI::V5, "sandbox_device_ioctl_only_where_named") {
            return;
        }
        let (dir, panpak, tree, appdata) = fixture_tree("dev-ioctl", "");
        let results = appdata.join("results.txt");
        let res = fork_lines(&results, |res| {
            let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
            // TCGETS: a device that allows the ioctl answers ENOTTY (or 0); Landlock refuses with EACCES.
            let ioctl_errno = |path: &str| -> Option<i32> {
                let f = fs::OpenOptions::new().read(true).open(path).ok()?;
                let mut buf = [0u8; 64];
                // SAFETY: TCGETS writes at most a `struct termios` (60 bytes) into the buffer.
                let r = unsafe { libc::ioctl(f.as_raw_fd(), libc::TCGETS as _, buf.as_mut_ptr()) };
                Some(if r == 0 {
                    0
                } else {
                    std::io::Error::last_os_error().raw_os_error().unwrap_or(-1)
                })
            };
            for node in ["/dev/null", "/dev/zero", "/dev/urandom"] {
                match ioctl_errno(node) {
                    Some(e) => res.push(format!(
                        "{node}={}\n",
                        if e == libc::EACCES { "deny" } else { "ALLOW" }
                    )),
                    None => res.push(format!("{node}=missing\n")),
                }
            }
            // The terminal: only when the test has one.
            if let Some(e) = ioctl_errno("/dev/tty") {
                res.push(format!(
                    "tty={}\n",
                    if e == libc::EACCES { "DENY" } else { "ok" }
                ));
            }
            // The GPU: only when there is a render node the user may open.
            if let Some(node) = fs::read_dir("/dev/dri").ok().and_then(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .find(|p| p.to_string_lossy().contains("renderD"))
            }) {
                if let Some(e) = ioctl_errno(&node.to_string_lossy()) {
                    res.push(format!(
                        "dri={}\n",
                        if e == libc::EACCES { "DENY" } else { "ok" }
                    ));
                }
            }
            Ok(())
        });
        for node in ["/dev/null", "/dev/zero", "/dev/urandom"] {
            assert!(
                res.contains(&format!("{node}=deny")),
                "ioctl on {node} not refused:\n{res}"
            );
        }
        assert!(
            !res.contains("tty=DENY"),
            "ioctl on /dev/tty refused:\n{res}"
        );
        assert!(
            !res.contains("dri=DENY"),
            "ioctl on the render node refused:\n{res}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// `/dev` can be listed only in the view and only with camera nodes: the host's `/dev` would name every device of the machine.
    #[test]
    fn sandbox_dev_is_listed_only_in_the_view_with_cameras() {
        if !crate::testutil::alone() {
            return;
        }
        let (dir, panpak, tree, appdata) = fixture_tree("dev-list", "");
        for (tag, in_view, cameras) in [("noview", false, true), ("nocam", true, false)] {
            let results = appdata.join(format!("results-{tag}.txt"));
            let res = fork_lines(&results, |res| {
                let mut f = File::open(&panpak).map_err(|_| "open panpak")?;
                let ft = read_footer(&mut f).map_err(|_| "footer")?;
                let (man, _) = verify(&mut f, &ft).map_err(|_| "verify")?;
                let access = Access {
                    rw: vec![appdata.to_path_buf()],
                    cameras: if cameras {
                        vec![PathBuf::from("/dev/zero")]
                    } else {
                        Vec::new()
                    },
                    in_view,
                    ..Access::default()
                };
                let st = apply_landlock(&tree, &access, &man, false, None).map_err(|_| "apply")?;
                if st.ruleset == landlock::RulesetStatus::NotEnforced {
                    return Err("notenforced");
                }
                res.push(format!("list={}\n", fs::read_dir("/dev").is_ok()));
                Ok(())
            });
            assert!(
                res.contains("list=false"),
                "{tag}: /dev must not be listed:\n{res}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// A capture device of the category `camera` gets read, write and the device ioctl right; the other plain nodes keep none; in the view `/dev`
    /// can be listed. `/dev/zero` stands for the camera: the test machine has none, and the right is given by path.
    #[test]
    fn sandbox_camera_nodes_get_the_device_ioctl() {
        if !crate::testutil::alone() {
            return;
        }
        if !require_abi(
            landlock::ABI::V5,
            "sandbox_camera_nodes_get_the_device_ioctl",
        ) {
            return;
        }
        let (dir, panpak, tree, appdata) = fixture_tree("camera-ioctl", "");
        let results = appdata.join("results.txt");
        let res = fork_lines(&results, |res| {
            let mut f = File::open(&panpak).map_err(|_| "open panpak")?;
            let ft = read_footer(&mut f).map_err(|_| "footer")?;
            let (man, _) = verify(&mut f, &ft).map_err(|_| "verify")?;
            let access = Access {
                rw: vec![appdata.to_path_buf()],
                cameras: vec![PathBuf::from("/dev/zero")],
                in_view: true,
                ..Access::default()
            };
            let st = apply_landlock(&tree, &access, &man, false, None).map_err(|_| "apply")?;
            if st.ruleset == landlock::RulesetStatus::NotEnforced {
                return Err("notenforced");
            }
            for node in ["/dev/zero", "/dev/null"] {
                let Ok(f) = fs::OpenOptions::new().read(true).write(true).open(node) else {
                    res.push(format!("{node}=noopen\n"));
                    continue;
                };
                let mut buf = [0u8; 64];
                // SAFETY: TCGETS writes at most a `struct termios` (60 bytes) into the buffer.
                let r = unsafe { libc::ioctl(f.as_raw_fd(), libc::TCGETS as _, buf.as_mut_ptr()) };
                let e = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
                res.push(format!(
                    "{node}={}\n",
                    if r != 0 && e == libc::EACCES {
                        "deny"
                    } else {
                        "allow"
                    }
                ));
            }
            res.push(format!("list={}\n", fs::read_dir("/dev").is_ok()));
            Ok(())
        });
        assert!(
            res.contains("list=true"),
            "the view's /dev can be listed:\n{res}"
        );
        assert!(
            res.contains("/dev/zero=allow"),
            "the camera node keeps its ioctls:\n{res}"
        );
        assert!(
            res.contains("/dev/null=deny"),
            "another node does not:\n{res}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_tree_readonly_app_writable() {
        if !crate::testutil::alone() {
            return;
        }
        use std::io::Write as _;
        // Fixture: materialized tree (with write-bit strip) + appdata.
        let (dir, panpak, tree, appdata) = fixture_tree("sandbox-ro", "");
        let blob_before = fs::read(
            fs::read_dir(dir.join("store/blobs"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        )
        .unwrap();
        let target = tree.join("bin/hello");
        let results = appdata.join("results.txt");

        let res = fork_lines(&results, |res| {
            let _man = child_sandboxed(res, &panpak, &tree, &appdata, None)?;
            // 1-2: writing and truncating the tree file.
            denied(
                res,
                "write",
                fs::OpenOptions::new().write(true).open(&target).is_err(),
            );
            denied(
                res,
                "truncate",
                fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&target)
                    .is_err(),
            );
            // 3: creating a new file in the tree.
            denied(res, "create", File::create(tree.join("new")).is_err());
            // 4-5: renaming and deleting.
            denied(
                res,
                "rename",
                fs::rename(&target, tree.join("moved")).is_err(),
            );
            denied(res, "unlink", fs::remove_file(&target).is_err());
            // 6: hardlink to a tree file (REFER denied).
            denied(
                res,
                "hardlink",
                fs::hard_link(&target, appdata.join("hl")).is_err(),
            );
            // 6b: $HOME (outside appdata) unlistable: default-deny.
            let home_deny = std::env::var("HOME")
                .map(|h| fs::read_dir(h).is_err())
                .unwrap_or(false);
            denied(res, "homedir", home_deny);
            // 7-9: positive — app data and /tmp stay writable,
            // same-dir rename (atomic-save) and /dev/null ok.
            let ok_data = File::create(appdata.join("out.txt"))
                .and_then(|mut o| o.write_all(b"x").map(|_| ()))
                .is_ok();
            res.push(format!("appdata={}\n", if ok_data { "ok" } else { "FAIL" }));
            let ok_rename_same =
                fs::rename(appdata.join("out.txt"), appdata.join("out2.txt")).is_ok();
            res.push(format!(
                "rename_same={}\n",
                if ok_rename_same { "ok" } else { "FAIL" }
            ));
            let ok_null = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/null")
                .is_ok();
            res.push(format!("devnull={}\n", if ok_null { "ok" } else { "FAIL" }));
            let tmpf = std::env::temp_dir().join(format!("panpak-ob1-{}", std::process::id()));
            let ok_tmp = File::create(&tmpf)
                .and_then(|mut o| o.write_all(b"x").map(|_| ()))
                .is_ok();
            let _ = fs::remove_file(&tmpf);
            res.push(format!("tmp={}\n", if ok_tmp { "ok" } else { "FAIL" }));
            Ok(())
        });
        for op in [
            "write", "truncate", "create", "rename", "unlink", "hardlink", "homedir",
        ] {
            assert!(
                res.contains(&format!("{op}=deny")),
                "operation {op} NOT blocked:\n{res}"
            );
        }
        assert!(res.contains("appdata=ok"), "app data not writable:\n{res}");
        assert!(res.contains("tmp=ok"), "/tmp not writable:\n{res}");
        assert!(
            res.contains("rename_same=ok"),
            "same-directory rename failed:\n{res}"
        );
        assert!(res.contains("devnull=ok"), "cannot open /dev/null:\n{res}");
        // Defense in depth: blobs unchanged and write-bit-less, marker present.
        let blob_after = fs::read(
            fs::read_dir(dir.join("store/blobs"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        )
        .unwrap();
        assert_eq!(blob_before, blob_after, "shared blob modified");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o222,
            0
        );
        assert!(
            tree.with_extension("readonly").exists(),
            "missing readonly marker"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialize_dedup_hardlink_across_trees() {
        use std::os::unix::fs::MetadataExt;
        let dir = tmpdir("dedup");
        let data = b"shared-content";
        let (path, _, chunks, entries) = fake_panpak_with_file(&dir, data);
        let store = dir.join("store");
        let root_a = [0xAAu8; 32];
        let root_b = [0xBBu8; 32];
        let mut f = File::open(&path).unwrap();
        let ta = materialize(&mut f, &store, &root_a, &chunks, &entries).unwrap();
        let mut f = File::open(&path).unwrap();
        let tb = materialize(&mut f, &store, &root_b, &chunks, &entries).unwrap();
        let (ia, ib) = (
            fs::metadata(ta.join("bin/hello")).unwrap().ino(),
            fs::metadata(tb.join("bin/hello")).unwrap().ino(),
        );
        assert_eq!(ia, ib, "same inode across different trees");
        assert!(fs::metadata(ta.join("bin/hello")).unwrap().nlink() >= 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_roots_to_resolve_leave_out_the_roots_of_fuse_mounts() {
        let access = Access {
            rw: vec![
                PathBuf::from("/home/u/Docs"),
                PathBuf::from("/run/user/1000/gvfs"),
                PathBuf::from("/run/user/1000/gvfsd"),
            ],
            mount_roots: vec![PathBuf::from("/run/user/1000/gvfs")],
            ..Access::default()
        };
        assert_eq!(
            roots_to_resolve(&access),
            vec![
                PathBuf::from("/home/u/Docs"),
                PathBuf::from("/run/user/1000/gvfsd")
            ]
        );
    }

    #[test]
    fn decide_net_all_combinations() {
        use NetDecision::*;
        // New ABI: always enforce, the flag is irrelevant.
        assert_eq!(decide_net(true, false, false), Enforce);
        assert_eq!(decide_net(true, true, false), Enforce);
        assert_eq!(decide_net(true, false, true), Enforce);
        // Old kernel + ports (`wants_net` is true when ports are listed): always refuse (not even with the flag).
        // `network = true` without ports never gets here: `network_unlimited` leaves the filter out.
        assert!(matches!(decide_net(false, true, false), Refuse(_)));
        assert!(matches!(decide_net(false, true, true), Refuse(_)));
        assert_eq!(decide_net(false, true, false), Refuse("this app's network rules (allowed ports) need Linux 6.7 or newer (Landlock ABI >= V4)"));
        // Old kernel + network=false: default refusal...
        assert!(matches!(decide_net(false, false, false), Refuse(_)));
        // ...opt-out only explicit, with warning.
        assert_eq!(decide_net(false, false, true), UnfilteredWarn);
    }

    #[test]
    fn network_true_without_ports_is_the_whole_network() {
        // No filter at all: the start does not depend on the kernel (the refusal of `decide_net` is never reached).
        assert!(network_unlimited(true, &[], &[]));
        // A port to connect to or to bind keeps the filter.
        assert!(!network_unlimited(true, &[443], &[]));
        assert!(!network_unlimited(true, &[], &[6881]));
        assert!(!network_unlimited(true, &[80, 443], &[6881]));
        // Without `network = true` nothing is unlimited, whatever the ports.
        assert!(!network_unlimited(false, &[], &[]));
        assert!(!network_unlimited(false, &[443], &[]));
    }

    /// A fake `gsettings` printing the given values (and sleeping `delay` seconds first).
    fn fake_gsettings(tag: &str, scheme: &str, theme: &str, delay: &str, exit: i32) -> PathBuf {
        let dir = tmpdir(tag);
        let path = dir.join("gsettings");
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nsleep {delay}\ncase \"$3\" in color-scheme) echo \"{scheme}\";; gtk-theme) echo \"{theme}\";; esac\nexit {exit}\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn dark_theme_from_gsettings() {
        // A script written and then run fails with ETXTBSY if another thread forks while it is open for writing.
        if !crate::testutil::alone() {
            return;
        }
        // GTK_THEME may be set in the environment of the test run: the function respects it.
        if std::env::var_os("GTK_THEME").is_some() {
            crate::skip::skip("dark_theme_from_gsettings", "GTK_THEME is set");
            return;
        }
        let t = std::time::Duration::from_secs(10);
        let g = fake_gsettings("gs-dark", "'prefer-dark'", "'Yaru'", "0", 0);
        assert_eq!(dark_from(Some(&g), t).as_deref(), Some("Yaru:dark"));
        let g = fake_gsettings("gs-empty", "'prefer-dark'", "''", "0", 0);
        assert_eq!(dark_from(Some(&g), t).as_deref(), Some("Adwaita:dark"));
        let g = fake_gsettings("gs-light", "'default'", "'Yaru'", "0", 0);
        assert_eq!(dark_from(Some(&g), t), None);
        let g = fake_gsettings("gs-odd", "'prefer-dark'", "'a;b'", "0", 0);
        assert_eq!(
            dark_from(Some(&g), t),
            None,
            "theme names with odd characters are not passed on"
        );
        let g = fake_gsettings("gs-fail", "'prefer-dark'", "'Yaru'", "0", 1);
        assert_eq!(dark_from(Some(&g), t), None);
        assert_eq!(dark_from(None, t), None);
        assert_eq!(
            dark_from(Some(Path::new("/nonexistent/gsettings")), t),
            None
        );
    }

    /// The query as the start makes it: started with the program and the time limit, read at the end.
    fn dark_from(g: Option<&Path>, t: std::time::Duration) -> Option<String> {
        gtk_dark_theme(g.map(|g| InterfaceQuery::start(g, t)))
    }

    #[test]
    fn slow_gsettings_is_stopped_at_the_deadline() {
        // A script written and then run fails with ETXTBSY if another thread forks while it is open for writing.
        if !crate::testutil::alone() {
            return;
        }
        if std::env::var_os("GTK_THEME").is_some() {
            crate::skip::here("GTK_THEME is set");
            return;
        }
        let g = fake_gsettings("gs-slow", "'prefer-dark'", "'Yaru'", "5", 0);
        let t0 = std::time::Instant::now();
        assert_eq!(dark_from(Some(&g), GSETTINGS_TIMEOUT), None);
        let took = t0.elapsed();
        assert!(
            took < std::time::Duration::from_millis(900),
            "waited {took:?}"
        );
    }

    #[test]
    fn local_sockets_are_hidden_from_the_environment() {
        use std::ffi::OsStr;
        let state = |cmd: &Command, name: &str| {
            cmd.get_envs()
                .find(|(k, _)| *k == OsStr::new(name))
                .map(|(_, v)| v.map(|v| v.to_owned()))
        };
        let hidden = Some(Some("disabled:".into()));
        let mut cmd = Command::new("true");
        hide_local_sockets(&mut cmd, false, false);
        for v in ["SSH_AUTH_SOCK", "GPG_AGENT_INFO", "SSH_AGENT_PID"] {
            assert_eq!(state(&cmd, v), Some(None), "{v} must be removed");
        }
        assert_eq!(state(&cmd, "DBUS_SESSION_BUS_ADDRESS"), hidden);
        assert_eq!(state(&cmd, "DBUS_SYSTEM_BUS_ADDRESS"), hidden);
        // Each bus is kept only when the manifest lists it; the agents always go.
        let mut cmd = Command::new("true");
        hide_local_sockets(&mut cmd, true, false);
        assert_eq!(state(&cmd, "DBUS_SESSION_BUS_ADDRESS"), None);
        assert_eq!(state(&cmd, "DBUS_SYSTEM_BUS_ADDRESS"), hidden);
        let mut cmd = Command::new("true");
        hide_local_sockets(&mut cmd, false, true);
        assert_eq!(state(&cmd, "DBUS_SESSION_BUS_ADDRESS"), hidden);
        assert_eq!(state(&cmd, "DBUS_SYSTEM_BUS_ADDRESS"), None);
        assert_eq!(state(&cmd, "SSH_AUTH_SOCK"), Some(None));
    }

    #[test]
    fn gsettings_is_only_looked_for_in_system_paths() {
        // A program of root in a folder of the system (`hostprog`).
        use std::os::unix::fs::MetadataExt;
        assert!(find_gsettings().is_none_or(|p| fs::metadata(&p).is_ok_and(|m| m.uid() == 0)));
        // The end-to-end check, with a program planted in PATH, is in tests/app_dirs.py.
    }

    #[test]
    fn landlock_abi_detected() {
        let abi = panpak_core::detect_abi().expect("Landlock unavailable on this kernel");
        assert!(abi >= landlock::ABI::V1);
        // Visible with --nocapture: needed for the report on the obtained ABI.
        eprintln!("Detected Landlock ABI: {abi:?}");
    }

    #[test]
    fn sockets_allow_requires_v9() {
        // On kernels < V9 the allowlist must fail hard, never pass unnoticed.
        let abi = panpak_core::detect_abi().unwrap();
        if abi >= landlock::ABI::V9 {
            crate::skip::skip(
                "sockets_allow_requires_v9",
                "kernel supports V9, guard does not trigger here",
            );
            return;
        }
        let (_dir, panpak, tree, appdata) = fixture_tree("ux-guard", "");
        let mut f = File::open(&panpak).unwrap();
        let ft = read_footer(&mut f).unwrap();
        let (mut man, _) = verify(&mut f, &ft).unwrap();
        man.permissions = Some(panpak_core::Permissions {
            sockets_allow: Some(vec!["/run/dbus.sock".into()]),
            ..Default::default()
        });
        let access = Access {
            rw: vec![appdata.clone()],
            ..Access::default()
        };
        let err = build_ruleset(&tree, &access, &man, abi, true, false, None).unwrap_err();
        assert!(
            format!("{err:?}").contains("V9"),
            "missing V9 guard: {err:?}"
        );
        let _ = (_dir, panpak, tree, appdata);
    }

    /// Folders for the generated files, as in a store, and a folder outside them that a hostile app would like to write in.
    fn generated_lab(tag: &str) -> (PathBuf, panpak_core::AppDirs, PathBuf) {
        let t = std::env::temp_dir().join(format!("panpak-gen-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let root = t.join("root");
        let d = panpak_core::AppDirs {
            root: root.clone(),
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
            tmp: root.join("tmp"),
            cache: root.join("cache"),
            view_tmp: root.join("view-tmp"),
        };
        for p in [&d.config, &d.data, &d.state, &d.tmp, &d.cache] {
            fs::create_dir_all(p).unwrap();
        }
        let outside = t.join("outside");
        fs::create_dir_all(&outside).unwrap();
        (t, d, outside)
    }

    fn call_fonts(d: &panpak_core::AppDirs) -> Result<()> {
        write_fonts_conf_with(
            d,
            Path::new("/home/u/.config"),
            Path::new("/home/u/.local/share"),
            Path::new("/home/u"),
        )
    }

    /// PP-02: the files that the outer stub writes in the folders of the app, which the app can write too, never go through a link that the app planted.
    #[test]
    fn generated_files_are_not_made_through_a_folder_that_is_a_link() {
        use std::os::unix::fs::symlink;
        // A folder that is a link: the file would be made in the folder it points to.
        let (t, d, outside) = generated_lab("dir");
        symlink(&outside, d.config.join("fontconfig")).unwrap();
        let _ = call_fonts(&d);
        assert_eq!(
            fs::read_dir(&outside).unwrap().count(),
            0,
            "fonts.conf was written through a link to a folder"
        );
        symlink(&outside, d.data.join("applications")).unwrap();
        let _ = write_opener_config_in(&d, "/x/xdg-open");
        assert_eq!(
            fs::read_dir(&outside).unwrap().count(),
            0,
            "the opener entry was written through a link to a folder"
        );
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn generated_files_do_not_overwrite_what_a_planted_link_names_in_the_place_of_the_temporary_file(
    ) {
        use std::os::unix::fs::symlink;
        let pid = std::process::id();
        // A link where the temporary file will be made: the file it points to would be overwritten.
        let (t, d, outside) = generated_lab("tmp");
        let victim = outside.join("victim");
        fs::write(&victim, "keep").unwrap();
        fs::create_dir_all(d.config.join("fontconfig")).unwrap();
        symlink(
            &victim,
            d.config
                .join("fontconfig")
                .join(format!(".fonts.conf.{pid}")),
        )
        .unwrap();
        symlink(&victim, d.config.join(format!(".user-dirs.dirs.{pid}"))).unwrap();
        fs::create_dir_all(d.data.join("applications")).unwrap();
        symlink(&victim, d.config.join(format!("mimeapps.tmp{pid}"))).unwrap();
        symlink(
            &victim,
            d.data
                .join("applications")
                .join(format!("panpak-opener.tmp{pid}")),
        )
        .unwrap();
        let _ = call_fonts(&d);
        let _ = write_user_dirs(&d, &[]);
        let _ = write_opener_config_in(&d, "/x/xdg-open");
        assert_eq!(
            fs::read_to_string(&victim).unwrap(),
            "keep",
            "a file that a link in the folder of the app names was overwritten"
        );
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn generated_files_are_written_and_a_file_of_the_user_stays() {
        let (t2, d2, _) = generated_lab("ok");
        call_fonts(&d2).unwrap();
        write_user_dirs(&d2, &[]).unwrap();
        write_opener_config_in(&d2, "/x/xdg-open").unwrap();
        assert!(
            d2.config.join("fontconfig/fonts.conf").is_file()
                && d2.config.join("user-dirs.dirs").is_file()
                && d2.config.join("mimeapps.list").is_file()
        );
        assert!(d2.data.join("applications/panpak-opener.desktop").is_file());
        // A file of the user's (no marker) stays.
        fs::write(d2.config.join("user-dirs.dirs"), "mine\n").unwrap();
        write_user_dirs(&d2, &[]).unwrap();
        assert_eq!(
            fs::read_to_string(d2.config.join("user-dirs.dirs")).unwrap(),
            "mine\n"
        );
        let _ = fs::remove_dir_all(&t2);
    }

    #[test]
    fn a_socket_rule_in_the_view_is_on_the_socket_itself() {
        // A folder or a link at the place of a socket gets no rule: a rule on a folder would cover what is below it.
        let d = std::env::temp_dir().join(format!("socket-rule-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("folder")).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(d.join("sock")).unwrap();
        std::os::unix::fs::symlink(d.join("folder"), d.join("link")).unwrap();
        std::os::unix::fs::symlink(d.join("sock"), d.join("link-to-sock")).unwrap();
        let got = |n: &str| socket_rule_fd(&d.join(n)).is_some();
        let (sock, folder, link, link_sock, absent) = (
            got("sock"),
            got("folder"),
            got("link"),
            got("link-to-sock"),
            got("absent"),
        );
        let _ = fs::remove_dir_all(&d);
        assert!(sock);
        assert!(!folder && !link && !link_sock && !absent);
    }

    #[test]
    fn a_sound_server_that_is_not_ready_never_gives_the_socket_of_the_session() {
        use panpak_core::soundserver::{sound_paths, NotUsed};
        let rt = Path::new("/run/user/1000");
        let p = sound_paths(rt);
        let ok = || Ok(sound_paths(rt));
        assert_eq!(
            sound_place(Ok(p.clone()), ok),
            (SoundPlace::Ours(p.socket_dir.clone()), None)
        );
        // Expected and not ready: the folder, where the socket comes later, and the reason; the start that waited starts the process that
        // waits after it, a later start does not.
        assert_eq!(
            sound_place(Err(NotUsed::Failed("slow".into())), ok),
            (
                SoundPlace::Ours(p.socket_dir.clone()),
                Some(("slow".into(), true))
            )
        );
        assert_eq!(
            sound_place(Err(NotUsed::Waiting), ok),
            (
                SoundPlace::Ours(p.socket_dir.clone()),
                Some(("it is starting".into(), false))
            )
        );
        // Its folder cannot be made: no sound at all, never the session's.
        assert_eq!(
            sound_place(Err(NotUsed::Failed("slow".into())), || Err("a link".into())),
            (SoundPlace::Off, Some(("slow; a link".into(), true)))
        );
        // The system as it is: the socket of the session, which doctor names.
        for n in [
            NotUsed::NotPipewire,
            NotUsed::NoSystemd,
            NotUsed::NoPwConfig,
            NotUsed::NoPipewire,
        ] {
            assert_eq!(
                sound_place(Err(n), || panic!("no folder")),
                (SoundPlace::Session, None)
            );
        }
        // The socket of the session leaves the view with the server of Panpak and with no sound; it stays only for the session.
        let session = rt.join(panpak_core::PULSE_SOCKET);
        let other = rt.join("wayland-0");
        for (place, kept) in [
            (SoundPlace::Ours(p.socket_dir.clone()), false),
            (SoundPlace::Off, false),
            (SoundPlace::Session, true),
        ] {
            let mut a = Access {
                sockets: vec![session.clone(), other.clone()],
                ..Access::default()
            };
            set_sound(&mut a, rt, place);
            assert_eq!(a.sockets.contains(&session), kept, "{a:?}");
            assert!(a.sockets.contains(&other));
            assert_eq!(no_session_sound(&a), !kept);
        }
    }

    #[test]
    fn the_rule_of_the_sound_folder_is_on_the_folder_itself() {
        // A link at its place gets no rule: the rule would cover the folder it leads to.
        let d = std::env::temp_dir().join(format!("sound-rule-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("pulse")).unwrap();
        fs::write(d.join("file"), "").unwrap();
        std::os::unix::fs::symlink(d.join("pulse"), d.join("link")).unwrap();
        let got = |n: &str| sound_dir_rule_fd(&d.join(n)).is_some();
        let (dir, link, file, absent) = (got("pulse"), got("link"), got("file"), got("absent"));
        let _ = fs::remove_dir_all(&d);
        assert!(dir);
        assert!(!link && !file && !absent);
    }

    /// With Landlock V9 the app reaches a socket that a restarted sound server made in the folder after the start, and no socket outside it.
    #[test]
    fn the_sound_folder_lets_the_app_reach_a_new_socket_there_and_nothing_else() {
        let abi = panpak_core::detect_abi().unwrap();
        if abi < landlock::ABI::V9 {
            crate::skip::skip(
                "the_sound_folder_lets_the_app_reach_a_new_socket_there_and_nothing_else",
                &format!("Landlock {abi:?}, the rule needs V9"),
            );
            return;
        }
        let (dir, panpak, tree, appdata) = fixture_tree("sound-dir", "");
        // Both folders outside /tmp, which the app may use whole (its rule includes connecting to sockets): in the working folder of the test.
        let base = std::env::current_dir()
            .unwrap()
            .join(format!(".sound-rule-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let sound = base.join("pulse");
        let other = base.join("other");
        fs::create_dir_all(&sound).unwrap();
        fs::create_dir_all(&other).unwrap();
        let _o = std::os::unix::net::UnixListener::bind(other.join("native")).unwrap();
        let results = appdata.join("results");
        // The socket comes after the rules, as from a server that restarted: a thread of the parent makes it while the child waits.
        let late = sound.join("native");
        let maker = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            std::os::unix::net::UnixListener::bind(late).unwrap()
        });
        let out = fork_lines(&results, |res| {
            let mut f = File::open(&panpak).map_err(|_| "open")?;
            let ft = read_footer(&mut f).map_err(|_| "footer")?;
            let (man, _) = verify(&mut f, &ft).map_err(|_| "verify")?;
            let access = Access {
                rw: vec![appdata.clone()],
                in_view: true,
                sound_dir: Some(sound.clone()),
                ..Access::default()
            };
            let st = apply_landlock(&tree, &access, &man, false, None).map_err(|_| "apply")?;
            if st.ruleset == landlock::RulesetStatus::NotEnforced {
                return Err("notenforced");
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            let ok = std::os::unix::net::UnixStream::connect(sound.join("native")).is_ok();
            res.push(format!("sound={ok}\n"));
            let ok = std::os::unix::net::UnixStream::connect(other.join("native")).is_ok();
            res.push(format!("other={ok}\n"));
            Ok(())
        });
        let _listener = maker.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&base);
        assert_eq!(out, "sound=true\nother=false\n");
        let _ = (panpak, tree);
    }

    #[test]
    fn the_folder_of_write_rename_is_not_the_home_nor_a_place_that_starts_programs() {
        let home = Path::new("/home/u");
        let refused = |f: &str| rename_scope_refusal(Path::new(f), Some(home)).is_some();
        assert!(refused("/home/u/doc.txt"), "the home itself");
        assert!(refused("/home/doc.txt"), "a folder that holds the home");
        assert!(refused("/doc.txt"));
        assert!(
            refused("/home/u/.config/app.conf"),
            "holds .config/autostart"
        );
        assert!(refused("/home/u/.local/x"), "holds .local/bin");
        assert!(refused("/home/u/.ssh/config"), "inside .ssh");
        assert!(
            refused("/home/u/.config/autostart/a.desktop"),
            "inside autostart"
        );
        assert!(!refused("/home/u/Documents/note.txt"));
        assert!(!refused("/home/u/projects/x/y/z.txt"));
        assert!(
            !refused("/home/u/.config/myapp/x.conf"),
            "a folder of its own below .config"
        );
        assert!(!refused("/mnt/data/note.txt"), "outside the home");
        let why = rename_scope_refusal(Path::new("/home/u/doc.txt"), Some(home)).unwrap();
        assert!(
            why.contains("the default") && why.contains("folder of its own"),
            "{why}"
        );
        // The reason that the person knows comes first: the home, then a place that starts programs, then the folders of Panpak.
        assert!(why.contains("holds your home folder"), "{why}");
        let why = rename_scope_refusal(Path::new("/home/u/.local/x"), Some(home)).unwrap();
        assert!(
            why.contains("~/.local/") && why.contains("outside the sandbox"),
            "{why}"
        );
        // `/` holds the home and the folders of Panpak (in the system's `/dev/shm` too, wherever the home of the runner is): the home is said.
        let why = rename_scope_refusal(Path::new("/doc.txt"), Some(home)).unwrap();
        assert!(why.contains("holds your home folder"), "{why}");
        // Without a home, the folders that Panpak keeps for the apps are still refused: `/` holds them.
        let why = rename_scope_refusal(Path::new("/doc.txt"), None).unwrap();
        assert!(why.contains("the folders that Panpak keeps"), "{why}");
        assert!(rename_scope_refusal(Path::new("/mnt/data/note.txt"), None).is_none());
    }

    #[test]
    fn the_open_flags_say_that_the_portal_made_them_unnecessary() {
        let p = PathBuf::from("/home/u/doc.txt");
        let rename = open_flags_note(Some(&(
            p.clone(),
            OpenGrant {
                write: true,
                rename: true,
            },
        )))
        .unwrap();
        assert!(
            rename.contains("--write-rename is not used")
                && rename.contains("/home/u/doc.txt")
                && rename.contains("folder is not opened"),
            "{rename}"
        );
        assert_eq!(
            open_flags_note(Some(&(
                p.clone(),
                OpenGrant {
                    write: true,
                    rename: false
                }
            ))),
            None,
            "writing the file is the default: nothing to say"
        );
        assert_eq!(
            open_flags_note(Some(&(
                p,
                OpenGrant {
                    write: false,
                    rename: false
                }
            ))),
            None,
            "read only: nothing to say"
        );
        assert_eq!(open_flags_note(None), None);
    }

    #[test]
    fn a_list_of_paths_into_the_tree_is_moved_to_the_tree_of_the_view() {
        let (from, to) = (
            Path::new("/h/.local/share/panpak/trees/ab"),
            Path::new("/panpak/home/.local/share/panpak/trees/ab"),
        );
        let r =
            |v: &str| retarget(std::ffi::OsStr::new(v), from, to).map(|o| o.into_string().unwrap());
        assert_eq!(
            r("/h/.local/share/panpak/trees/ab/share:/usr/share").as_deref(),
            Some("/panpak/home/.local/share/panpak/trees/ab/share:/usr/share")
        );
        assert_eq!(
            r("/h/.local/share/panpak/trees/ab").as_deref(),
            Some("/panpak/home/.local/share/panpak/trees/ab")
        );
        assert_eq!(r("/h/.local/share/panpak/trees/abc/x"), None);
        assert_eq!(r("keyfile"), None);
    }

    #[test]
    fn the_wayland_socket_of_the_compositor_counts_in_the_longest_socket() {
        let rt = tmpdir("wl-longest");
        // No bus in this runtime folder: no D-Bus layer, so only Wayland can count.
        assert_eq!(longest_socket(&rt, None, Some("wayland-0")), None);
        let _compositor = std::os::unix::net::UnixListener::bind(rt.join("wayland-0")).unwrap();
        assert_eq!(
            longest_socket(&rt, None, Some("wayland-0")),
            Some("/wayland-4194304".len())
        );
        assert_eq!(longest_socket(&rt, None, None), None);
        assert_eq!(longest_socket(&rt, None, Some("")), None);
    }

    #[test]
    fn a_browser_closed_with_no_window_is_told_on_the_terminal() {
        use panpak_core::messages as m;
        assert_eq!(own_sandbox_closed(Some(1)), m::OWN_SANDBOX_NOT_ACTIVE);
        for none in [Some(2), Some(101), None] {
            assert_eq!(own_sandbox_closed(none), m::OWN_SANDBOX_CLOSED_BY_PANPAK);
        }
    }

    #[test]
    fn the_sockets_of_a_start_fit_in_107_bytes_or_the_start_is_refused() {
        // The folder of the app has a fixed length: the id does not count.
        let long_id = format!("org.{}.{}", "x".repeat(63), "x".repeat(60));
        let short = panpak_core::stalelocks::app_runtime_dir(
            Path::new("/run/user/1000"),
            &Space::first("a.b.c").unwrap(),
        );
        let long = panpak_core::stalelocks::app_runtime_dir(
            Path::new("/run/user/1000"),
            &Space::first(&long_id).unwrap(),
        );
        assert_eq!(short.as_os_str().len(), long.as_os_str().len());
        assert_eq!(short.as_os_str().len(), "/run/user/1000/panpak/".len() + 32);
        let cups = "/cups-00000000/.cups.sock".len();
        assert!(sockets_fit(
            Path::new("/run/user/1000"),
            &Space::first(&long_id).unwrap(),
            cups
        )
        .is_ok());
        // A runtime folder of 42 bytes fits the longest socket; one more byte does not.
        let rt = |n: usize| PathBuf::from(format!("/{}", "r".repeat(n - 1)));
        assert!(sockets_fit(&rt(42), &Space::first(&long_id).unwrap(), cups).is_ok());
        let e = sockets_fit(&rt(43), &Space::first("a.b.c").unwrap(), cups).unwrap_err();
        assert_eq!(panpak_core::code_of(&e, ErrorCode::E2000), ErrorCode::E3004);
        let text = panpak_core::err_text(&e);
        assert!(text.contains(&"r".repeat(42)), "{text}");
        assert!(!text.contains("id"), "{text}");
        assert!(sockets_fit(
            &rt(47),
            &Space::first("a.b.c").unwrap(),
            "/proxy-00000000/real".len()
        )
        .is_ok());
        // The names that the start makes, at their longest, are not longer than the ones counted.
        let pid = "4194304";
        for name in [
            format!("/open.{pid}.sock"),
            "/dbus-00000000/.bus".into(),
            "/dbus-00000000/a11y".into(),
            format!("/wayland-{pid}"),
            "/router-2.sock".into(),
        ] {
            assert!(name.len() <= "/proxy-00000000/real".len(), "{name}");
        }
    }
}
