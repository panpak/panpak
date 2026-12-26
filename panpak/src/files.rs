// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where `pack` takes the files of a package from: a folder, or the image of an AppImage that was never unpacked (`convert`). Both give the list and the bytes that the
//! folder of `convert` has, so the package is the same (PANPAK-FORMAT.md §7.9, "The image of the AppImage"). A file is read as it comes, never put whole on a disk or
//! in memory, but for an ELF file, which has to be looked at from end to end.

use crate::image::{self, Image};
use crate::treewriter;
use anyhow::{ensure, Context, Result};
use panpak_core::{elfsym, FileInfo, FILE_ELF, FILE_SETS_LD_PATH};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// One name of the tree.
pub enum Name {
    Dir,
    File,
    Link(String),
    /// A device, a pipe or a socket: no package holds one.
    Other,
}

/// What is done with the content of a file.
type Take<'a> = &'a mut dyn FnMut(&mut dyn Read) -> Result<()>;

/// The files that become a package.
pub trait Files: Send {
    /// Every name but the root, in the order of the paths, each with its mode bits (`0o7777`).
    fn list(&self) -> Result<Vec<(PathBuf, u32, Name)>>;
    /// Give the content of the regular file `rel` to `take`, from its start.
    fn stream(&mut self, rel: &Path, take: Take<'_>) -> Result<()>;
    /// How long the regular file `rel` is said to be, to make room for it at once. Nothing is decided on it.
    fn length(&self, rel: &Path) -> u64;
    /// How a message names the file `rel`.
    fn shown(&self, rel: &Path) -> PathBuf;
    /// Every file is about to be read once more. `order` is put in the order that costs least, when the caller takes any.
    fn reading(&mut self, order: Option<&mut Vec<(PathBuf, u32)>>);

    /// The first bytes of the regular file `rel`, `most` at most.
    fn start_of(&mut self, rel: &Path, most: usize) -> Result<Vec<u8>> {
        let mut b = Vec::new();
        // One byte more, so that the end is found without more room. A length that is not true costs no more than the room that the checks of the index allow.
        let room = usize::try_from(self.length(rel)).unwrap_or(0);
        let _ = b.try_reserve_exact(room.min(most).saturating_add(1));
        self.stream(rel, &mut |r| {
            r.take(most as u64).read_to_end(&mut b)?;
            Ok(())
        })?;
        Ok(b)
    }
}

/// The files of a folder.
pub struct Folder(pub PathBuf);

impl Files for Folder {
    fn list(&self) -> Result<Vec<(PathBuf, u32, Name)>> {
        crate::list_folder(&self.0)
    }
    fn stream(&mut self, rel: &Path, take: Take<'_>) -> Result<()> {
        let p = self.shown(rel);
        take(&mut File::open(&p).with_context(|| format!("read {}", p.display()))?)
    }
    fn shown(&self, rel: &Path) -> PathBuf {
        self.0.join(rel)
    }
    fn length(&self, rel: &Path) -> u64 {
        std::fs::metadata(self.shown(rel)).map_or(0, |m| m.len())
    }
    fn reading(&mut self, _: Option<&mut Vec<(PathBuf, u32)>>) {}
}

/// What a file held when something was decided on it, and the refusal of one that holds something else when it is written: a decision never stands for a content that is
/// not the one of the package. What was read is remembered by its hash.
pub struct Checked<'a> {
    files: &'a mut dyn Files,
    /// What was read of each file.
    seen: HashMap<PathBuf, Vec<Start>>,
}

/// The start of a file that was read.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Start {
    len: u64,
    /// The file ended there: one that is longer now is another one.
    whole: bool,
    hash: blake3::Hash,
}

impl<'a> Checked<'a> {
    pub fn new(files: &'a mut dyn Files) -> Self {
        Checked {
            files,
            seen: HashMap::new(),
        }
    }

    /// The hash of a file that was read from end to end.
    pub fn hash_of(&self, rel: &Path) -> Option<blake3::Hash> {
        self.seen.get(rel)?.iter().find(|s| s.whole).map(|s| s.hash)
    }

    /// `stream` of a file that goes into the package.
    pub fn stream_to_write(&mut self, rel: &Path, take: Take<'_>) -> Result<()> {
        let seen = self.seen.get(rel).map_or(&[][..], |v| v);
        let shown = self.files.shown(rel);
        self.files.stream(rel, &mut |r| {
            let mut r = Prefixes {
                inner: r,
                at: 0,
                left: seen.iter().map(|s| (*s, blake3::Hasher::new())).collect(),
            };
            take(&mut r)?;
            ensure!(
                r.left.iter().all(|(s, now)| {
                    let long = if s.whole {
                        r.at == s.len
                    } else {
                        r.at >= s.len
                    };
                    long && now.finalize() == s.hash
                }),
                "{} changed while it was read; nothing was written",
                shown.display()
            );
            Ok(())
        })
    }
}

/// A reader that hashes the start of what goes through it, up to each of some lengths.
struct Prefixes<'a> {
    inner: &'a mut dyn Read,
    at: u64,
    left: Vec<(Start, blake3::Hasher)>,
}

impl Read for Prefixes<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        for (start, hasher) in &mut self.left {
            let more = start.len.saturating_sub(self.at).min(n as u64) as usize;
            hasher.update(&buf[..more]);
        }
        self.at += n as u64;
        Ok(n)
    }
}

impl Files for Checked<'_> {
    fn list(&self) -> Result<Vec<(PathBuf, u32, Name)>> {
        self.files.list()
    }
    fn stream(&mut self, rel: &Path, take: Take<'_>) -> Result<()> {
        self.files.stream(rel, take)
    }
    fn shown(&self, rel: &Path) -> PathBuf {
        self.files.shown(rel)
    }
    fn reading(&mut self, order: Option<&mut Vec<(PathBuf, u32)>>) {
        self.files.reading(order)
    }
    fn length(&self, rel: &Path) -> u64 {
        self.files.length(rel)
    }
    fn start_of(&mut self, rel: &Path, most: usize) -> Result<Vec<u8>> {
        let b = self.files.start_of(rel, most)?;
        let read = Start {
            len: b.len() as u64,
            whole: b.len() < most,
            hash: blake3::hash(&b),
        };
        let seen = self.seen.entry(rel.to_path_buf()).or_default();
        if !seen.contains(&read) {
            seen.push(read);
        }
        Ok(b)
    }
}

/// The files of an image, with the ones that `convert` made or changed over them, as the folder that it unpacks to has them.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`convert` still unpacks the image")
)]
pub struct FromImage {
    image: Image,
    names: BTreeMap<PathBuf, (u32, Place)>,
    /// The bytes of the files that the index lists.
    bytes: u64,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`convert` still unpacks the image")
)]
enum Place {
    Dir,
    Link(String),
    InImage(image::Node),
    Made(Vec<u8>),
}

/// The mode of every folder that `convert` makes, whatever the image says, and the one of a link.
const DIR_MODE: u32 = 0o755;
const LINK_MODE: u32 = 0o777;

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`convert` still unpacks the image")
)]
impl FromImage {
    /// The names of `image`, after the checks of `convert` on its index (entries, bytes, the largest file, the paths). What a folder cannot hold is refused here: a name
    /// twice, a file where a folder has to be, a name or a target that is too long.
    pub fn new(mut image: Image) -> Result<Self> {
        let nodes = image.nodes()?;
        crate::check_image_index(&mut image, &nodes)?;
        let bytes = nodes
            .iter()
            .map(|n| match n.kind {
                image::Kind::File { len } => len,
                _ => 0,
            })
            .fold(0u64, u64::saturating_add);
        let mut list = panpak_core::listfs::List::default();
        let mut names = BTreeMap::new();
        for n in nodes {
            use panpak_core::listfs::Node;
            let (mode, node, place) = match &n.kind {
                image::Kind::Dir => (DIR_MODE, Node::Dir, Place::Dir),
                image::Kind::Symlink(t) => {
                    let t = t.to_str().context("non-UTF-8 symlink target")?.to_string();
                    (LINK_MODE, Node::Link(t.clone()), Place::Link(t))
                }
                image::Kind::File { .. } => (n.mode, Node::File, Place::InImage(n.clone())),
                image::Kind::Other => continue,
            };
            list.add(&n.path, node)?;
            names.insert(n.path, (mode, place));
        }
        let mut out = FromImage {
            image,
            names,
            bytes,
        };
        // The folders that the image has only as part of a path.
        for p in out.names.keys().cloned().collect::<Vec<_>>() {
            out.folders_above(&p)?;
        }
        Ok(out)
    }

    fn folders_above(&mut self, rel: &Path) -> Result<()> {
        for d in rel
            .ancestors()
            .skip(1)
            .filter(|d| !d.as_os_str().is_empty())
        {
            match self.names.get(d) {
                Some((_, Place::Dir)) => break,
                Some(_) => anyhow::bail!(
                    "{} is inside {}, which is not a folder",
                    rel.display(),
                    d.display()
                ),
                None => self.names.insert(d.to_path_buf(), (DIR_MODE, Place::Dir)),
            };
        }
        Ok(())
    }

    /// Put a file that `convert` made at `rel`, in the place of the one of the image if there is one, with the folders on its way.
    pub fn put(&mut self, rel: &Path, mode: u32, bytes: Vec<u8>) -> Result<()> {
        treewriter::check_path(rel)?;
        ensure!(
            !matches!(self.names.get(rel), Some((_, Place::Dir))),
            "{} is a folder of the image",
            rel.display()
        );
        self.folders_above(rel)?;
        self.names
            .insert(rel.to_path_buf(), (mode, Place::Made(bytes)));
        Ok(())
    }
}

impl Files for FromImage {
    fn list(&self) -> Result<Vec<(PathBuf, u32, Name)>> {
        Ok(self
            .names
            .iter()
            .map(|(p, (mode, place))| {
                let name = match place {
                    Place::Dir => Name::Dir,
                    Place::Link(t) => Name::Link(t.clone()),
                    Place::InImage(_) | Place::Made(_) => Name::File,
                };
                (p.clone(), *mode, name)
            })
            .collect())
    }
    fn stream(&mut self, rel: &Path, take: Take<'_>) -> Result<()> {
        match self.names.get(rel) {
            Some((_, Place::Made(b))) => take(&mut b.as_slice()),
            Some((_, Place::InImage(node))) => {
                let len = match node.kind {
                    image::Kind::File { len } => len,
                    _ => 0,
                };
                self.image.read(node, |r| {
                    let mut r = Declared {
                        inner: r,
                        left: len,
                    };
                    take(&mut r).with_context(|| format!("read {} of the image", rel.display()))
                })
            }
            _ => anyhow::bail!("{} is not a file of the image", rel.display()),
        }
    }
    fn shown(&self, rel: &Path) -> PathBuf {
        rel.to_path_buf()
    }
    fn length(&self, rel: &Path) -> u64 {
        match self.names.get(rel) {
            Some((_, Place::Made(b))) => b.len() as u64,
            Some((_, Place::InImage(n))) => match n.kind {
                image::Kind::File { len } => len,
                _ => 0,
            },
            _ => 0,
        }
    }
    fn reading(&mut self, order: Option<&mut Vec<(PathBuf, u32)>>) {
        self.image.limit_unpacking(self.bytes);
        if let Some(order) = order {
            order.sort_by_cached_key(|(p, _)| match self.names.get(p) {
                Some((_, Place::InImage(n))) => self.image.place_of(n),
                _ => 0,
            });
        }
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`convert` still unpacks the image")
)]
/// The content of a file of an image, which has to be as long as the index says: the checks were made on that length.
struct Declared<'a> {
    inner: &'a mut dyn Read,
    left: u64,
}

impl Read for Declared<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let wrong = if n as u64 > self.left {
            "the file is longer than the index of the image says"
        } else if n == 0 && !buf.is_empty() && self.left > 0 {
            "the file is shorter than the index of the image says"
        } else {
            self.left -= n as u64;
            return Ok(n);
        };
        Err(std::io::Error::new(std::io::ErrorKind::InvalidData, wrong))
    }
}

/// What `pack` has to know of a file before it writes any. An answer that is an error is one only where it is used.
pub struct Facts {
    pub is_program: bool,
    /// The interpreter that a program names.
    pub interp: std::io::Result<Option<panpak_core::interp::Interp>>,
    pub needs: Result<Vec<String>>,
    /// The highest `GLIBC_x.y` that it asks.
    pub glibc: Result<Option<Vec<u32>>>,
    /// `None`: not an ELF file. `Some(None)`: one with no SONAME.
    pub soname: Option<Option<String>>,
    /// A start script that sets the library path.
    sets_path: bool,
}

impl Default for Facts {
    /// A file with nothing to know.
    fn default() -> Self {
        Facts {
            is_program: false,
            interp: Ok(None),
            needs: Ok(Vec::new()),
            glibc: Ok(None),
            soname: None,
            sets_path: false,
        }
    }
}

/// The most bytes of a script that is looked at for `LD_LIBRARY_PATH` (PANPAK-FORMAT.md §4).
const SCRIPT_MAX: usize = 64 << 10;

impl Facts {
    /// An ELF file, from its bytes. `shown` is how a message names it, `rel` its path in the tree.
    fn of_elf(bytes: &[u8], rel: &Path, shown: &Path, mode: u32) -> Facts {
        let soname = elfsym::soname_in(bytes);
        Facts {
            is_program: panpak_core::libpath::is_program_bytes(rel, mode, bytes),
            interp: panpak_core::interp::read_bytes(bytes),
            needs: panpak_core::elf_needs_in(bytes, shown.parent().unwrap_or(Path::new(""))),
            glibc: elfsym::glibc_asks_in(bytes).map(|a| a.0),
            soname,
            sets_path: false,
        }
    }

    /// The signed facts about the file (PANPAK-FORMAT.md §4): an ELF file (and its SONAME), or a script that sets `LD_LIBRARY_PATH` itself (an executable of at most 64 KiB
    /// that starts with `#!`, not named like a library).
    pub fn info(&self, shown: &Path) -> Result<FileInfo> {
        // The index is read by every client: a SONAME that its reader refuses would make a package that nobody can open.
        if let Some(n) = self
            .soname
            .iter()
            .flatten()
            .find(|n| n.chars().any(|c| c.is_control() || c == '/'))
        {
            anyhow::bail!("{}: the SONAME {n:?} has a control character or a slash: make the library again with a plain SONAME", shown.display());
        }
        Ok(FileInfo {
            flags: match (&self.soname, self.sets_path) {
                (Some(_), _) => FILE_ELF,
                (None, true) => FILE_SETS_LD_PATH,
                _ => 0,
            },
            soname: self.soname.clone().flatten(),
            patch: None,
            ext: Vec::new(),
        })
    }
}

/// The facts of every file. Only an ELF file is read whole, one at a time.
pub fn facts(
    files: &mut dyn Files,
    mut names: Vec<(PathBuf, u32)>,
) -> Result<HashMap<PathBuf, Facts>> {
    let mut out = HashMap::with_capacity(names.len());
    files.reading(Some(&mut names));
    for (rel, mode) in &names {
        let head = files.start_of(rel, 4)?;
        let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let known = if head == b"\x7fELF" {
            let bytes = files.start_of(rel, usize::MAX)?;
            Facts::of_elf(&bytes, rel, &files.shown(rel), *mode)
        } else if head.starts_with(b"#!")
            && head.len() == 4
            && mode & 0o111 != 0
            && !name.contains(".so")
        {
            let text = files.start_of(rel, SCRIPT_MAX + 1)?;
            Facts {
                sets_path: text.len() <= SCRIPT_MAX
                    && std::str::from_utf8(&text)
                        .is_ok_and(panpak_core::libpath::sets_library_path),
                ..Facts::default()
            }
        } else {
            Facts::default()
        };
        out.insert(rel.clone(), known);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use panpak_core::appimage::Image as At;

    /// A squashfs image: what is a folder ends with `/`, a link has its target after `->`.
    fn squashfs(at: &Path, what: &[(&str, u16, &[u8])]) {
        use backhand::{FilesystemWriter, NodeHeader};
        let mut w = FilesystemWriter::default();
        w.set_root_mode(0o755);
        for (path, mode, bytes) in what {
            let h = NodeHeader::new(*mode, 0, 0, 0);
            if let Some(dir) = path.strip_suffix('/') {
                w.push_dir(dir, h).unwrap();
            } else if let Some((from, to)) = path.split_once("->") {
                w.push_symlink(to, from, h).unwrap();
            } else {
                w.push_file(std::io::Cursor::new(bytes.to_vec()), path, h)
                    .unwrap();
            }
        }
        w.write(File::create(at).unwrap()).unwrap();
    }

    fn work(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stub"), b"FAKE-STUB").unwrap();
        d
    }

    fn pack(files: &mut dyn Files, dir: &Path) -> Result<Vec<u8>> {
        let out = dir.join("x.panpak");
        crate::pack_files(
            files,
            &dir.join("stub"),
            &"29".repeat(32),
            &crate::TrustArgs {
                recovery: format!("blake3:{}", "0".repeat(64)),
                ..Default::default()
            },
            Some(&out),
            Vec::new(),
            crate::Previous::None,
            3,
            false,
        )?;
        let b = std::fs::read(&out)?;
        std::fs::remove_file(&out)?;
        Ok(b)
    }

    fn toml() -> Vec<u8> {
        let key = panpak_core::parse_secret(&"29".repeat(32))
            .unwrap()
            .verifying_key();
        format!(
            "[app]\nid=\"org.example.image\"\nname=\"I\"\nversion=\"1\"\nentry=\"go\"\n[update]\nkey=\"ed25519:{}\"\n",
            panpak_core::hex(key.as_bytes())
        )
        .into_bytes()
    }

    /// The package made from an image is, byte by byte, the one made from the folder that `convert` unpacks it to: with a squashfs and with a DwarFS image.
    #[test]
    fn an_image_and_its_folder_make_the_same_package() {
        let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fuzz/corpus");
        // A library of the system, for what is read of an ELF file.
        let library = ["/lib/x86_64-linux-gnu/libm.so.6", "/lib64/libm.so.6"]
            .iter()
            .find_map(|p| std::fs::read(p).ok());
        // More than one chunk, and bytes that no compressor makes smaller.
        let mut x = 1u64;
        let large: Vec<u8> = (0..3 << 20)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        let dir = work("same");
        // Folders with other rights than the ones that `convert` gives them, and files with theirs.
        let own = dir.join("own.squashfs");
        squashfs(
            &own,
            &[
                ("a/", 0o775, b""),
                ("a/b/", 0o2755, b""),
                ("a/b/run", 0o775, b"#!/bin/sh\nexport LD_LIBRARY_PATH=/x\n"),
                ("a/empty", 0o600, b""),
                ("l->a/b", 0o777, b""),
            ],
        );
        for (image, at) in [
            (own, At::Squashfs(0)),
            (seeds.join("fuzz_squash/seed-zstd"), At::Squashfs(0)),
            (seeds.join("fuzz_dwarfs/seed-app-default"), At::Dwarfs(0)),
        ] {
            let mut made = vec![
                ("panpak.toml", 0o644, toml()),
                ("go", 0o755, b"#!/bin/sh\n".to_vec()),
                ("new/folder/large", 0o644, large.clone()),
            ];
            made.extend(library.clone().map(|b| ("libm.so.6", 0o755, b)));
            // As `convert` unpacks it.
            let tree = dir.join("tree");
            std::fs::create_dir_all(&tree).unwrap();
            let mut tw = treewriter::TreeWriter::new(&tree).unwrap();
            let mut img = Image::open(&image, &at).unwrap();
            let nodes = img.nodes().unwrap();
            crate::check_image_index(&mut img, &nodes).unwrap();
            for i in img.write_order(&nodes) {
                let n = &nodes[i];
                match &n.kind {
                    image::Kind::Dir => tw.make_dir(&n.path).unwrap(),
                    image::Kind::File { .. } => {
                        drop(img.read(n, |r| tw.write_from(&n.path, r, n.mode)).unwrap())
                    }
                    image::Kind::Symlink(t) => tw.symlink(&n.path, t).unwrap(),
                    image::Kind::Other => {}
                }
            }
            let mut from = FromImage::new(Image::open(&image, &at).unwrap()).unwrap();
            for (p, mode, b) in &made {
                tw.replace_file(Path::new(p), b, *mode).unwrap();
                from.put(Path::new(p), *mode, b.clone()).unwrap();
            }
            let a = pack(&mut Folder(tree.clone()), &dir).unwrap();
            let b = pack(&mut from, &dir).unwrap();
            assert!(
                a.len() > large.len() && a == b,
                "{}: the packages differ",
                image.display()
            );
            drop(tw);
            std::fs::remove_dir_all(&tree).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_image_that_no_folder_can_hold_is_refused() {
        let dir = work("refused");
        let deep = "d/".repeat(200) + "f";
        let long = "n".repeat(256);
        for (what, said) in [
            (&[(deep.as_str(), 0o644, &b"x"[..])][..], "path"),
            (&[(long.as_str(), 0o644, &b"x"[..])][..], "name"),
        ] {
            let image = dir.join("image");
            use backhand::{FilesystemWriter, NodeHeader};
            let mut w = FilesystemWriter::default();
            for (p, mode, b) in what {
                let h = NodeHeader::new(*mode, 0, 0, 0);
                w.push_dir_all(Path::new(p).parent().unwrap(), h).unwrap();
                w.push_file(std::io::Cursor::new(b.to_vec()), p, h).unwrap();
            }
            w.write(File::create(&image).unwrap()).unwrap();
            let e = FromImage::new(Image::open(&image, &At::Squashfs(0)).unwrap())
                .err()
                .unwrap_or_else(|| panic!("accepted: {said}"));
            assert!(format!("{e:#}").contains(said), "{e:#}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_as_long_as_the_index_says_and_no_other() {
        for (says, ok) in [(3u64, true), (2, false), (4, false), (0, false)] {
            let mut b = Vec::new();
            let mut inner = &b"abc"[..];
            let r = Declared {
                inner: &mut inner,
                left: says,
            }
            .read_to_end(&mut b);
            assert_eq!(r.is_ok(), ok, "{says}");
        }
    }

    /// A file that is another one when it is written stops the package, whatever was read of it to decide.
    #[test]
    fn a_file_that_changed_after_a_decision_on_it_stops_the_package() {
        /// Gives `after` from the second time that `name` is read further than its first bytes.
        struct Changing(Folder, &'static str, Vec<u8>, u32);
        impl Files for Changing {
            fn list(&self) -> Result<Vec<(PathBuf, u32, Name)>> {
                self.0.list()
            }
            fn stream(&mut self, rel: &Path, take: Take<'_>) -> Result<()> {
                if rel == Path::new(self.1) {
                    self.3 += 1;
                    if self.3 > 2 {
                        return take(&mut self.2.as_slice());
                    }
                }
                self.0.stream(rel, take)
            }
            fn shown(&self, rel: &Path) -> PathBuf {
                self.0.shown(rel)
            }
            fn reading(&mut self, order: Option<&mut Vec<(PathBuf, u32)>>) {
                self.0.reading(order)
            }
            fn length(&self, rel: &Path) -> u64 {
                self.0.length(rel)
            }
        }
        let dir = work("changed");
        let tree = dir.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("panpak.toml"), toml()).unwrap();
        let tw = |name: &str, b: &[u8]| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(tree.join(name), b).unwrap();
            std::fs::set_permissions(tree.join(name), PermissionsExt::from_mode(0o755)).unwrap();
        };
        tw("go", b"#!/bin/sh\n");
        tw("run", b"#!/bin/sh\nexport LD_LIBRARY_PATH=/x\n");
        pack(&mut Folder(tree.clone()), &dir).unwrap();
        tw("none", b"");
        tw("data", b"some data");
        let first = &b"#!/bin/sh\nexport LD_LIBRARY_PATH=/x\n"[..];
        for (name, after) in [
            ("run", b"#!/bin/sh\nexport LD_LIBRARY_PATH=/y\n".to_vec()),
            ("run", b"#!/b".to_vec()),
            ("run", Vec::new()),
            ("run", [first, b"more\n"].concat()),
            ("none", b"\x7fELF and more".to_vec()),
            // Only its first bytes were read, to know that there is nothing to decide.
            ("data", b"\x7fELF and more".to_vec()),
        ] {
            // A script is read twice to decide, the others once.
            let read = u32::from(name != "run");
            let mut files = Changing(Folder(tree.clone()), name, after, read);
            let e = pack(&mut files, &dir).unwrap_err();
            assert!(
                format!("{e:#}").contains("changed while it was read"),
                "{e:#}"
            );
            assert!(!dir.join("x.panpak").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
