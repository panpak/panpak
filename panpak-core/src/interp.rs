// SPDX-License-Identifier: MIT OR Apache-2.0
//! The interpreter of an ELF program (its `PT_INTERP`), the rewrite of it that `panpak convert` makes, and the one that `panpak build` makes
//! (`to_farm`). PANPAK-FORMAT.md §7.4.
//!
//! Some AppImages name the loader of the C library they carry by a path relative to the working folder
//! (`.//usr/lib64/ld-linux-x86-64.so.2`, GIMP 3.2): the kernel then finds the loader only when the program is started from the
//! root of the tree, so their start script changes to that folder first. In the isolated view the tree is also reachable at the
//! fixed path `/t` (a link made by the runtime), so `convert` rewrites such an interpreter, in place, to `/t/usr/lib64/...`:
//! the two bytes `./` become `/t`, and the length, the layout and the rest of the file stay as they are. Any other relative
//! form would need a longer path and is left as it is.
use std::{fs::File, io, os::unix::fs::FileExt, path::Path};

/// Where the tree of the app is reachable in the isolated view (a link to the tree that the runtime makes for every app).
pub const TREE_LINK: &str = "/t";

/// The relative form that is rewritten, and what it becomes: the same number of bytes.
const RELATIVE: &[u8] = b".//";
const IN_TREE: &[u8] = b"/t/";

/// `PT_INTERP`.
const PT_INTERP: u32 = 3;
/// More program headers than this: not a program this module reads.
const MAX_PHDRS: usize = 128;
/// The longest interpreter segment read (the kernel takes at most `PATH_MAX`).
const MAX_INTERP: u64 = 4096;

/// The interpreter of a program: where its segment is in the file, how long it is, and the path (the bytes before the first NUL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interp {
    pub offset: u64,
    pub size: u64,
    pub path: Vec<u8>,
    /// The kernel refuses a segment whose last byte is not a NUL.
    pub ends_with_nul: bool,
}

/// The interpreter of the ELF file `f` (32 or 64 bits, little-endian), or `None` for a file that is not such an ELF or has none.
pub fn read(f: &File) -> io::Result<Option<Interp>> {
    read_with(&|b, off| f.read_exact_at(b, off))
}

/// `read` of the bytes of a file.
pub fn read_bytes(bytes: &[u8]) -> io::Result<Option<Interp>> {
    read_with(&|b, off| {
        let from = usize::try_from(off).unwrap_or(usize::MAX);
        let part = bytes.get(from..from.saturating_add(b.len()));
        b.copy_from_slice(part.ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    })
}

/// `exact` fills its buffer from an offset, or fails as `FileExt::read_exact_at` does.
fn read_with(exact: &dyn Fn(&mut [u8], u64) -> io::Result<()>) -> io::Result<Option<Interp>> {
    let mut h = [0u8; 64];
    match exact(&mut h, 0) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if &h[0..4] != b"\x7fELF" || h[5] != 1 {
        return Ok(None);
    }
    let u16_at = |o: usize| u16::from_le_bytes([h[o], h[o + 1]]) as usize;
    let (phoff, phsize, phnum, wide) = match h[4] {
        2 => (
            u64::from_le_bytes(h[0x20..0x28].try_into().expect("8 bytes")),
            u16_at(0x36),
            u16_at(0x38),
            true,
        ),
        1 => (
            u32::from_le_bytes(h[0x1c..0x20].try_into().expect("4 bytes")) as u64,
            u16_at(0x2a),
            u16_at(0x2c),
            false,
        ),
        _ => return Ok(None),
    };
    let min = if wide { 56 } else { 32 };
    if phnum == 0 || phnum > MAX_PHDRS || phsize < min || phsize > 256 {
        return Ok(None);
    }
    let mut ph = vec![0u8; phsize * phnum];
    match exact(&mut ph, phoff) {
        Ok(()) => {}
        Err(e) if unreadable(&e) => return Ok(None),
        Err(e) => return Err(e),
    }
    for i in 0..phnum {
        let p = &ph[i * phsize..(i + 1) * phsize];
        if u32::from_le_bytes(p[0..4].try_into().expect("4 bytes")) != PT_INTERP {
            continue;
        }
        let (offset, size) = if wide {
            (
                u64::from_le_bytes(p[8..16].try_into().expect("8 bytes")),
                u64::from_le_bytes(p[32..40].try_into().expect("8 bytes")),
            )
        } else {
            (
                u32::from_le_bytes(p[4..8].try_into().expect("4 bytes")) as u64,
                u32::from_le_bytes(p[16..20].try_into().expect("4 bytes")) as u64,
            )
        };
        if size == 0 || size > MAX_INTERP {
            return Ok(None);
        }
        let mut raw = vec![0u8; size as usize];
        match exact(&mut raw, offset) {
            Ok(()) => {}
            Err(e) if unreadable(&e) => return Ok(None),
            Err(e) => return Err(e),
        }
        let ends_with_nul = raw.last() == Some(&0);
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        raw.truncate(end);
        return Ok(Some(Interp {
            offset,
            size,
            path: raw,
            ends_with_nul,
        }));
    }
    Ok(None)
}

/// An offset past the end of the file, or one that the kernel does not take (above `i64::MAX`: `EINVAL`), comes from a damaged or hostile
/// header: that file has no interpreter to read (the kernel would refuse to run it), and the conversion goes on.
fn unreadable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput
    )
}

/// Does this interpreter path lead into the tree through the link of the view (`/t/...`)?
pub fn in_tree(path: &[u8]) -> bool {
    path.starts_with(IN_TREE)
}

/// How many files of the tree name their interpreter under `/t`: the files that the signed index marks as ELF, opened without following a link. The
/// runtime asks it only where `/t` is missing (a start without the isolated view, one of an app with full access, `doctor` on a machine without the view), so a start in the view
/// pays nothing; a file that cannot be read is not counted.
pub fn programs_in_tree(tree: &Path, entries: &[crate::Entry]) -> usize {
    let Ok(tree) = crate::treefs::Tree::open(tree) else {
        return 0;
    };
    entries
        .iter()
        .filter(|e| matches!(e.kind, crate::Kind::File { .. }) && e.info.is_elf())
        .filter(|e| {
            tree.open_regular_nofollow(&e.path)
                .ok()
                .and_then(|f| read(&f).ok().flatten())
                .is_some_and(|i| in_tree(&i.path))
        })
        .count()
}

/// What `programs_in_package` may do in all, in bytes: the package is read before the person says yes, and its author chooses the chunks. A chunk of Panpak has 256 KiB at most, and a program needs one or two: it is enough for thousands of programs.
const MAX_WORK: u64 = 512 << 20;
/// What reading one chunk counts beside its bytes.
const WORK_OF_A_CHUNK: u64 = 16 << 10;

/// The same count from a package that is not installed yet: of each program only the chunks with its headers are read, and each is checked against its hash. Unlike
/// `programs_in_tree` it fails on what it cannot read, and past `MAX_WORK`: who asks must not promise anything then.
pub fn programs_in_package(
    f: &mut File,
    chunks: &[crate::Chunk],
    entries: &[crate::Entry],
) -> anyhow::Result<usize> {
    let mut n = 0;
    let left = std::cell::Cell::new(MAX_WORK);
    let spend = |work: u64| match left.get().checked_sub(work) {
        Some(l) => {
            left.set(l);
            Ok(())
        }
        None => Err(io::Error::other("too much to read")),
    };
    for e in entries.iter().filter(|e| e.info.is_elf()) {
        let crate::Kind::File { chunks: ids } = &e.kind else {
            continue;
        };
        // The last chunk that was read, and where it starts in the file.
        let last = std::cell::RefCell::new((usize::MAX, 0u64, Vec::new()));
        let file = std::cell::RefCell::new(&mut *f);
        let exact = |b: &mut [u8], off: u64| -> io::Result<()> {
            let mut done = 0;
            while done < b.len() {
                let want = (off.checked_add(done as u64)).ok_or(io::ErrorKind::UnexpectedEof)?;
                let mut last = last.borrow_mut();
                if last.0 == usize::MAX || want < last.1 || want - last.1 >= last.2.len() as u64 {
                    // Forward from the last chunk; an offset before it is looked for from the start.
                    let (mut at, mut start) = match last.0 {
                        k if k != usize::MAX && want >= last.1 => (k, last.1),
                        _ => (0, 0),
                    };
                    let work = loop {
                        spend(1)?;
                        let id = *ids.get(at).ok_or(io::ErrorKind::UnexpectedEof)?;
                        let c = chunks.get(id as usize);
                        let len = c.map_or(0, |c| c.raw as u64);
                        if want - start < len {
                            break len + c.map_or(0, |c| c.comp as u64);
                        }
                        start += len;
                        at += 1;
                    };
                    spend(work + WORK_OF_A_CHUNK)?;
                    let bytes = crate::read_chunks(&mut file.borrow_mut(), chunks, &ids[at..=at])
                        .map_err(io::Error::other)?;
                    *last = (at, start, bytes);
                }
                let from = (want - last.1) as usize;
                let k = (last.2.len() - from).min(b.len() - done);
                b[done..done + k].copy_from_slice(&last.2[from..from + k]);
                done += k;
            }
            Ok(())
        };
        n += usize::from(read_with(&exact)?.is_some_and(|i| in_tree(&i.path)));
    }
    Ok(n)
}

/// What `rewrite` did with one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rewrite {
    /// Not an ELF program, or its interpreter is an absolute path: nothing to do.
    Untouched,
    /// `.//X` became `/t/X`.
    Rewritten,
    /// A relative interpreter of another form (or one that leaves the tree): left as it is. The text, for the note of `convert`.
    Left(String),
}

/// Rewrite in place the interpreter of `f` (opened for reading and writing) when it has the form `.//X`, with `X` a plain path
/// inside the tree (no `..`, not empty): it becomes `/t/X`, the same number of bytes, at the same place. Nothing else of the file
/// changes, so the result is the same bytes every time.
pub fn rewrite(f: &File) -> io::Result<Rewrite> {
    let Some(i) = read(f)? else {
        return Ok(Rewrite::Untouched);
    };
    if i.path.first() == Some(&b'/') {
        return Ok(Rewrite::Untouched);
    }
    let shown = || {
        String::from_utf8_lossy(&i.path)
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .take(200)
            .collect::<String>()
    };
    let rest = i.path.strip_prefix(RELATIVE);
    let plain = rest.is_some_and(|r| {
        !r.is_empty()
            && r[0] != b'/'
            && r.iter().all(|&b| b >= 0x20 && b != 0x7f)
            && r.split(|&b| b == b'/').all(|c| c != b".." && c != b".")
    });
    if !plain || !i.ends_with_nul {
        return Ok(Rewrite::Left(shown()));
    }
    f.write_all_at(&IN_TREE[..RELATIVE.len() - 1], i.offset)?;
    // Read back: the segment must now name the same file under `/t`.
    let after = read(f)?;
    let want: Vec<u8> = IN_TREE
        .iter()
        .chain(rest.unwrap_or_default())
        .copied()
        .collect();
    if after.as_ref().map(|a| &a.path) != Some(&want) {
        return Err(io::Error::other(
            "the interpreter did not read back as written",
        ));
    }
    Ok(Rewrite::Rewritten)
}

/// For `convert`: a program whose interpreter is a relative path of another form than `.//X` (which `rewrite` handles), that leads to nothing from the
/// root of the tree (`leads_somewhere` says no), gets the entry `loader` of the farm (`to`, shorter) as interpreter, in place, padded with NUL bytes
/// (PANPAK-FORMAT.md §7.9). Such a program asks for a loader relative to the working folder, which its start script chose (Cura 5.14's
/// `lib64/ld-linux-x86-64.so.2`, found in the folder of the runtime its `AppRun` picks); the runtime does not change the folder, and the farm holds the
/// loader of the glibc chosen for the tree. A path with `..`, `.`, a control byte, no NUL at the end, or that leads somewhere is left as it is.
/// The text of the old interpreter when it was rewritten.
pub fn relative_to_farm(
    f: &File,
    to: &str,
    leads_somewhere: impl Fn(&Path) -> bool,
) -> io::Result<Option<String>> {
    let Some(i) = read(f)? else {
        return Ok(None);
    };
    let Ok(text) = std::str::from_utf8(&i.path) else {
        return Ok(None);
    };
    let plain = !text.is_empty()
        && !text.starts_with('/')
        && text.bytes().all(|b| b >= 0x20 && b != 0x7f)
        && text
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..");
    if !plain || !i.ends_with_nul || leads_somewhere(Path::new(text)) {
        return Ok(None);
    }
    Ok(match to_farm(f, text, to)? {
        ToFarm::Rewritten => Some(text.to_string()),
        _ => None,
    })
}

/// The folders that an app writes in the isolated view, under which an interpreter names a loader that the app itself puts there: the temporary folders and
/// the home (`/var/home` on Fedora Atomic). The view does not start directly a file written there (W^X, PANPAK-FORMAT.md §3.1.8).
pub const WRITABLE_FOLDERS: &[&str] = &[
    "/tmp/",
    "/var/tmp/",
    "/dev/shm/",
    "/home/",
    "/var/home/",
    "/root/",
];

/// For `convert`: a program whose interpreter is an absolute path under one of `WRITABLE_FOLDERS` gets the entry `loader` of the farm (`to`, shorter)
/// as interpreter, in place, padded with NUL bytes (PANPAK-FORMAT.md §7.9). Such a program asks for a loader that its start script writes at each start
/// (appimage-builder's AppRun copies the loader it chose to `/tmp/appimage-<id>-ld-linux-x86-64.so.2`); in the view that file is written by the app and
/// is not run, and the farm holds the loader of the glibc chosen for the tree. A path with `.`, `..`, an empty name, a control byte or no NUL at the
/// end is left as it is, and so is every other absolute path (the loaders of the system). The text of the old interpreter when it was rewritten.
pub fn writable_to_farm(f: &File, to: &str) -> io::Result<Option<String>> {
    let Some(i) = read(f)? else {
        return Ok(None);
    };
    let Ok(text) = std::str::from_utf8(&i.path) else {
        return Ok(None);
    };
    let Some(prefix) = WRITABLE_FOLDERS.iter().find(|p| text.starts_with(*p)) else {
        return Ok(None);
    };
    let rest = &text[prefix.len()..];
    let plain = !rest.is_empty()
        && text.bytes().all(|b| b >= 0x20 && b != 0x7f)
        && rest
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..");
    if !plain || !i.ends_with_nul {
        return Ok(None);
    }
    Ok(match to_farm(f, text, to)? {
        ToFarm::Rewritten => Some(text.to_string()),
        _ => None,
    })
}

/// What `to_farm` did to a program.
#[derive(Debug, PartialEq, Eq)]
pub enum ToFarm {
    /// No interpreter (a library, a static program): nothing to do.
    Untouched,
    /// The interpreter was `from` and is now `to`.
    Rewritten,
    /// The interpreter was already `to`.
    Already,
    /// Another interpreter: the text, for the error of `panpak build`.
    Other(String),
}

/// Rewrite in place the interpreter of `f` (opened for reading and writing) from `from`, the loader of the build image, to `to`, the entry `loader`
/// of the farm (PANPAK-FORMAT.md §7.4, "The programs of a built package"). `to` is shorter: the rest of the segment is filled with NUL bytes, so
/// the length, the layout and the rest of the file stay as they are, and the same input gives the same bytes.
pub fn to_farm(f: &File, from: &str, to: &str) -> io::Result<ToFarm> {
    let Some(i) = read(f)? else {
        return Ok(ToFarm::Untouched);
    };
    if i.path == to.as_bytes() {
        return Ok(ToFarm::Already);
    }
    if i.path != from.as_bytes() || !i.ends_with_nul || to.len() as u64 >= i.size {
        let shown = String::from_utf8_lossy(&i.path)
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .take(200)
            .collect();
        return Ok(ToFarm::Other(shown));
    }
    let mut seg = vec![0u8; i.size as usize];
    seg[..to.len()].copy_from_slice(to.as_bytes());
    f.write_all_at(&seg, i.offset)?;
    if read(f)?.map(|a| a.path) != Some(to.as_bytes().to_vec()) {
        return Err(io::Error::other(
            "the interpreter did not read back as written",
        ));
    }
    Ok(ToFarm::Rewritten)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loader_of_the_image_becomes_the_loader_of_the_farm_padded_with_nul() {
        let p = std::env::temp_dir().join(format!("panpak-interp-farm-{}", std::process::id()));
        let mut want = elf64(b"/lib64/ld-linux-x86-64.so.2\0", 200);
        fs::write(&p, &want).unwrap();
        let rw = |p: &PathBuf| {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(p)
                .unwrap()
        };
        let (from, to) = ("/lib64/ld-linux-x86-64.so.2", "/t/.farm/loader");
        assert_eq!(to_farm(&rw(&p), from, to).unwrap(), ToFarm::Rewritten);
        let i = read(&rw(&p)).unwrap().unwrap();
        assert_eq!((i.path.as_slice(), i.size), (&b"/t/.farm/loader"[..], 28));
        // Only the segment changed: the path, then NUL bytes to its end.
        want[200..228].copy_from_slice(b"/t/.farm/loader\0\0\0\0\0\0\0\0\0\0\0\0\0");
        assert_eq!(fs::read(&p).unwrap(), want);
        assert_eq!(to_farm(&rw(&p), from, to).unwrap(), ToFarm::Already);
        fs::write(&p, elf64(b"/lib/ld-linux.so.2\0", 200)).unwrap();
        assert_eq!(
            to_farm(&rw(&p), from, to).unwrap(),
            ToFarm::Other("/lib/ld-linux.so.2".into())
        );
        fs::write(&p, b"not an elf").unwrap();
        assert_eq!(to_farm(&rw(&p), from, to).unwrap(), ToFarm::Untouched);
        fs::remove_file(&p).unwrap();
    }
    use std::{fs, io::Write, path::PathBuf};

    #[test]
    fn a_relative_interpreter_that_leads_nowhere_becomes_the_loader_of_the_farm() {
        let p = std::env::temp_dir().join(format!("panpak-interp-rel-{}", std::process::id()));
        let rw = |p: &PathBuf| {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(p)
                .unwrap()
        };
        let to = "/t/.farm/loader";
        let mut want = elf64(b"lib64/ld-linux-x86-64.so.2\0", 200);
        fs::write(&p, &want).unwrap();
        // It leads to a file of the tree: left as it is.
        assert_eq!(relative_to_farm(&rw(&p), to, |_| true).unwrap(), None);
        assert_eq!(fs::read(&p).unwrap(), want);
        // It leads nowhere (Cura 5.14): the loader of the farm, padded with NUL bytes; nothing else of the file changes.
        let asked = std::cell::RefCell::new(None);
        let got = relative_to_farm(&rw(&p), to, |q| {
            *asked.borrow_mut() = Some(q.to_path_buf());
            false
        })
        .unwrap();
        assert_eq!(got.as_deref(), Some("lib64/ld-linux-x86-64.so.2"));
        assert_eq!(
            asked.into_inner(),
            Some(PathBuf::from("lib64/ld-linux-x86-64.so.2"))
        );
        want[200..227].copy_from_slice(b"/t/.farm/loader\0\0\0\0\0\0\0\0\0\0\0\0");
        assert_eq!(fs::read(&p).unwrap(), want);
        // Absolute, `.//` (for `rewrite`), `..`, `./`, not an ELF: left.
        for interp in [
            &b"/lib64/ld-linux-x86-64.so.2\0"[..],
            b".//usr/lib64/ld-linux-x86-64.so.2\0",
            b"../lib64/ld-linux-x86-64.so.2\0",
            b"./ld-linux-x86-64.so.2\0",
        ] {
            let b = elf64(interp, 200);
            fs::write(&p, &b).unwrap();
            assert_eq!(
                relative_to_farm(&rw(&p), to, |_| false).unwrap(),
                None,
                "{interp:?}"
            );
            assert_eq!(fs::read(&p).unwrap(), b);
        }
        fs::write(&p, b"#!/bin/sh\n").unwrap();
        assert_eq!(relative_to_farm(&rw(&p), to, |_| false).unwrap(), None);
        fs::remove_file(&p).unwrap();
    }

    #[test]
    fn a_loader_in_a_folder_that_the_app_writes_becomes_the_loader_of_the_farm() {
        let p = std::env::temp_dir().join(format!("panpak-interp-tmp-{}", std::process::id()));
        let rw = |p: &PathBuf| {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(p)
                .unwrap()
        };
        let to = "/t/.farm/loader";
        // appimage-builder's form (bauh 0.10.7): the loader that its AppRun copies to /tmp at each start.
        let tmp = b"/tmp/appimage-FN6qZ1D-ld-linux-x86-64.so.2\0";
        let mut want = elf64(tmp, 200);
        fs::write(&p, &want).unwrap();
        assert_eq!(
            writable_to_farm(&rw(&p), to).unwrap().as_deref(),
            Some("/tmp/appimage-FN6qZ1D-ld-linux-x86-64.so.2")
        );
        let mut seg = b"/t/.farm/loader".to_vec();
        seg.resize(tmp.len(), 0);
        want[200..200 + tmp.len()].copy_from_slice(&seg);
        assert_eq!(fs::read(&p).unwrap(), want);
        // Again: it is the farm's now, nothing changes.
        assert_eq!(writable_to_farm(&rw(&p), to).unwrap(), None);
        assert_eq!(fs::read(&p).unwrap(), want);
        for (interp, moved) in [
            (&b"/var/tmp/x/ld.so\0"[..], true),
            (b"/dev/shm/ld-linux.so.2\0", true),
            (b"/home/someone/.cache/ld.so\0", true),
            (b"/var/home/someone/ld.so\0", true),
            (b"/root/.cache/ld-linux.so.2\0", true),
            // The loaders of the system, the tree under /t, relative forms, other places: left as they are.
            (b"/lib64/ld-linux-x86-64.so.2\0", false),
            (b"/usr/lib64/ld-linux-x86-64.so.2\0", false),
            (b"/t/usr/lib64/ld-linux-x86-64.so.2\0", false),
            (b"/run/user/1000/ld.so\0", false),
            (b"lib64/ld-linux-x86-64.so.2\0", false),
            (b"/tmpx/ld.so\0", false),
            // `..`, `.`, an empty name, only the folder, a control byte: left.
            (b"/tmp/../lib64/ld.so\0", false),
            (b"/tmp/./ld.so\0", false),
            (b"/tmp//ld.so\0", false),
            (b"/tmp/\0", false),
            (b"/tmp/l\x1bd.so\0", false),
            // Too short to take `/t/.farm/loader` and a NUL: `to_farm` leaves it.
            (b"/tmp/l\0", false),
        ] {
            let b = elf64(interp, 200);
            fs::write(&p, &b).unwrap();
            let got = writable_to_farm(&rw(&p), to).unwrap();
            assert_eq!(got.is_some(), moved, "{interp:?}");
            if !moved {
                assert_eq!(fs::read(&p).unwrap(), b, "{interp:?}");
            }
        }
        // No NUL at the end of the segment: the kernel refuses it, left.
        let b = elf64(b"/tmp/appimage-x-ld-linux-x86-64.so.2", 200);
        fs::write(&p, &b).unwrap();
        assert_eq!(writable_to_farm(&rw(&p), to).unwrap(), None);
        assert_eq!(fs::read(&p).unwrap(), b);
        fs::write(&p, b"#!/bin/sh\n").unwrap();
        assert_eq!(writable_to_farm(&rw(&p), to).unwrap(), None);
        fs::remove_file(&p).unwrap();
    }

    /// An ELF64 with one program header of type PT_INTERP whose segment (the bytes `interp`) starts at `at`.
    fn elf64(interp: &[u8], at: usize) -> Vec<u8> {
        let mut b = vec![0u8; at.max(64 + 56)];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 1;
        b[6] = 1;
        b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        b[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
        b[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&PT_INTERP.to_le_bytes());
        b[64 + 8..64 + 16].copy_from_slice(&(at as u64).to_le_bytes());
        b[64 + 32..64 + 40].copy_from_slice(&(interp.len() as u64).to_le_bytes());
        b.truncate(at);
        b.extend_from_slice(interp);
        b.extend_from_slice(b"rest of the file");
        b
    }

    /// The path of the loader may lie across two chunks; a chunk that is not the signed one is an error, not a no.
    #[test]
    fn the_programs_of_a_package_are_counted_from_their_chunks() {
        let p = std::env::temp_dir().join(format!("panpak-interp-pkg-{}", std::process::id()));
        let (mut body, mut chunks, mut entries) = (Vec::new(), Vec::new(), Vec::new());
        for (name, bytes, elf) in [
            ("in", elf64(b"/t/lib/ld.so\0", 200), true),
            ("host", elf64(b"/lib64/ld-linux-x86-64.so.2\0", 200), true),
            ("text", elf64(b"/t/lib/ld.so\0", 200), false),
            ("cut", elf64(b"/t/lib/ld.so\0", 200)[..90].to_vec(), true),
        ] {
            let mut ids = Vec::new();
            for part in bytes.chunks(70) {
                let comp = zstd::encode_all(part, 3).unwrap();
                ids.push(chunks.len() as u32);
                chunks.push(crate::Chunk {
                    hash: *blake3::hash(part).as_bytes(),
                    off: body.len() as u64,
                    comp: comp.len() as u32,
                    raw: part.len() as u32,
                });
                body.extend(comp);
            }
            let info = crate::FileInfo {
                flags: if elf { crate::FILE_ELF } else { 0 },
                ..Default::default()
            };
            entries.push(crate::Entry {
                path: name.into(),
                mode: 0o755,
                kind: crate::Kind::File { chunks: ids },
                info,
            });
        }
        fs::write(&p, &body).unwrap();
        let mut f = File::open(&p).unwrap();
        assert_eq!(programs_in_package(&mut f, &chunks, &entries).unwrap(), 1);
        chunks[0].hash[0] ^= 1;
        assert!(programs_in_package(&mut f, &chunks, &entries).is_err());
        fs::remove_file(&p).unwrap();
    }

    /// Hostile packages: the work has an end, whatever the index says.
    #[test]
    fn the_work_on_a_package_has_an_end() {
        let p = std::env::temp_dir().join(format!("panpak-interp-work-{}", std::process::id()));
        let entry = |ids: Vec<u32>| crate::Entry {
            path: "x".into(),
            mode: 0o755,
            kind: crate::Kind::File { chunks: ids },
            info: crate::FileInfo {
                flags: crate::FILE_ELF,
                ..Default::default()
            },
        };
        let mut body = Vec::new();
        let mut chunk = |part: &[u8]| {
            let comp = zstd::encode_all(part, 3).unwrap();
            let c = crate::Chunk {
                hash: *blake3::hash(part).as_bytes(),
                off: body.len() as u64,
                comp: comp.len() as u32,
                raw: part.len() as u32,
            };
            body.extend(comp);
            c
        };
        // Many programs that share one large chunk.
        let mut large = elf64(b"/lib64/ld.so\0", 200);
        large.resize(1 << 20, 0);
        let one = vec![chunk(&large)];
        let many: Vec<_> = (0..100_000).map(|_| entry(vec![0])).collect();
        // The largest table of program headers, in chunks of one byte.
        let mut head = elf64(b"/lib64/ld.so\0", 200)[..64].to_vec();
        head[0x36..0x38].copy_from_slice(&256u16.to_le_bytes());
        head[0x38..0x3a].copy_from_slice(&(MAX_PHDRS as u16).to_le_bytes());
        let small = vec![chunk(&head), chunk(&[0])];
        let mut ids = vec![1u32; 256 * MAX_PHDRS + 1];
        ids[0] = 0;
        let far = vec![entry(ids); 2];
        // Chunks of one byte with many empty frames behind it. Without their compressed size this file is within the limit.
        let mut head = head.clone();
        head[0x38..0x3a].copy_from_slice(&40u16.to_le_bytes());
        let head = chunk(&head);
        let mut frames = zstd::encode_all(&[0u8][..], 3).unwrap();
        let empty = zstd::encode_all(&[][..], 3).unwrap();
        while frames.len() < 64 << 10 {
            frames.extend(&empty);
        }
        let heavy = vec![
            head,
            crate::Chunk {
                hash: *blake3::hash(&[0]).as_bytes(),
                off: body.len() as u64,
                comp: frames.len() as u32,
                raw: 1,
            },
        ];
        body.extend(frames);
        let mut ids = vec![1u32; 256 * 40 + 1];
        ids[0] = 0;
        let packed = vec![entry(ids)];
        fs::write(&p, &body).unwrap();
        let mut f = File::open(&p).unwrap();
        for (chunks, entries) in [(&one, &many), (&small, &far), (&heavy, &packed)] {
            let e = programs_in_package(&mut f, chunks, entries).unwrap_err();
            assert_eq!(e.to_string(), "too much to read");
        }
        fs::remove_file(&p).unwrap();
    }

    /// The same as an ELF32.
    fn elf32(interp: &[u8], at: usize) -> Vec<u8> {
        let mut b = vec![0u8; at.max(52 + 32)];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 1;
        b[5] = 1;
        b[6] = 1;
        b[0x1c..0x20].copy_from_slice(&52u32.to_le_bytes());
        b[0x2a..0x2c].copy_from_slice(&32u16.to_le_bytes());
        b[0x2c..0x2e].copy_from_slice(&1u16.to_le_bytes());
        b[52..56].copy_from_slice(&PT_INTERP.to_le_bytes());
        b[52 + 4..52 + 8].copy_from_slice(&(at as u32).to_le_bytes());
        b[52 + 16..52 + 20].copy_from_slice(&(interp.len() as u32).to_le_bytes());
        b.truncate(at);
        b.extend_from_slice(interp);
        b
    }

    fn file(tag: &str, bytes: &[u8]) -> (PathBuf, File) {
        let p = std::env::temp_dir().join(format!("panpak-interp-{tag}-{}", std::process::id()));
        let mut f = File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        (
            p.clone(),
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&p)
                .unwrap(),
        )
    }

    const GIMP: &[u8] = b".//usr/lib64/ld-linux-x86-64.so.2\0";

    #[test]
    fn the_relative_form_of_gimp_becomes_the_same_path_under_t_and_only_two_bytes_change() {
        let before = elf64(GIMP, 4096);
        let (p, f) = file("gimp", &before);
        assert_eq!(rewrite(&f).unwrap(), Rewrite::Rewritten);
        let after = fs::read(&p).unwrap();
        assert_eq!(after.len(), before.len());
        let changed: Vec<usize> = (0..after.len())
            .filter(|&i| after[i] != before[i])
            .collect();
        assert_eq!(changed, vec![4096, 4097], "only `./` changes");
        assert_eq!(
            read(&f).unwrap().unwrap().path,
            b"/t/usr/lib64/ld-linux-x86-64.so.2"
        );
        assert!(in_tree(&read(&f).unwrap().unwrap().path));
        // A second pass finds an absolute path and leaves the file alone.
        assert_eq!(rewrite(&f).unwrap(), Rewrite::Untouched);
        assert_eq!(fs::read(&p).unwrap(), after);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn the_same_input_gives_the_same_bytes() {
        let (p1, f1) = file("repro1", &elf64(GIMP, 200));
        let (p2, f2) = file("repro2", &elf64(GIMP, 200));
        rewrite(&f1).unwrap();
        rewrite(&f2).unwrap();
        assert_eq!(fs::read(&p1).unwrap(), fs::read(&p2).unwrap());
        let _ = fs::remove_file(&p1);
        let _ = fs::remove_file(&p2);
    }

    #[test]
    fn an_elf32_is_rewritten_too() {
        let (p, f) = file("e32", &elf32(b".//lib/ld-linux.so.2\0", 128));
        assert_eq!(rewrite(&f).unwrap(), Rewrite::Rewritten);
        assert_eq!(read(&f).unwrap().unwrap().path, b"/t/lib/ld-linux.so.2");
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn other_relative_forms_are_left_as_they_are_and_said() {
        for (tag, interp, shown) in [
            ("dot", &b"./usr/lib64/ld.so\0"[..], "./usr/lib64/ld.so"),
            ("bare", b"lib/ld.so\0", "lib/ld.so"),
            ("up", b".//../lib64/ld.so\0", ".//../lib64/ld.so"),
            ("dotdir", b".//./lib64/ld.so\0", ".//./lib64/ld.so"),
            ("empty", b".//\0", ".//"),
            ("triple", b".///usr/ld.so\0", ".///usr/ld.so"),
            ("nonul", b".//usr/ld.so", ".//usr/ld.so"),
            ("control", b".//usr/\x1b[2Jld.so\0", ".//usr/?[2Jld.so"),
        ] {
            let before = elf64(interp, 300);
            let (p, f) = file(tag, &before);
            assert_eq!(
                rewrite(&f).unwrap(),
                Rewrite::Left(shown.to_string()),
                "{tag}"
            );
            assert_eq!(fs::read(&p).unwrap(), before, "{tag}: not written");
            let _ = fs::remove_file(&p);
        }
    }

    #[test]
    fn absolute_interpreters_files_that_are_not_elf_and_libraries_are_untouched() {
        for (tag, bytes) in [
            ("abs", elf64(b"/lib64/ld-linux-x86-64.so.2\0", 300)),
            ("text", b"#!/bin/sh\necho hi\n".to_vec()),
            ("short", b"\x7fEL".to_vec()),
            ("lib", {
                let mut b = elf64(b"x\0", 300);
                b[64..68].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD, no PT_INTERP
                b
            }),
        ] {
            let (p, f) = file(tag, &bytes);
            assert_eq!(rewrite(&f).unwrap(), Rewrite::Untouched, "{tag}");
            assert_eq!(fs::read(&p).unwrap(), bytes);
            let _ = fs::remove_file(&p);
        }
    }

    #[test]
    fn offsets_that_the_kernel_cannot_read_are_no_interpreter_and_the_file_is_left_alone() {
        // e_phoff and p_offset at 2^63 and above: pread gives EINVAL, not a short read.
        let mut b = elf64(GIMP, 300);
        b[64 + 8..64 + 16].copy_from_slice(&(1u64 << 63).to_le_bytes());
        let (p, f) = file("einval-seg", &b);
        assert_eq!(read(&f).unwrap(), None);
        assert_eq!(rewrite(&f).unwrap(), Rewrite::Untouched);
        assert_eq!(fs::read(&p).unwrap(), b);
        let _ = fs::remove_file(&p);
        let mut b = elf64(GIMP, 300);
        b[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes());
        let (p, f) = file("einval-ph", &b);
        assert_eq!(read(&f).unwrap(), None);
        assert_eq!(fs::read(&p).unwrap(), b);
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn the_programs_under_t_are_counted_from_the_elf_files_of_the_index() {
        let tree = std::env::temp_dir().join(format!("panpak-interp-count-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tree);
        fs::create_dir_all(tree.join("bin")).unwrap();
        fs::write(tree.join("bin/a"), elf64(b"/t/lib/ld.so\0", 200)).unwrap();
        fs::write(tree.join("bin/b"), elf64(b"/t/lib/ld.so\0", 200)).unwrap();
        fs::write(
            tree.join("bin/c"),
            elf64(b"/lib64/ld-linux-x86-64.so.2\0", 200),
        )
        .unwrap();
        fs::write(tree.join("bin/d"), elf64(b".//lib/ld.so\0", 200)).unwrap();
        std::os::unix::fs::symlink("a", tree.join("bin/l")).unwrap();
        let elf = crate::FileInfo {
            flags: crate::FILE_ELF,
            ..Default::default()
        };
        let file = |p: &str, info: crate::FileInfo| crate::Entry {
            path: PathBuf::from(p),
            mode: 0o755,
            kind: crate::Kind::File { chunks: vec![] },
            info,
        };
        let entries = vec![
            file("bin/a", elf.clone()),
            file("bin/b", Default::default()), // not marked ELF by the index: not read
            file("bin/c", elf.clone()),
            file("bin/d", elf.clone()),
            file("bin/l", elf.clone()), // a link where the index says file: not followed
            file("bin/missing", elf.clone()),
        ];
        assert_eq!(programs_in_tree(&tree, &entries), 1);
        let _ = fs::remove_dir_all(&tree);
    }

    #[test]
    fn the_caps_of_the_reader_hold_for_a_file_that_is_otherwise_readable() {
        // Each file is whole and readable, so only the cap says None: an interpreter segment longer than 4096 bytes, more than 128 program
        // headers, a program header longer than 256 bytes. The same file one step below each cap is read, so the cases are not refused for
        // another reason. `programs_in_tree` reads the files of a signed package outside the sandbox: these caps bound what one file costs.
        let long = |n: usize| [b"/t/".as_slice(), &vec![b'a'; n - 4], b"\0"].concat();
        for (tag, n, some) in [("interp-4096", 4096, true), ("interp-4097", 4097, false)] {
            let (p, f) = file(tag, &elf64(&long(n), 300));
            assert_eq!(read(&f).unwrap().is_some(), some, "{tag}");
            let _ = fs::remove_file(&p);
        }
        for (tag, phnum, some) in [("phnum-128", 128u16, true), ("phnum-129", 129, false)] {
            let at = 64 + 56 * phnum as usize;
            let mut b = elf64(GIMP, at);
            b[0x38..0x3a].copy_from_slice(&phnum.to_le_bytes());
            let (p, f) = file(tag, &b);
            assert_eq!(read(&f).unwrap().is_some(), some, "{tag}");
            let _ = fs::remove_file(&p);
        }
        for (tag, phsize, some) in [("phsize-256", 256u16, true), ("phsize-257", 257, false)] {
            let mut b = elf64(GIMP, 400);
            b[0x36..0x38].copy_from_slice(&phsize.to_le_bytes());
            let (p, f) = file(tag, &b);
            assert_eq!(read(&f).unwrap().is_some(), some, "{tag}");
            let _ = fs::remove_file(&p);
        }
    }

    #[test]
    fn a_segment_outside_the_file_is_no_interpreter() {
        let mut b = elf64(GIMP, 300);
        b[64 + 8..64 + 16].copy_from_slice(&(1u64 << 40).to_le_bytes());
        let (p, f) = file("outside", &b);
        assert_eq!(read(&f).unwrap(), None);
        assert_eq!(rewrite(&f).unwrap(), Rewrite::Untouched);
        let _ = fs::remove_file(&p);
    }
}
