// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading the file tree of an app without ever leaving it. Rules: THREAT-MODEL.md §2.1, the row on links that lead a read out of the tree.
//!
//! The root of the tree is opened once; every path below it is opened by the kernel with `openat2(2)` and
//! `RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS`. A path that leads out of the tree, through an absolute link, a `..` above the root,
//! or two links that are each inside but lead out together, is refused by the open itself (`EXDEV`), whatever was checked
//! before. Links that stay inside are followed as usual. There is no fallback to calls that resolve a path from `/`: when the
//! system refuses `openat2` itself, `Tree::open` fails with `PANPAK-E2010`.
//!
//! A copy of a whole system (the root of another distribution that `floor-check` reads, the image of a build) is opened with
//! `Tree::open_in_root` instead: there `RESOLVE_IN_ROOT` makes an absolute link start again at the root of the copy and a `..` stop at
//! it, as if the copy were `/`, so a read never leaves the copy either and the links of the system still lead where they should.
use crate::errors::{coded, ErrorCode};
use std::{
    ffi::{CString, OsString},
    fs::{File, Metadata},
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::{OsStrExt, OsStringExt},
    },
    path::{Path, PathBuf},
    sync::Arc,
};

/// How a path below the root is resolved: never out of the tree, never through a link of `/proc`.
const RESOLVE: u64 = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS;

/// How a path of a copy of a system is resolved: the root of the copy is `/` (absolute links and `..` stay in it).
const RESOLVE_ROOT: u64 = libc::RESOLVE_IN_ROOT | libc::RESOLVE_NO_MAGICLINKS;

/// How many times an open is tried again when the kernel answers `EAGAIN` (a rename or a mount elsewhere on the system
/// happened while the path was resolved; the kernel cannot then tell that the walk stayed below the root).
const EAGAIN_TRIES: usize = 64;

/// The message of `PANPAK-E2010`.
pub const UNAVAILABLE: &str = "this system blocks the openat2 system call, which panpak needs to read the files of an app without following a link out of it (a system call filter around panpak, such as an old container runtime, is blocking it)";

/// `openat2(2)` relative to `dirfd`, tried again on `EAGAIN`. `O_CLOEXEC` is always added.
pub fn openat2(
    dirfd: libc::c_int,
    path: &Path,
    flags: libc::c_int,
    resolve: u64,
) -> io::Result<OwnedFd> {
    let bytes = path.as_os_str().as_bytes();
    let c = CString::new(if bytes.is_empty() { b"." } else { bytes })
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: an all-zero `open_how` is valid (no flags, no mode, no resolve flags); the struct is `non_exhaustive`, so its
    // fields are set one by one.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC) as u64;
    how.resolve = resolve;
    for _ in 0..EAGAIN_TRIES {
        // SAFETY: openat2(2) with a NUL-terminated path, a pointer to an `open_how` and its size, as the kernel expects.
        let r = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dirfd,
                c.as_ptr(),
                &how as *const libc::open_how,
                std::mem::size_of::<libc::open_how>(),
            )
        };
        if r >= 0 {
            // SAFETY: the kernel returned a new descriptor, owned from here on.
            return Ok(unsafe { OwnedFd::from_raw_fd(r as libc::c_int) });
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EAGAIN) {
            return Err(e);
        }
    }
    Err(io::Error::from_raw_os_error(libc::EAGAIN))
}

/// The file tree of an app, opened at its root. Cheap to clone (the descriptor is shared).
#[derive(Debug, Clone)]
pub struct Tree {
    fd: Arc<OwnedFd>,
    root: PathBuf,
    /// Opened with `open_in_root`: the root is `/` of a copy of a system.
    in_root: bool,
}

impl Tree {
    /// Open the tree at `root`. The path of the root itself is the caller's to trust (a folder of the store, or a folder the
    /// user gave). Fails with `PANPAK-E2010` when the system refuses `openat2` itself (`ENOSYS` or `EPERM` on the open of the
    /// root, which can only come from a filter of system calls around panpak).
    pub fn open(root: &Path) -> anyhow::Result<Tree> {
        Self::open_with(root, false)
    }

    /// Open the copy of a system at `root`: a path is resolved as if `root` were `/` (`RESOLVE_IN_ROOT`), so an absolute link of the system
    /// starts again at `root` and a `..` never goes above it; a path given to the methods may then be absolute (`/usr/lib`), it is a path
    /// of the copy. The same errors as `open`.
    pub fn open_in_root(root: &Path) -> anyhow::Result<Tree> {
        Self::open_with(root, true)
    }

    fn resolve(&self) -> u64 {
        if self.in_root {
            RESOLVE_ROOT
        } else {
            RESOLVE
        }
    }

    fn open_with(root: &Path, in_root: bool) -> anyhow::Result<Tree> {
        let c = CString::new(root.as_os_str().as_bytes())
            .map_err(|_| anyhow::anyhow!("a NUL byte in the path {}", root.display()))?;
        // SAFETY: plain open(2) with a NUL-terminated path.
        let r = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if r < 0 {
            return Err(anyhow::Error::new(io::Error::last_os_error())
                .context(format!("open the folder {}", root.display())));
        }
        // SAFETY: `r` was just returned by open and is owned here.
        let fd = unsafe { OwnedFd::from_raw_fd(r) };
        // The root itself, opened again through openat2: the one place where a refusal can only mean that the call is blocked.
        match openat2(
            fd.as_raw_fd(),
            Path::new("."),
            libc::O_PATH | libc::O_DIRECTORY,
            if in_root { RESOLVE_ROOT } else { RESOLVE },
        ) {
            Ok(_) => {}
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOSYS) | Some(libc::EPERM)) => {
                return Err(coded(ErrorCode::E2010, UNAVAILABLE));
            }
            Err(e) => {
                return Err(
                    anyhow::Error::new(e).context(format!("open the folder {}", root.display()))
                );
            }
        }
        Ok(Tree {
            fd: Arc::new(fd),
            root: root.to_path_buf(),
            in_root,
        })
    }

    /// The descriptor of the root, for `openat2`.
    pub(crate) fn raw_fd(&self) -> libc::c_int {
        self.fd.as_raw_fd()
    }

    /// The path the tree was opened at.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The part of `p` below the root, when `p` starts with the path of the root (compared by components, nothing resolved).
    pub fn below<'a>(&self, p: &'a Path) -> Option<&'a Path> {
        p.strip_prefix(&self.root).ok()
    }

    fn at(&self, rel: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
        openat2(self.fd.as_raw_fd(), rel, flags, self.resolve())
    }

    /// Open the file `rel` for reading, following the links on the way that stay inside. A FIFO does not block (`O_NONBLOCK`).
    pub fn open_file(&self, rel: &Path) -> io::Result<File> {
        Ok(File::from(self.at(rel, libc::O_RDONLY | libc::O_NONBLOCK)?))
    }

    /// Open the regular file `rel` for reading; anything else is an error.
    pub fn open_regular(&self, rel: &Path) -> io::Result<File> {
        let f = self.open_file(rel)?;
        if !f.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        Ok(f)
    }

    /// Open the regular file `rel` for reading without following a link at its last name (the folders on the way are followed below the root).
    pub fn open_regular_nofollow(&self, rel: &Path) -> io::Result<File> {
        let f = File::from(self.at(rel, libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW)?);
        if !f.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        Ok(f)
    }

    /// The whole content of the file `rel`.
    pub fn read(&self, rel: &Path) -> io::Result<Vec<u8>> {
        use std::io::Read as _;
        let mut f = self.open_regular(rel)?;
        let mut out = Vec::new();
        f.read_to_end(&mut out)?;
        Ok(out)
    }

    /// What `rel` is, following the links that stay inside (like `fs::metadata`).
    pub fn metadata(&self, rel: &Path) -> io::Result<Metadata> {
        File::from(self.at(rel, libc::O_PATH)?).metadata()
    }

    /// What `rel` is, without following a link at its last name (like `fs::symlink_metadata`); the folders on the way are
    /// followed when they stay inside.
    pub fn symlink_metadata(&self, rel: &Path) -> io::Result<Metadata> {
        File::from(self.at(rel, libc::O_PATH | libc::O_NOFOLLOW)?).metadata()
    }

    pub fn exists(&self, rel: &Path) -> bool {
        self.metadata(rel).is_ok()
    }

    pub fn is_file(&self, rel: &Path) -> bool {
        self.metadata(rel).is_ok_and(|m| m.is_file())
    }

    pub fn is_dir(&self, rel: &Path) -> bool {
        self.metadata(rel).is_ok_and(|m| m.is_dir())
    }

    /// The target of the link `rel`, as written (the link itself is not followed).
    pub fn read_link(&self, rel: &Path) -> io::Result<PathBuf> {
        let fd = self.at(rel, libc::O_PATH | libc::O_NOFOLLOW)?;
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        let empty = c"";
        // SAFETY: readlinkat(2) on an `O_PATH` descriptor of the link with an empty path (Linux 2.6.39 and later), into a
        // buffer of the length given.
        let n = unsafe {
            libc::readlinkat(
                fd.as_raw_fd(),
                empty.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        // A target as long as the buffer may have been cut: refused rather than read short.
        if n as usize >= buf.len() {
            return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
        }
        buf.truncate(n as usize);
        Ok(PathBuf::from(OsString::from_vec(buf)))
    }

    /// The names in the folder `rel` (not `.` and `..`), in no particular order.
    pub fn read_dir(&self, rel: &Path) -> io::Result<Vec<OsString>> {
        let fd = self.at(rel, libc::O_RDONLY | libc::O_DIRECTORY)?;
        crate::safefs::Dir::from_fd(fd).list()
    }

    /// The names in the folder `rel`, as `read_dir`, or `None` as soon as there are more than `max`: the rest is not read.
    pub fn read_dir_at_most(&self, rel: &Path, max: usize) -> io::Result<Option<Vec<OsString>>> {
        let fd = self.at(rel, libc::O_RDONLY | libc::O_DIRECTORY)?;
        crate::safefs::Dir::from_fd(fd).list_at_most(max)
    }

    /// `rel` with every folder on the way resolved one name at a time, as the kernel follows them below the root: the links are
    /// replaced by their targets and each `..` steps back from where the path really is, so the result holds no link before its
    /// last name and no `..`. The last name is kept as written (a link there is not followed), unless it is `.` or `..`.
    /// `EXDEV` when the walk leaves the tree, `ELOOP` after more than 40 links, and the error of a name that cannot be looked at.
    pub fn real_parent(&self, rel: &Path) -> io::Result<PathBuf> {
        use std::path::Component;
        let mut comps: Vec<Component> = rel.components().collect();
        match comps.last() {
            Some(Component::Normal(n)) => {
                let n = n.to_os_string();
                comps.pop();
                Ok(self.walk(comps)?.join(n))
            }
            _ => self.walk(comps),
        }
    }

    /// `rel` with every link resolved, its last name too, as the kernel follows them below the root (like `fs::canonicalize`, relative to the
    /// root). The same errors as `real_parent`.
    pub fn real_path(&self, rel: &Path) -> io::Result<PathBuf> {
        self.walk(rel.components().collect())
    }

    /// The first name on the way of `rel` (links resolved as in `real_path`) that does not exist, relative to the root, or `None` when every
    /// name exists. `pack` uses it for `.farm`, which the runtime adds to the root of every tree at install.
    pub fn first_missing(&self, rel: &Path) -> io::Result<Option<PathBuf>> {
        self.walk_to(rel.components().collect()).map(|r| r.err())
    }

    /// Every name of `comps` resolved, links included; a name that does not exist is the error `ENOENT`.
    fn walk(&self, comps: Vec<std::path::Component>) -> io::Result<PathBuf> {
        self.walk_to(comps)?
            .map_err(|_| io::Error::from_raw_os_error(libc::ENOENT))
    }

    /// `Ok(Ok(path))` when every name exists, `Ok(Err(path))` with the first name that does not (or that is below a file).
    fn walk_to(&self, comps: Vec<std::path::Component>) -> io::Result<Result<PathBuf, PathBuf>> {
        use std::path::Component;
        // `/` stands for the root: out of the tree below a tree, the root of the copy in a copy of a system.
        let in_root = self.in_root;
        let names = |comps: &mut dyn Iterator<Item = &Path>| -> io::Result<Vec<OsString>> {
            let mut out = Vec::new();
            for c in comps {
                for c in c.components() {
                    match c {
                        Component::Normal(n) => out.push(n.to_os_string()),
                        Component::ParentDir => out.push(OsString::from("..")),
                        Component::CurDir => {}
                        Component::RootDir if in_root => out.push(OsString::from("/")),
                        Component::RootDir | Component::Prefix(_) => {
                            return Err(io::Error::from_raw_os_error(libc::EXDEV))
                        }
                    }
                }
            }
            Ok(out)
        };
        let mut todo: std::collections::VecDeque<OsString> =
            names(&mut comps.iter().map(|c| Path::new(c.as_os_str())))?.into();
        let mut at = PathBuf::new();
        let mut hops = 0;
        while let Some(n) = todo.pop_front() {
            if n == "/" {
                at = PathBuf::new();
                continue;
            }
            if n == ".." {
                // Above the root: out of a tree; in a copy of a system the root is its own parent, as `/` is.
                if !at.pop() && !in_root {
                    return Err(io::Error::from_raw_os_error(libc::EXDEV));
                }
                continue;
            }
            let next = at.join(&n);
            let m = match self.symlink_metadata(&next) {
                Ok(m) => m,
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT) | Some(libc::ENOTDIR)) => {
                    return Ok(Err(next))
                }
                Err(e) => return Err(e),
            };
            if !m.file_type().is_symlink() {
                at = next;
                continue;
            }
            hops += 1;
            if hops > 40 {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            let target = self.read_link(&next)?;
            for x in names(&mut std::iter::once(target.as_path()))?
                .into_iter()
                .rev()
            {
                todo.push_front(x);
            }
        }
        Ok(Ok(at))
    }

    /// Is the link `rel` (made in this tree) one that leads out of it, as the kernel follows it? `Ok(false)` for a link that
    /// stays inside and for one that leads to nothing (a name that does not exist). That is final only once every name that will
    /// ever be in the tree is there: install makes `.farm` before it asks, and `pack` asks `first_missing` too. A loop, or more
    /// than 40 links on the way, is the error `ELOOP`.
    pub fn link_leaves(&self, rel: &Path) -> io::Result<bool> {
        match self.at(rel, libc::O_PATH) {
            Ok(_) => Ok(false),
            Err(e) => match e.raw_os_error() {
                Some(libc::EXDEV) => Ok(true),
                Some(libc::ENOENT) | Some(libc::ENOTDIR) => Ok(false),
                _ => Err(e),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-treefs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_link_that_stays_inside_is_followed() {
        let d = tmp("inside");
        std::fs::create_dir_all(d.join("usr/lib")).unwrap();
        std::fs::write(d.join("usr/lib/libx.so.1.2"), b"x").unwrap();
        symlink("libx.so.1.2", d.join("usr/lib/libx.so.1")).unwrap();
        symlink("usr/lib", d.join("lib")).unwrap();
        let t = Tree::open(&d).unwrap();
        assert_eq!(t.read(Path::new("lib/libx.so.1")).unwrap(), b"x");
        assert!(t.is_file(Path::new("usr/lib/libx.so.1")));
        assert!(t.is_dir(Path::new("lib")));
        assert!(t
            .symlink_metadata(Path::new("lib"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(t.read_link(Path::new("lib")).unwrap(), Path::new("usr/lib"));
        let mut names = t.read_dir(Path::new("lib")).unwrap();
        names.sort();
        assert_eq!(names, ["libx.so.1", "libx.so.1.2"]);
        assert_eq!(
            t.read_dir_at_most(Path::new("lib"), 2)
                .unwrap()
                .map(|n| n.len()),
            Some(2)
        );
        assert_eq!(t.read_dir_at_most(Path::new("lib"), 1).unwrap(), None);
        assert!(!t.link_leaves(Path::new("lib")).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Two links that are each inside lead out together; a deeper pair climbs any number of levels; an absolute link and a
    /// plain `..` lead out too. None of them can be read, listed or looked at through the tree, and each counts as leaving.
    #[test]
    fn no_read_leaves_the_tree() {
        let base = tmp("out");
        let d = base.join("tree");
        std::fs::create_dir_all(d.join("x")).unwrap();
        std::fs::create_dir_all(d.join("d1/d2/d3")).unwrap();
        std::fs::write(base.join("secret"), b"s").unwrap();
        std::fs::create_dir(base.join("outside")).unwrap();
        std::fs::write(base.join("outside/f"), b"o").unwrap();
        symlink("..", d.join("x/b")).unwrap();
        symlink("b/../secret", d.join("x/a")).unwrap();
        symlink("../../..", d.join("d1/d2/d3/b")).unwrap();
        symlink("b/../../../../outside", d.join("d1/d2/d3/a")).unwrap();
        symlink(base.join("secret"), d.join("abs")).unwrap();
        symlink("../secret", d.join("up")).unwrap();
        let t = Tree::open(&d).unwrap();
        for rel in ["x/a", "d1/d2/d3/a/f", "abs", "up", "../secret"] {
            let rel = Path::new(rel);
            let e = t.read(rel).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::EXDEV), "{rel:?}: {e}");
            assert!(t.metadata(rel).is_err(), "{rel:?}");
            assert!(!t.exists(rel), "{rel:?}");
        }
        assert!(t.read_dir(Path::new("d1/d2/d3/a")).is_err());
        assert!(
            t.read(&base.join("secret")).is_err(),
            "an absolute path is refused"
        );
        for rel in ["x/a", "d1/d2/d3/a", "abs", "up"] {
            assert!(t.link_leaves(Path::new(rel)).unwrap(), "{rel}");
        }
        // `x/b` by itself leads to the root: it stays inside; only the `..` after it leaves.
        assert!(!t.link_leaves(Path::new("x/b")).unwrap());
        assert!(!t.link_leaves(Path::new("d1/d2/d3/b")).unwrap());
        // What the kernel does without the tree: the pair does lead out (this is what the tree stops).
        assert_eq!(std::fs::read(d.join("x/a")).unwrap(), b"s");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn real_parent_follows_the_folders_as_the_kernel_does() {
        let d = tmp("real");
        std::fs::create_dir_all(d.join("usr/lib/x")).unwrap();
        std::fs::create_dir_all(d.join("opt")).unwrap();
        symlink("../usr/lib/x", d.join("opt/l")).unwrap();
        symlink("..", d.join("opt/root")).unwrap();
        let t = Tree::open(&d).unwrap();
        // `opt/l/..` is `usr/lib`, not `opt`.
        assert_eq!(
            t.real_parent(Path::new("opt/l/../libz.so.1")).unwrap(),
            Path::new("usr/lib/libz.so.1")
        );
        assert_eq!(
            t.real_parent(Path::new("opt/root/opt/l/..")).unwrap(),
            Path::new("usr/lib")
        );
        // The last name is not followed by `real_parent`; `real_path` follows it.
        assert_eq!(
            t.real_parent(Path::new("opt/l")).unwrap(),
            Path::new("opt/l")
        );
        assert_eq!(
            t.real_path(Path::new("opt/l")).unwrap(),
            Path::new("usr/lib/x")
        );
        assert_eq!(
            t.real_path(Path::new("opt/root/opt/l/..")).unwrap(),
            Path::new("usr/lib")
        );
        assert_eq!(t.real_path(Path::new("opt/root")).unwrap(), Path::new(""));
        for out in ["opt/root/../x", "../x", "/usr/x"] {
            assert_eq!(
                t.real_parent(Path::new(out)).unwrap_err().raw_os_error(),
                Some(libc::EXDEV),
                "{out}"
            );
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A filter of system calls around panpak that refuses `openat2` (`ENOSYS`, or `EPERM` as old container runtimes answer) stops the open of
    /// a tree with `PANPAK-E2010`, not with an error that looks like a refused file. Each runs alone: the filter stays on its process.
    fn blocked_openat2_is_e2010(errno: i32) {
        if !crate::testutil::alone() {
            return;
        }
        let d = tmp(&format!("blocked-{errno}"));
        crate::seccomp::install_errno_for(libc::SYS_openat2, errno).unwrap();
        let e = Tree::open(&d).unwrap_err();
        assert_eq!(
            crate::errors::code_of(&e, ErrorCode::E2000),
            ErrorCode::E2010,
            "{e:#}"
        );
        assert_eq!(e.to_string(), UNAVAILABLE);
    }

    #[test]
    fn a_filter_that_answers_enosys_to_openat2_is_e2010() {
        blocked_openat2_is_e2010(libc::ENOSYS);
    }

    #[test]
    fn a_filter_that_answers_eperm_to_openat2_is_e2010() {
        blocked_openat2_is_e2010(libc::EPERM);
    }

    /// The walk of `real_path` follows at most 40 links, as the kernel does: a chain of 40 is followed, one of 41 is `ELOOP`.
    #[test]
    fn the_walk_follows_at_most_40_links() {
        let d = tmp("chain");
        std::fs::write(d.join("end"), b"x").unwrap();
        // l0 -> l1 -> ... -> l40 -> end: 41 links from l0, 40 from l1.
        symlink("end", d.join("l40")).unwrap();
        for i in (0..40).rev() {
            symlink(format!("l{}", i + 1), d.join(format!("l{i}"))).unwrap();
        }
        let t = Tree::open(&d).unwrap();
        assert_eq!(t.real_path(Path::new("l1")).unwrap(), Path::new("end"));
        assert_eq!(
            t.real_path(Path::new("l0")).unwrap_err().raw_os_error(),
            Some(libc::ELOOP)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_first_missing_name_on_the_way() {
        let d = tmp("missing");
        std::fs::create_dir(d.join("x")).unwrap();
        symlink("..", d.join("x/b")).unwrap();
        symlink("b/.farm/../../..", d.join("x/a")).unwrap();
        symlink("b/x", d.join("x/c")).unwrap();
        let t = Tree::open(&d).unwrap();
        assert_eq!(
            t.first_missing(Path::new("x/a")).unwrap(),
            Some(PathBuf::from(".farm"))
        );
        assert_eq!(t.first_missing(Path::new("x/c")).unwrap(), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A copy of a system: an absolute link starts again at the root of the copy, a `..` stops at it, an absolute path is a path of the copy;
    /// nothing leads out of it.
    #[test]
    fn a_copy_of_a_system_is_its_own_root() {
        let d = tmp("in-root");
        let root = d.join("sys");
        std::fs::create_dir_all(root.join("usr/lib")).unwrap();
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("usr/lib/libz.so.1.3"), b"inside").unwrap();
        std::fs::write(root.join("etc/passwd"), b"copy").unwrap();
        std::fs::write(d.join("outside"), b"host").unwrap();
        symlink("/usr/lib", root.join("lib")).unwrap();
        symlink("libz.so.1.3", root.join("usr/lib/libz.so.1")).unwrap();
        symlink("/etc/passwd", root.join("usr/lib/abs")).unwrap();
        symlink("../../../../../../outside", root.join("usr/lib/up")).unwrap();
        let t = Tree::open_in_root(&root).unwrap();
        assert_eq!(t.read(Path::new("/lib/libz.so.1")).unwrap(), b"inside");
        assert_eq!(t.read(Path::new("lib/libz.so.1")).unwrap(), b"inside");
        // The absolute link leads to the copy's file, not the host's.
        assert_eq!(t.read(Path::new("/usr/lib/abs")).unwrap(), b"copy");
        // `..` stops at the root of the copy: `outside` is looked for in it, and is not there.
        assert_eq!(
            t.read(Path::new("/usr/lib/up")).unwrap_err().raw_os_error(),
            Some(libc::ENOENT)
        );
        assert_eq!(
            t.real_path(Path::new("/lib/libz.so.1")).unwrap(),
            Path::new("usr/lib/libz.so.1.3")
        );
        assert_eq!(
            t.real_path(Path::new("/usr/lib/abs")).unwrap(),
            Path::new("etc/passwd")
        );
        assert_eq!(
            t.first_missing(Path::new("/usr/lib/up")).unwrap(),
            Some(PathBuf::from("outside"))
        );
        // The same copy opened as a tree: the absolute link and the `..` lead out, and are refused.
        let b = Tree::open(&root).unwrap();
        assert_eq!(
            b.read(Path::new("usr/lib/abs")).unwrap_err().raw_os_error(),
            Some(libc::EXDEV)
        );
        assert_eq!(
            b.read(Path::new("usr/lib/up")).unwrap_err().raw_os_error(),
            Some(libc::EXDEV)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_to_nothing_and_a_loop() {
        let d = tmp("dangling");
        symlink("missing/x", d.join("dangling")).unwrap();
        symlink("loop", d.join("loop")).unwrap();
        let t = Tree::open(&d).unwrap();
        assert!(!t.link_leaves(Path::new("dangling")).unwrap());
        assert_eq!(
            t.link_leaves(Path::new("loop")).unwrap_err().raw_os_error(),
            Some(libc::ELOOP)
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
