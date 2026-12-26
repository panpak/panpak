// SPDX-License-Identifier: MIT OR Apache-2.0
//! The links of a file tree that is only a list of names: the files of an AppImage before anything of it is on a disk. It gives the answers that the kernel
//! gives to `treefs::Tree` once the same names are in a folder (`openat2` with `RESOLVE_BENEATH`), with the same error numbers; the tests here and `fuzz_listfs`
//! make the folder and compare the two. The names and the targets are untrusted input. THREAT-MODEL.md §2.1, the row on links that lead a read out of the tree.
use std::{
    collections::{hash_map::Entry, HashMap, VecDeque},
    io,
    path::{Component, Path, PathBuf},
};

/// How many links the kernel follows on the way of one path.
const LINKS_MAX: usize = 40;
/// The longest name of the file systems that a tree is written to.
const NAME_MAX: usize = 255;
/// The longest target that a link can be made with (`symlink`: `PATH_MAX`, its final zero included).
const TARGET_MAX: usize = libc::PATH_MAX as usize - 1;

/// What a name of the list is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Dir,
    File,
    /// The target, as written.
    Link(String),
}

/// The names of a tree, each with what it is.
#[derive(Debug, Default)]
pub struct List {
    nodes: HashMap<PathBuf, Node>,
}

fn errno(n: i32) -> io::Error {
    io::Error::from_raw_os_error(n)
}

/// Where a walk ended.
enum End {
    At(PathBuf),
    /// The first name that is not there, or that is below a file, with the error of the kernel.
    Missing(PathBuf, i32),
}

impl List {
    /// Add `path` (relative, plain names only). The folders on the way are added when the list does not name them. An error for a name that is there already
    /// (a folder may be named twice), and for one below a file or a link: no folder can hold both.
    pub fn add(&mut self, path: &Path, node: Node) -> anyhow::Result<()> {
        anyhow::ensure!(
            path.components().next().is_some()
                && path.components().all(|c| matches!(c, Component::Normal(_))),
            "unsafe path in the list of files: {}",
            path.display()
        );
        anyhow::ensure!(
            path.components().all(|c| c.as_os_str().len() <= NAME_MAX),
            "a name of more than {NAME_MAX} bytes, which no folder can hold: {}",
            path.display()
        );
        if let Node::Link(t) = &node {
            anyhow::ensure!(
                !t.chars().any(char::is_control),
                "the link {} points to {t:?}, a path with a control character, which every reader of the package refuses: rename the file that it points to, or delete the link",
                path.display()
            );
            anyhow::ensure!(
                (1..=TARGET_MAX).contains(&t.len()),
                "the link {} points to an empty path, or to one longer than {TARGET_MAX} bytes: no system can hold it",
                path.display()
            );
        }
        // Looked at first: a path that is refused adds nothing. The nearest name on the way that is there is enough: what is in the list has only folders above it.
        let above = || {
            path.ancestors()
                .skip(1)
                .filter(|d| !d.as_os_str().is_empty())
        };
        if let Some(dir) = above()
            .find(|d| self.nodes.contains_key(*d))
            .filter(|d| self.nodes.get(*d) != Some(&Node::Dir))
        {
            anyhow::bail!(
                "{} is inside {}, which is not a folder",
                path.display(),
                dir.display()
            );
        }
        match self.nodes.entry(path.to_path_buf()) {
            Entry::Occupied(e) => anyhow::ensure!(
                *e.get() == Node::Dir && node == Node::Dir,
                "{} is in the list of files twice",
                path.display()
            ),
            Entry::Vacant(e) => {
                e.insert(node);
            }
        }
        for dir in above() {
            if self.nodes.insert(dir.to_path_buf(), Node::Dir).is_some() {
                break;
            }
        }
        Ok(())
    }

    /// What `rel` is, not following a link at its last name. `None` for a name that is not there.
    pub fn node(&self, rel: &Path) -> Option<&Node> {
        self.nodes.get(rel)
    }

    /// Follow `path` as the kernel does below a root that nothing may leave.
    fn walk(&self, path: &str) -> io::Result<End> {
        self.walk_counting(path, &mut 0)
    }

    /// `walk`, and in `links` how many links were followed, also when the walk ends in an error.
    fn walk_counting(&self, path: &str, links: &mut usize) -> io::Result<End> {
        if path.len() >= libc::PATH_MAX as usize {
            return Err(errno(libc::ENAMETOOLONG));
        }
        // The names of a path, empty ones left out. A `/` at the end asks for a folder, as a `.` there does.
        fn names(p: &str) -> impl DoubleEndedIterator<Item = String> + '_ {
            p.split('/')
                .filter(|n| !n.is_empty())
                .chain(p.ends_with('/').then_some("."))
                .map(String::from)
        }
        if path.starts_with('/') {
            return Err(errno(libc::EXDEV));
        }
        let mut todo: VecDeque<String> = names(path).collect();
        let mut at = PathBuf::new();
        while let Some(n) = todo.pop_front() {
            if !at.as_os_str().is_empty() && self.nodes.get(&at) != Some(&Node::Dir) {
                return Ok(End::Missing(at.join(n), libc::ENOTDIR));
            }
            match n.as_str() {
                "." => continue,
                ".." => {
                    if !at.pop() {
                        return Err(errno(libc::EXDEV));
                    }
                    continue;
                }
                n if n.len() > NAME_MAX => return Err(errno(libc::ENAMETOOLONG)),
                _ => {}
            }
            let next = at.join(&n);
            match self.nodes.get(&next) {
                None => return Ok(End::Missing(next, libc::ENOENT)),
                Some(Node::Link(target)) => {
                    *links += 1;
                    if *links > LINKS_MAX {
                        return Err(errno(libc::ELOOP));
                    }
                    if target.starts_with('/') {
                        return Err(errno(libc::EXDEV));
                    }
                    for x in names(target).rev() {
                        todo.push_front(x);
                    }
                }
                Some(_) => at = next,
            }
        }
        Ok(End::At(at))
    }

    fn text(rel: &Path) -> io::Result<&str> {
        rel.to_str().ok_or_else(|| errno(libc::EILSEQ))
    }

    /// `rel` with every link resolved, its last name too (`treefs::Tree::real_path`). `EXDEV` when the way leaves the tree, `ELOOP` after more than 40 links,
    /// `ENOENT` and `ENOTDIR` as the kernel says them.
    pub fn real_path(&self, rel: &Path) -> io::Result<PathBuf> {
        match self.walk(Self::text(rel)?)? {
            End::At(p) => Ok(p),
            End::Missing(_, e) => Err(errno(e)),
        }
    }

    /// The first name on the way of `rel` that does not exist, or that is below a file (`treefs::Tree::first_missing`).
    pub fn first_missing(&self, rel: &Path) -> io::Result<Option<PathBuf>> {
        Ok(match self.walk(Self::text(rel)?)? {
            End::At(_) => None,
            End::Missing(p, _) => Some(p),
        })
    }

    /// Whether the link `rel` leads out of the tree (`treefs::Tree::link_leaves`): `Ok(false)` also for one that leads to nothing.
    pub fn link_leaves(&self, rel: &Path) -> io::Result<bool> {
        match self.walk(Self::text(rel)?) {
            Ok(_) => Ok(false),
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => Ok(true),
            Err(e) => Err(e),
        }
    }
}

/// An answer of the kernel, asked again while it says `EAGAIN`: a rename or a mount somewhere on the system happened meanwhile, and it cannot tell whether the way stayed below the root.
/// That is no answer about the path.
fn kernel<T>(ask: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..2000 {
        match ask() {
            Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {
                std::thread::sleep(std::time::Duration::from_millis(1))
            }
            answer => return answer,
        }
    }
    ask()
}

/// Whether "too many links" is no answer of the kernel about `path`. Its fast walk may give up half way (at the root, or when it cannot wait); the kernel then walks the path again and goes on
/// counting, so between 21 and 40 links it may say so of a path that is right, or that leads out, and not say it the next time.
fn counted_twice<T>(list: &List, path: &Path, kernel: &io::Result<T>) -> bool {
    let mut links = 0;
    let _ = path.to_str().map(|p| list.walk_counting(p, &mut links));
    (LINKS_MAX / 2 + 1..=LINKS_MAX).contains(&links)
        && kernel
            .as_ref()
            .is_err_and(|e| e.raw_os_error() == Some(libc::ELOOP))
}

/// A tree made from `bytes` in the empty folder `dir`, and every question asked to the kernel and to the list: `Err` names the first answer that differs. For the
/// tests and the fuzz.
#[doc(hidden)]
pub fn same_as_the_kernel(bytes: &[u8], dir: &Path) -> Result<usize, String> {
    // Few names, so that the links meet; the pieces of a target hold everything that the kernel treats apart.
    const NAMES: [&str; 4] = ["a", "b", "c", "d"];
    const PIECES: [&str; 12] = [
        "a", "b", "c", "d", "..", ".", "", "a/b", "../a", "../..", "b/", "/",
    ];
    let mut bytes = bytes.iter().copied();
    let mut next = |n: usize| bytes.next().map(|b| b as usize % n);
    let mut list = List::default();
    let mut paths = Vec::new();
    while let Some(depth) = next(3) {
        let (Some(kind), Some(first)) = (next(8), next(4)) else {
            break;
        };
        let mut path = PathBuf::from(NAMES[first]);
        for _ in 0..depth {
            path.push(NAMES[next(4).unwrap_or(0)]);
        }
        let node = match kind {
            0 | 1 => Node::Dir,
            2 | 3 => Node::File,
            _ => {
                let n = 1 + next(4).unwrap_or(0);
                let t: Vec<&str> = (0..n).map(|_| PIECES[next(12).unwrap_or(0)]).collect();
                let t = t.join("/");
                // No file system holds a link to nothing at all.
                Node::Link(if t.is_empty() { ".".into() } else { t })
            }
        };
        let told = list.add(&path, node.clone()).is_ok();
        let abs = dir.join(&path);
        // The folder is made without following a link: what the list refuses must be what a folder cannot hold.
        let holds = path
            .ancestors()
            .skip(1)
            .all(|p| std::fs::symlink_metadata(dir.join(p)).map_or(true, |m| m.is_dir()));
        let done = holds
            && match &node {
                Node::Dir => {
                    std::fs::symlink_metadata(&abs).map_or(true, |m| m.is_dir())
                        && std::fs::create_dir_all(&abs).is_ok()
                }
                Node::File => {
                    std::fs::symlink_metadata(&abs).is_err()
                        && std::fs::create_dir_all(abs.parent().unwrap_or(dir)).is_ok()
                        && std::fs::write(&abs, b"x").is_ok()
                }
                Node::Link(t) => {
                    std::fs::symlink_metadata(&abs).is_err()
                        && std::fs::create_dir_all(abs.parent().unwrap_or(dir)).is_ok()
                        && std::os::unix::fs::symlink(t, &abs).is_ok()
                }
            };
        if told != done {
            return Err(format!(
                "{node:?} at {}: list {told}, folder {done}",
                path.display()
            ));
        }
        paths.push(path.clone());
        paths.push(path.join("a"));
        paths.push(path.join("../b"));
    }
    let tree = crate::treefs::Tree::open(dir).map_err(|e| e.to_string())?;
    let code = |e: &io::Error| e.raw_os_error();
    for p in &paths {
        // The kernel is asked by an open, not through the walk of `Tree`, which is ours too.
        let open = kernel(|| {
            crate::treefs::openat2(
                tree.raw_fd(),
                p,
                libc::O_PATH,
                libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS,
            )
        });
        let mine = list.real_path(p);
        let same = match (&open, &mine) {
            _ if counted_twice(&list, p, &open) => true,
            (Err(a), Err(b)) => code(a) == code(b),
            (Ok(fd), Ok(real)) => {
                use std::os::unix::fs::MetadataExt;
                let of = |m: std::fs::Metadata| (m.dev(), m.ino());
                let there = std::fs::File::from(fd.try_clone().map_err(|e| e.to_string())?)
                    .metadata()
                    .map(of);
                let here = std::fs::symlink_metadata(dir.join(real)).map(of);
                matches!((there, here), (Ok(a), Ok(b)) if a == b)
            }
            _ => false,
        };
        if !same {
            return Err(format!("{}: kernel {open:?}, list {mine:?}", p.display()));
        }
        let (a, b) = (kernel(|| tree.link_leaves(p)), list.link_leaves(p));
        let same = match (&a, &b) {
            (Ok(a), Ok(b)) => a == b,
            (Err(a), Err(b)) => code(a) == code(b),
            _ if counted_twice(&list, p, &a) => true,
            _ => false,
        };
        if !same {
            return Err(format!("{}: leaves, tree {a:?}, list {b:?}", p.display()));
        }
    }
    Ok(paths.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(nodes: &[(&str, Node)]) -> List {
        let mut l = List::default();
        for (p, n) in nodes {
            l.add(Path::new(p), n.clone()).unwrap();
        }
        l
    }
    fn link(t: &str) -> Node {
        Node::Link(t.into())
    }

    #[test]
    fn links_are_followed_below_the_root_only() {
        let l = list(&[
            ("usr/lib/libx.so.1.2", Node::File),
            ("usr/lib/libx.so.1", link("libx.so.1.2")),
            ("lib", link("usr/lib")),
            ("out", link("../etc")),
            ("abs", link("/etc")),
            ("x/b", link("..")),
            ("x/two", link("b/../y")),
            ("none", link("usr/nothing/at/all")),
            ("slash", link("usr/lib/libx.so.1/")),
            ("me", link("me")),
        ]);
        let real = |p: &str| l.real_path(Path::new(p));
        let code = |p: &str| real(p).unwrap_err().raw_os_error().unwrap();
        assert_eq!(
            real("lib/libx.so.1").unwrap(),
            Path::new("usr/lib/libx.so.1.2")
        );
        assert_eq!(real("lib/../lib").unwrap(), Path::new("usr/lib"));
        for p in ["out", "abs", "x/two", "..", "/usr", "lib/../../.."] {
            assert_eq!(code(p), libc::EXDEV, "{p}");
        }
        assert_eq!(code("me"), libc::ELOOP);
        assert_eq!(code("slash"), libc::ENOTDIR);
        assert_eq!(code("none"), libc::ENOENT);
        assert!(
            l.link_leaves(Path::new("out")).unwrap() && !l.link_leaves(Path::new("none")).unwrap()
        );
        assert_eq!(
            l.first_missing(Path::new("none")).unwrap().unwrap(),
            Path::new("usr/nothing")
        );
    }

    #[test]
    fn a_list_that_no_folder_can_hold_is_refused() {
        let mut l = list(&[("a/b", Node::File), ("l", link("a"))]);
        for (p, n) in [
            ("a/b", Node::File),
            ("a", Node::File),
            ("a/b/c", Node::File),
            ("l/x", Node::File),
            ("l", Node::Dir),
            ("../x", Node::File),
            ("/x", Node::File),
            ("", Node::Dir),
            (&"n".repeat(256), Node::File),
            (&format!("{}/x", "n".repeat(256)), Node::File),
            ("t", link("")),
            ("t", link(&"t".repeat(4096))),
            ("t", link("a\nb")),
            ("t", link("a\0b")),
        ] {
            assert!(l.add(Path::new(p), n).is_err(), "{p}");
            assert!(
                p == "a/b" || p == "a" || p == "l" || l.node(Path::new(p)).is_none(),
                "{p}"
            );
        }
        l.add(Path::new(&"n".repeat(255)), Node::File).unwrap();
        l.add(Path::new("t"), link(&"t".repeat(4095))).unwrap();
        l.add(Path::new("a"), Node::Dir).unwrap();
    }

    #[test]
    fn forty_links_and_no_more() {
        let mut l = list(&[("n0", Node::File)]);
        for i in 1..=41 {
            l.add(Path::new(&format!("n{i}")), link(&format!("n{}", i - 1)))
                .unwrap();
        }
        assert!(l.real_path(Path::new("n40")).is_ok());
        assert_eq!(
            l.real_path(Path::new("n41")).unwrap_err().raw_os_error(),
            Some(libc::ELOOP)
        );
    }

    /// The limits, asked to the kernel: 40 links and 41, names of 255 bytes and 256, a target as long as one can be.
    #[test]
    fn the_limits_are_the_ones_of_the_kernel() {
        let dir = std::env::temp_dir().join(format!("panpak-listfs-max-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("d")).unwrap();
        std::fs::write(dir.join("n0"), b"x").unwrap();
        let long = "n".repeat(255);
        std::fs::write(dir.join(&long), b"x").unwrap();
        let far = format!("{}n0", "./".repeat(2046));
        let mut l = list(&[("d", Node::Dir), ("n0", Node::File), (&long, Node::File)]);
        let mut make = |name: &str, target: &str| {
            std::os::unix::fs::symlink(target, dir.join(name)).unwrap();
            l.add(Path::new(name), link(target)).unwrap();
        };
        for i in 1..=41 {
            make(&format!("n{i}"), &format!("n{}", i - 1));
        }
        make("far", &far);
        make("here", ".");
        make("too-long", &format!("d/{long}n"));
        make("farm", "d/../.farm/x");
        let tree = crate::treefs::Tree::open(&dir).unwrap();
        let out = |links: usize| "here/".repeat(links) + "../x";
        let (few, many) = (out(20), out(21));
        for p in [
            "n40",
            "n41",
            "far",
            "too-long",
            &long,
            &format!("{long}n"),
            &format!("no/{long}n"),
            "farm",
            &few,
            &many,
        ] {
            let p = Path::new(p);
            let answer = kernel(|| {
                crate::treefs::openat2(
                    tree.raw_fd(),
                    p,
                    libc::O_PATH,
                    libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS,
                )
            });
            let (a, b) = (answer.map(|_| ()), l.real_path(p).map(|_| ()));
            let code = |r: &io::Result<()>| r.as_ref().err().and_then(|e| e.raw_os_error());
            assert!(
                code(&a) == code(&b) || counted_twice(&l, p, &a),
                "{}: kernel {a:?}, list {b:?}",
                p.display()
            );
            assert!(!p.starts_with("here") || code(&b) == Some(libc::EXDEV));
        }
        // The kernel does take 40 links: asked again, it says so.
        let forty = || {
            crate::treefs::openat2(
                tree.raw_fd(),
                Path::new("n40"),
                libc::O_PATH,
                libc::RESOLVE_BENEATH,
            )
        };
        assert!((0..1000).any(|_| kernel(forty).is_ok()));
        assert_eq!(
            l.first_missing(Path::new("farm")).unwrap().unwrap(),
            Path::new(".farm")
        );
        assert_eq!(
            kernel(|| tree.first_missing(Path::new("farm")))
                .unwrap()
                .unwrap(),
            Path::new(".farm")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_list_answers_as_the_kernel_does() {
        let base = std::env::temp_dir().join(format!("panpak-listfs-{}", std::process::id()));
        // The same trees at every run (xorshift).
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut asked = 0;
        for i in 0..3000 {
            let bytes: Vec<u8> = (0..20 + i % 180)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 32) as u8
                })
                .collect();
            let dir = base.join(i.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            asked += same_as_the_kernel(&bytes, &dir).unwrap_or_else(|e| panic!("tree {i}: {e}"));
            let _ = std::fs::remove_dir_all(&dir);
        }
        let _ = std::fs::remove_dir_all(&base);
        assert!(asked > 50_000, "{asked}");
    }
}
