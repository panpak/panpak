// SPDX-License-Identifier: MIT OR Apache-2.0
//! The file system image of an AppImage, as `convert` reads it (PANPAK-FORMAT.md §7.9, "The image of the AppImage"): squashfs 4, or DwarFS with zstd. The image is untrusted
//! input, read as data: nothing of the AppImage runs. Both readers give the same list of nodes, in the order of their paths, so `convert` writes the
//! tree in one way whatever the image.

use anyhow::{anyhow, bail, ensure, Context, Result};
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};

/// What a node is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File {
        len: u64,
    },
    Symlink(PathBuf),
    /// A device, a pipe or a socket: not taken.
    Other,
}

/// One path of the image, relative to its root (the root itself is not listed).
#[derive(Debug, Clone)]
pub struct Node {
    pub path: PathBuf,
    pub kind: Kind,
    /// The mode bits (`0o7777`).
    pub mode: u32,
    /// Where the reader finds it again.
    id: u32,
    /// Where the content of a DwarFS file starts: its first block and the place in it (0 for the rest).
    start: u64,
}

impl Node {
    /// A node that no reader made: a file of an installed tree, or a test.
    pub fn listed(path: impl Into<PathBuf>, kind: Kind) -> Node {
        Node {
            path: path.into(),
            kind,
            mode: 0o755,
            id: 0,
            start: 0,
        }
    }
}

type DwarfsReader = dwarfs::positioned_io::Slice<std::fs::File>;

/// An open image.
pub enum Image {
    Squashfs(Box<backhand::FilesystemReader<'static>>),
    Dwarfs {
        index: Box<dwarfs::ArchiveIndex>,
        archive: Box<dwarfs::Archive<DwarfsReader>>,
    },
}

/// The metadata that the DwarFS reader takes.
const DWARFS_METADATA_MAX: usize = 64 << 20;
/// The unpacked blocks that the reader keeps: four blocks of 64 MiB, the size of the blocks of VSCodium 1.143 and RPCS3 0.0.44. With one, a file whose
/// pieces lie in several blocks unpacks the same block again and again (the crate keeps 512 MiB by default).
const DWARFS_CACHE_MAX: usize = 256 << 20;

/// The most bytes of DwarFS blocks that `convert` unpacks: this many times the bytes of the files, plus `DWARFS_UNPACK_SLACK`. A chunk may be one byte
/// and the cache may hold one block, so without it a small image can make the reader unpack the same large blocks for hours.
const DWARFS_UNPACK_FACTOR: u64 = 4;
const DWARFS_UNPACK_SLACK: u64 = 1 << 30;

pub(crate) fn dwarfs_unpack_limit(file_bytes: u64) -> u64 {
    file_bytes
        .saturating_mul(DWARFS_UNPACK_FACTOR)
        .saturating_add(DWARFS_UNPACK_SLACK)
}

/// Run a step of a reader of the image (`kind`: squashfs or DwarFS). The published DwarFS crate answers some malformed images with a panic
/// (dwarfs-rs issue #5, fixed in the pinned copy, third_party/dwarfs/PANPAK-CHANGES.md); any panic that is left, in either reader, becomes an
/// error that says so, never a crash of `convert`.
fn guarded<T>(kind: &str, what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(anyhow!(
            "the {kind} image of the AppImage is malformed (while reading {what}); nothing was extracted"
        ))
    })
}

impl Image {
    /// Open the image found at the end of the runtime (`panpak_core::appimage::image_of`).
    pub fn open(src: &Path, kind: &panpak_core::appimage::Image) -> Result<Image> {
        match *kind {
            panpak_core::appimage::Image::Squashfs(off) => guarded("squashfs", "its index", || {
                let window = panpak_core::appimage::Window::new(std::fs::File::open(src)?, off)?;
                let fs = backhand::FilesystemReader::from_reader_with_offset(
                    std::io::BufReader::new(window),
                    0,
                )
                .map_err(|e| anyhow!("unreadable squashfs: {e}"))?;
                Ok(Image::Squashfs(Box::new(fs)))
            }),
            panpak_core::appimage::Image::Dwarfs(off) => {
                guarded("DwarFS", "its index", || {
                    let file = std::fs::File::open(src)?;
                    // The image runs from the end of the runtime to the end of the file; the reader needs its size.
                    let len = file
                        .metadata()?
                        .len()
                        .checked_sub(off)
                        .context("the image starts past the end of the file")?;
                    let mut config = dwarfs::archive::Config::default();
                    config
                        .metadata_size_limit(DWARFS_METADATA_MAX)
                        .block_cache_size_limit(DWARFS_CACHE_MAX);
                    let (index, archive) = dwarfs::Archive::new_with_config(
                        dwarfs::positioned_io::Slice::new(file, off, Some(len)),
                        &config,
                    )
                    .map_err(|e| anyhow!("unreadable DwarFS image: {e}"))?;
                    Ok(Image::Dwarfs {
                        index: Box::new(index),
                        archive: Box::new(archive),
                    })
                })
            }
        }
    }

    /// Give the DwarFS reader its limit of bytes unpacked (`DWARFS_UNPACK_FACTOR`) for one reading of the image from here on, from the bytes of the files that the index
    /// lists. Nothing for a squashfs image, whose reader unpacks each block of a file once, in order.
    pub fn limit_unpacking(&mut self, file_bytes: u64) {
        if let Image::Dwarfs { archive, .. } = self {
            let before = archive.unpacked_bytes();
            archive.set_unpack_limit(before.saturating_add(dwarfs_unpack_limit(file_bytes)));
        }
    }

    /// The limit of bytes unpacked that `limit_unpacking` gave (`None` for squashfs).
    #[cfg(test)]
    pub fn unpack_limit(&self) -> Option<u64> {
        match self {
            Image::Dwarfs { archive, .. } => Some(archive.unpack_limit()),
            _ => None,
        }
    }

    /// The bytes of DwarFS blocks unpacked so far (0 for squashfs).
    #[cfg(test)]
    pub fn unpacked_bytes(&self) -> u64 {
        match self {
            Image::Dwarfs { archive, .. } => archive.unpacked_bytes(),
            Image::Squashfs(_) => 0,
        }
    }

    /// Every node of the image but its root, in the order of their paths.
    pub fn nodes(&self) -> Result<Vec<Node>> {
        match self {
            Image::Squashfs(fs) => {
                let mut out = Vec::new();
                for (id, node) in (0u32..).zip(fs.root.nodes.iter()) {
                    let path = node
                        .fullpath
                        .strip_prefix("/")
                        .unwrap_or(&node.fullpath)
                        .to_path_buf();
                    if path.as_os_str().is_empty() {
                        continue;
                    }
                    let kind = match &node.inner {
                        backhand::InnerNode::Dir(_) => Kind::Dir,
                        backhand::InnerNode::File(h) => Kind::File {
                            len: h.file_len() as u64,
                        },
                        backhand::InnerNode::Symlink(s) => Kind::Symlink(s.link.clone()),
                        _ => Kind::Other,
                    };
                    out.push(Node {
                        path,
                        kind,
                        mode: node.header.permissions as u32 & 0o7777,
                        id,
                        start: 0,
                    });
                }
                Ok(out)
            }
            Image::Dwarfs { index, .. } => {
                guarded("DwarFS", "its file list", || dwarfs_nodes(index))
            }
        }
    }

    /// The order in which `convert` writes the nodes (indexes into `nodes`, which are in the order of their paths). Squashfs: that order. DwarFS
    /// keeps the content in large compressed blocks, by likeness rather than by path, and the reader keeps few of them unpacked: the folders and
    /// links come first in the order of their paths, then the files in the order of their content, so each block is unpacked about once.
    pub fn write_order(&self, nodes: &[Node]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        if matches!(self, Image::Dwarfs { .. }) {
            order.sort_by_key(|&i| match nodes[i].kind {
                Kind::File { .. } => (1, nodes[i].start, i),
                _ => (0, 0, i),
            });
        }
        order
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "`convert` still unpacks the image")
    )]
    /// Where the content of a file is in the image, for a reading that follows it (`write_order`): 0 for squashfs, where any order costs the same.
    pub fn place_of(&self, node: &Node) -> u64 {
        match self {
            Image::Squashfs(_) => 0,
            Image::Dwarfs { .. } => node.start,
        }
    }

    /// Give the content of a file node to `f`.
    pub fn read<T>(
        &mut self,
        node: &Node,
        f: impl FnOnce(&mut dyn Read) -> Result<T>,
    ) -> Result<T> {
        ensure!(
            matches!(node.kind, Kind::File { .. }),
            "{} is not a file",
            node.path.display()
        );
        match self {
            Image::Squashfs(fs) => guarded("squashfs", "a file", || {
                // `files()` is this list, in this order (backhand 0.25): the node is taken by its place, not searched for.
                let n = fs
                    .root
                    .nodes
                    .get(node.id as usize)
                    .context("a node of the image went missing")?;
                let backhand::InnerNode::File(h) = &n.inner else {
                    bail!("{} is not a file", node.path.display());
                };
                let mut r = fs.file(h).reader();
                f(&mut r)
            }),
            Image::Dwarfs { index, archive } => guarded("DwarFS", "a file", || {
                let file = index
                    .get_inode(node.id)
                    .and_then(|i| i.as_file())
                    .context("a node of the image went missing")?;
                let mut r = dwarfs::AsChunks::as_reader(&file, archive);
                f(&mut r)
            }),
        }
    }
}

/// One name of a DwarFS folder: a plain name, which `convert` joins to the path of its folder.
fn plain_name(name: &str) -> Result<&str> {
    let mut c = Path::new(name).components();
    ensure!(
        matches!((c.next(), c.next()), (Some(Component::Normal(_)), None))
            && !name.contains(['/', '\0']),
        "the DwarFS image has an entry named {:?}, which is not a plain name",
        name
    );
    Ok(name)
}

/// The bounds of the walk of a DwarFS index, checked while the list is made, before the memory of a path is spent: the names of a DwarFS image are
/// not unique and not bounded in length, so a small image could make a list of terabytes before the checks of `convert` on the whole list.
struct WalkLimits {
    /// Entries (as `treewriter::Limits::entries`).
    entries: usize,
    /// Names in a path (`treewriter::MAX_DEPTH`).
    depth: usize,
    /// Bytes of a path, and of a link target (`panpak_core::MAX_PATH_LEN`).
    path_len: usize,
    /// Bytes of all the paths and link targets together.
    total: usize,
    /// Chunks counted for the sizes of the files: many entries can lead to one file with millions of empty chunks, so the time of the walk is bounded
    /// too. A file met again (a hard link) is not counted again.
    chunks: u64,
}

impl Default for WalkLimits {
    fn default() -> Self {
        WalkLimits {
            entries: crate::treewriter::Limits::default().entries as usize,
            depth: crate::treewriter::MAX_DEPTH,
            path_len: panpak_core::MAX_PATH_LEN,
            total: 256 << 20,
            chunks: 1 << 24,
        }
    }
}

fn dwarfs_nodes(index: &dwarfs::ArchiveIndex) -> Result<Vec<Node>> {
    dwarfs_nodes_within(index, &WalkLimits::default())
}

fn dwarfs_nodes_within(index: &dwarfs::ArchiveIndex, lim: &WalkLimits) -> Result<Vec<Node>> {
    let mut out = Vec::new();
    let mut total = 0usize;
    // A folder is listed once: an image whose folders lead back to one of them (a loop) is refused, not walked for ever.
    let mut seen = std::collections::HashSet::new();
    let mut sizes: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
    let mut steps = 0u64;
    let root = index.root();
    seen.insert(dwarfs::archive::IsInode::inode_num(&root));
    let mut stack: Vec<(PathBuf, dwarfs::Dir<'_>)> = vec![(PathBuf::new(), root)];
    while let Some((dir_path, dir)) = stack.pop() {
        let depth = dir_path.components().count() + 1;
        ensure!(
            depth <= lim.depth,
            "the DwarFS image has a path of more than {} names: refused",
            lim.depth
        );
        for entry in dir.entries() {
            ensure!(
                out.len() < lim.entries,
                "the DwarFS image has more than {} entries: refused",
                lim.entries
            );
            let name = plain_name(entry.name())?;
            let len = dir_path.as_os_str().len() + 1 + name.len();
            ensure!(
                len <= lim.path_len,
                "the DwarFS image has a path of more than {} bytes: refused",
                lim.path_len
            );
            total += len;
            ensure!(
                total <= lim.total,
                "the paths of the DwarFS image take more than {} MiB: refused",
                lim.total >> 20
            );
            let path = dir_path.join(name);
            let inode = entry.inode();
            let mode = dwarfs::archive::IsInode::metadata(&inode)
                .file_type_mode()
                .mode_bits()
                & 0o7777;
            let id = dwarfs::archive::IsInode::inode_num(&inode);
            let mut start = 0;
            let kind = match inode.classify() {
                dwarfs::InodeKind::Directory(d) => {
                    ensure!(
                        seen.insert(id),
                        "the DwarFS image has a folder in more than one place ({}): refused",
                        path.display()
                    );
                    stack.push((path.clone(), d));
                    Kind::Dir
                }
                dwarfs::InodeKind::File(f) => {
                    let chunks = dwarfs::AsChunks::as_chunks(&f);
                    if let Some(c) = chunks.clone().next() {
                        start = (u64::from(c.section_idx()) << 32) | u64::from(c.offset());
                    }
                    let len = match sizes.get(&id) {
                        Some(&l) => l,
                        None => {
                            let mut l = 0u64;
                            for c in chunks {
                                steps += 1;
                                ensure!(
                                    steps <= lim.chunks,
                                    "the files of the DwarFS image have more than {} chunks: refused",
                                    lim.chunks
                                );
                                l = l.saturating_add(u64::from(c.size()));
                            }
                            sizes.insert(id, l);
                            l
                        }
                    };
                    Kind::File { len }
                }
                dwarfs::InodeKind::Symlink(s) => {
                    let target = s.target();
                    ensure!(
                        target.len() <= lim.path_len,
                        "the DwarFS image has a link target of more than {} bytes: refused",
                        lim.path_len
                    );
                    total += target.len();
                    ensure!(
                        total <= lim.total,
                        "the paths of the DwarFS image take more than {} MiB: refused",
                        lim.total >> 20
                    );
                    Kind::Symlink(PathBuf::from(target))
                }
                // A device, a pipe, a socket, and any kind that a later version of the reader may add.
                _ => Kind::Other,
            };
            out.push(Node {
                path,
                kind,
                mode,
                id,
                start,
            });
        }
    }
    // The tree writer opens each folder once when the paths come in their order (treewriter.rs), as squashfs gives them.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dwarfs_name_is_one_plain_name() {
        for good in ["a", "lib.so.1", "..a", "a b"] {
            assert!(plain_name(good).is_ok(), "{good}");
        }
        for bad in ["", ".", "..", "a/b", "/a", "a\0b", "a/"] {
            assert!(plain_name(bad).is_err(), "{bad:?}");
        }
    }

    fn seed(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fuzz/corpus/fuzz_dwarfs")
            .join(name)
    }

    fn read_all(img: &mut Image, nodes: &[Node]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for n in nodes.iter().filter(|n| matches!(n.kind, Kind::File { .. })) {
            let data = img.read(n, |r| {
                let mut v = Vec::new();
                r.read_to_end(&mut v)?;
                Ok(v)
            });
            out.push((n.path.display().to_string(), data.unwrap()));
        }
        out
    }

    #[test]
    fn dwarfs_images_made_by_mkdwarfs_are_read_as_dwarfsextract_reads_them() {
        // shared-packed: a packed shared_files_table (dwarfs-rs issue #6), which the published crate refuses ("inodes table too short").
        for name in ["seed-shared-packed", "seed-shared-unpacked"] {
            let mut img =
                Image::open(&seed(name), &panpak_core::appimage::Image::Dwarfs(0)).unwrap();
            let nodes = img.nodes().unwrap();
            let files = read_all(&mut img, &nodes);
            let want: Vec<(String, Vec<u8>)> = [
                ("pairs/a1", "A2\n"),
                ("pairs/a2", "A2\n"),
                ("pairs/b1", "B2\n"),
                ("pairs/b2", "B2\n"),
                ("pairs/u1", "U2\n"),
                ("three/a1", "A\n"),
                ("three/a2", "A\n"),
                ("three/a3", "A\n"),
                ("three/u1", "U\n"),
            ]
            .iter()
            .map(|(p, d)| (p.to_string(), d.as_bytes().to_vec()))
            .collect();
            assert_eq!(files, want, "{name}");
        }
        // The tree of an app: folders, files with their modes, an empty file, an empty folder, links; the order of the paths.
        let mut img = Image::open(
            &seed("seed-app-pack-all"),
            &panpak_core::appimage::Image::Dwarfs(0),
        )
        .unwrap();
        let nodes = img.nodes().unwrap();
        let paths: Vec<String> = nodes.iter().map(|n| n.path.display().to_string()).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
        let find = |p: &str| {
            nodes
                .iter()
                .find(|n| n.path == Path::new(p))
                .unwrap()
                .clone()
        };
        assert_eq!(find("AppRun").mode, 0o755);
        assert_eq!(find("usr/lib/data.bin").kind, Kind::File { len: 40000 });
        assert_eq!(find("usr/share/doc/app/empty").kind, Kind::File { len: 0 });
        assert_eq!(find("usr/share/empty-folder").kind, Kind::Dir);
        assert_eq!(
            find("usr/lib/data.link").kind,
            Kind::Symlink(PathBuf::from("data.bin"))
        );
        let files = read_all(&mut img, &nodes);
        assert_eq!(
            files.iter().find(|(p, _)| p == "usr/bin/app").unwrap().1,
            b"#!/bin/sh\necho dwarfs-app-ok\n"
        );
        assert_eq!(files.len(), 6);
    }

    #[test]
    fn a_dwarfs_name_that_is_not_utf8_is_an_error_not_a_panic() {
        // dwarfs-rs issue #5: the published crate panics on such a name; the pinned copy refuses the image.
        for name in ["seed-non-utf8-name", "seed-non-utf8-name-packed"] {
            let e = Image::open(&seed(name), &panpak_core::appimage::Image::Dwarfs(0))
                .err()
                .expect(name);
            assert!(
                e.to_string().starts_with("unreadable DwarFS image: "),
                "{name}: {e}"
            );
        }
    }

    #[test]
    fn the_walk_of_a_dwarfs_index_stops_at_its_bounds_before_the_list_is_made() {
        let img = Image::open(
            &seed("seed-app-default"),
            &panpak_core::appimage::Image::Dwarfs(0),
        )
        .unwrap();
        let Image::Dwarfs { index, .. } = &img else {
            unreachable!()
        };
        let all = dwarfs_nodes(index).unwrap();
        let big = WalkLimits {
            entries: all.len(),
            depth: 128,
            path_len: 4096,
            total: 1 << 20,
            chunks: 1 << 20,
        };
        assert_eq!(dwarfs_nodes_within(index, &big).unwrap().len(), all.len());
        let cases = [
            (
                WalkLimits {
                    entries: all.len() - 1,
                    ..big
                },
                "more than",
            ),
            (WalkLimits { depth: 2, ..big }, "names"),
            (
                WalkLimits {
                    path_len: 10,
                    ..big
                },
                "bytes",
            ),
            (WalkLimits { total: 40, ..big }, "MiB"),
            (WalkLimits { chunks: 0, ..big }, "chunks"),
        ];
        for (lim, said) in cases {
            let e = dwarfs_nodes_within(index, &lim).unwrap_err().to_string();
            assert!(e.contains(said) && e.ends_with(": refused"), "{e}");
        }
    }

    #[test]
    fn the_dwarfs_reader_stops_at_its_limit_of_bytes_unpacked() {
        let read_all = |img: &mut Image| -> Result<()> {
            for n in img
                .nodes()?
                .iter()
                .filter(|n| matches!(n.kind, Kind::File { .. }))
            {
                img.read(n, |r| {
                    std::io::copy(r, &mut std::io::sink())?;
                    Ok(())
                })?;
            }
            Ok(())
        };
        let mut img = Image::open(
            &seed("seed-app-default"),
            &panpak_core::appimage::Image::Dwarfs(0),
        )
        .unwrap();
        img.limit_unpacking(1);
        read_all(&mut img).unwrap();
        assert!(img.unpacked_bytes() > 0);
        let mut img = Image::open(
            &seed("seed-app-default"),
            &panpak_core::appimage::Image::Dwarfs(0),
        )
        .unwrap();
        let Image::Dwarfs { archive, .. } = &mut img else {
            unreachable!()
        };
        archive.set_unpack_limit(0);
        let e = format!("{:#}", read_all(&mut img).unwrap_err());
        assert!(
            e.contains("would pass the limit of 0 bytes unpacked"),
            "{e}"
        );
        assert_eq!(dwarfs_unpack_limit(1 << 20), (4 << 20) + (1 << 30));
        assert_eq!(dwarfs_unpack_limit(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_squashfs_position_that_would_wrap_is_refused_by_the_window_not_by_a_panic() {
        // Found by fuzz_squash: the superblock gives a position that backhand 0.25 adds to the offset of the image without a check.
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fuzz/corpus/fuzz_squash/regress-offset-overflow");
        let head = std::fs::read(&src).unwrap();
        let kind = panpak_core::appimage::image_of(&head, head.len() as u64).unwrap();
        assert!(matches!(kind, panpak_core::appimage::Image::Squashfs(64)));
        let e = Image::open(&src, &kind).err().expect("a malformed image");
        assert!(
            !e.to_string().contains("is malformed (while reading"),
            "{e}"
        );
    }

    #[test]
    fn a_panic_of_the_reader_is_an_error_that_says_so() {
        let e = guarded::<()>("DwarFS", "a file", || panic!("index out of bounds")).unwrap_err();
        assert_eq!(
            e.to_string(),
            "the DwarFS image of the AppImage is malformed (while reading a file); nothing was extracted"
        );
        let e = guarded::<()>("squashfs", "its index", || {
            panic!("attempt to add with overflow")
        })
        .unwrap_err();
        assert_eq!(
            e.to_string(),
            "the squashfs image of the AppImage is malformed (while reading its index); nothing was extracted"
        );
        assert_eq!(guarded("DwarFS", "x", || Ok(3)).unwrap(), 3);
        assert!(
            guarded::<()>("DwarFS", "x", || bail!("plain error"))
                .unwrap_err()
                .to_string()
                == "plain error"
        );
    }
}
