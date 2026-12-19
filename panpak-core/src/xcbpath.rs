// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether the X11 client library of the system reads `DISPLAY` in the form of a path (PANPAK-FORMAT.md §9).
//!
//! An app with `x11 = true` reaches the X server through its socket. libxcb 1.15 and older try the abstract socket of the display first
//! (`@/tmp/.X11-unix/X<n>`) and stop on the error that the Landlock scope of abstract Unix sockets gives, whatever the form of `DISPLAY`;
//! from 1.16 a `DISPLAY` that is a path (`/tmp/.X11-unix/X<n>`) goes to that socket only. So the scope stays on for an X11 app only when the
//! system's `libxcb.so.1` (the copy that every app loads, `abi::SYSTEM_ONLY`) reads the path form, and the runtime then gives `DISPLAY` as a
//! path. Measured: results of 2026-12-19 cited in THREAT-MODEL.md KL-1.
//!
//! The sign is the string `unix:` alone in the file of the library, read as data and never run: in the sources of libxcb 1.16 and 1.17 it is
//! only in the code that reads the path form (`strncmp(name, "unix:", 5)`), and 1.15 has none. No exported symbol tells the versions apart.
//! A compiler can write a five-byte comparison without the string: then the sign is missing and the scope stays off, as without it.
//!
//! The app may load its own copy instead: a converted app starts from its `AppRun`, and an `AppRun` can put the folders of the app before the
//! system's in `LD_LIBRARY_PATH` (the binary `AppRun` of appimage-builder does: Cura 5.14 then loads its libxcb, older than 1.16). So every copy of
//! `libxcb.so.1` in the tree must have the sign too (`app_copies`, `for_app`); otherwise the scope is off for that app, as without the sign.
use std::{collections::HashMap, fs::File, io::Read, path::Path, path::PathBuf};

/// The library whose file is read.
pub const SONAME: &str = "libxcb.so.1";

/// A larger file is not read (libxcb is under 200 KiB): taken as unreadable.
pub const MAX_SIZE: u64 = 16 << 20;

/// With more copies of libxcb in one tree none is read: the scope is off for that app.
pub const MAX_APP_COPIES: usize = 16;

/// The string `unix:` alone: a NUL byte before and after.
const SIGN: &[u8] = b"\0unix:\0";

/// What the file of the system's libxcb says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    /// It reads `DISPLAY` as a path: the scope of abstract sockets stays on.
    ReadsPath,
    /// No sign: the scope is off for X11 apps.
    NoSign,
    /// The file cannot be read, or is larger than `MAX_SIZE`: the scope is off for X11 apps.
    Unreadable,
    /// The system has no `libxcb.so.1`: the scope is off for X11 apps.
    NoLibrary,
    /// A copy of `libxcb.so.1` in the tree of the app has no sign or cannot be read, or the tree has more than `MAX_APP_COPIES`: the scope is off for
    /// that app.
    AppCopy,
}

impl Sign {
    pub fn reads_path(self) -> bool {
        self == Sign::ReadsPath
    }

    /// Why the scope is off, for the lines of the stub and of `doctor`.
    pub fn why_not(self) -> &'static str {
        match self {
            Sign::ReadsPath => "",
            Sign::NoSign => "the X11 library of the system (libxcb older than 1.16) cannot reach the display by its path",
            Sign::Unreadable => "the X11 library of the system could not be read",
            Sign::NoLibrary => "the system has no X11 library (libxcb)",
            Sign::AppCopy => "the app carries its own X11 library (libxcb), and not every copy of it shows that it reaches the display by its path (older than 1.16, unreadable, or more than 16 copies)",
        }
    }
}

/// The sign of the file at `path` (a library of the system; links are followed).
pub fn sign_of(path: &Path) -> Sign {
    match File::open(path) {
        Ok(f) => sign_of_reader(f),
        Err(_) => Sign::Unreadable,
    }
}

/// The sign of the bytes that `r` gives, at most `MAX_SIZE` of them.
pub fn sign_of_reader(r: impl Read) -> Sign {
    let mut b = Vec::new();
    if r.take(MAX_SIZE + 1).read_to_end(&mut b).is_err() || b.len() as u64 > MAX_SIZE {
        return Sign::Unreadable;
    }
    sign_of_bytes(&b)
}

/// The sign of a file already read.
pub fn sign_of_bytes(b: &[u8]) -> Sign {
    if b.windows(SIGN.len()).any(|w| w == SIGN) {
        Sign::ReadsPath
    } else {
        Sign::NoSign
    }
}

/// The copies of libxcb in the tree, from the signed index: every file whose SONAME is `libxcb.so.1`, or whose name is `libxcb.so.1` or begins with
/// `libxcb.so.1.` (a link with that name leads to one of them). Sorted, each once. A copy that is missed cannot open what the scope closes: the app
/// then fails to reach the display, it gets no more.
pub fn app_copies(entries: &[crate::Entry]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter(|e| matches!(e.kind, crate::Kind::File { .. }))
        .filter(|e| {
            let name = e.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            e.info.soname.as_deref() == Some(SONAME)
                || name == SONAME
                || name.starts_with("libxcb.so.1.")
        })
        .map(|e| e.path.to_string_lossy().into_owned())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The sign for an app: the system's first (without its sign no copy is read), then the copies of the tree (`app_copies`) in order, each read by
/// `read` (the caller's reader, which gives `Unreadable` for a copy it cannot read); the first copy without the sign stops the reading. With more
/// than `MAX_APP_COPIES` copies none is read.
pub fn for_app(system: Sign, copies: &[String], mut read: impl FnMut(&str) -> Sign) -> Sign {
    if !system.reads_path() {
        return system;
    }
    if copies.len() > MAX_APP_COPIES {
        return Sign::AppCopy;
    }
    if copies.iter().all(|c| read(c).reads_path()) {
        Sign::ReadsPath
    } else {
        Sign::AppCopy
    }
}

/// The sign of the system's libxcb, from the map of the system's libraries (`abi::host_libs`).
pub fn of_system(host: &HashMap<String, PathBuf>) -> Sign {
    host.get(SONAME).map_or(Sign::NoLibrary, |p| sign_of(p))
}

/// `DISPLAY` as a path, for a local display `:N` or `:N.0`; `None` for any other form (a host, a screen other than 0, a path already),
/// which keeps the scope off.
pub fn path_display(display: &str) -> Option<String> {
    let d = display.strip_prefix(':')?;
    let (n, screen) = d.split_once('.').unwrap_or((d, "0"));
    (!n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit()) && screen == "0")
        .then(|| format!("/tmp/.X11-unix/X{n}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(tag: &str, bytes: &[u8]) -> PathBuf {
        let p = std::env::temp_dir().join(format!("panpak-xcbpath-{tag}-{}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn the_sign_is_the_string_alone_and_the_scope_stays_off_without_it() {
        // Present (libxcb 1.16 and later): the string alone in the read-only data.
        let p = file(
            "with",
            b"\x7fELF....\0xcb_connect\0unix:\0/tmp/.X11-unix/X\0",
        );
        assert_eq!(sign_of(&p), Sign::ReadsPath);
        // Absent (1.15: only "unix"), or not alone (part of a longer string): no sign.
        std::fs::write(&p, b"\x7fELF....\0unix\0/tmp/.X11-unix/X\0").unwrap();
        assert_eq!(sign_of(&p), Sign::NoSign);
        std::fs::write(&p, b"\0xunix:\0\0unix:x\0").unwrap();
        assert_eq!(sign_of(&p), Sign::NoSign);
        // Larger than the cap: unreadable, even with the sign.
        let mut big = vec![0u8; MAX_SIZE as usize];
        big.extend_from_slice(b"\0unix:\0");
        std::fs::write(&p, &big).unwrap();
        assert_eq!(sign_of(&p), Sign::Unreadable);
        std::fs::remove_file(&p).unwrap();
        // A file that is not there, or a folder: unreadable.
        assert_eq!(sign_of(&p), Sign::Unreadable);
        assert_eq!(sign_of(&std::env::temp_dir()), Sign::Unreadable);
        // From the map of the system: no libxcb.so.1, or the file of the one it names.
        assert_eq!(of_system(&HashMap::new()), Sign::NoLibrary);
        let q = file("sys", b"\0unix:\0");
        assert_eq!(
            of_system(&HashMap::from([(SONAME.to_string(), q.clone())])),
            Sign::ReadsPath
        );
        std::fs::remove_file(&q).unwrap();
        assert_eq!(
            of_system(&HashMap::from([(SONAME.to_string(), q)])),
            Sign::Unreadable
        );
        assert!(
            Sign::ReadsPath.reads_path()
                && !Sign::NoSign.reads_path()
                && Sign::ReadsPath.why_not().is_empty()
        );
        for s in [
            Sign::NoSign,
            Sign::Unreadable,
            Sign::NoLibrary,
            Sign::AppCopy,
        ] {
            assert!(!s.reads_path() && !s.why_not().is_empty());
        }
    }

    fn entry(path: &str, kind: crate::Kind, soname: Option<&str>) -> crate::Entry {
        crate::Entry {
            path: PathBuf::from(path),
            mode: 0o644,
            kind,
            info: crate::FileInfo {
                flags: if soname.is_some() {
                    crate::FILE_ELF | crate::FILE_HAS_SONAME
                } else {
                    0
                },
                soname: soname.map(str::to_string),
                ..Default::default()
            },
        }
    }

    #[test]
    fn the_copies_of_the_tree_are_found_by_soname_and_by_name() {
        let file = || crate::Kind::File { chunks: vec![] };
        let entries = vec![
            entry(
                "usr/lib/x86_64-linux-gnu/libxcb.so.1.1.0",
                file(),
                Some("libxcb.so.1"),
            ),
            entry(
                "usr/lib/x86_64-linux-gnu/libxcb.so.1",
                crate::Kind::Link("libxcb.so.1.1.0".into()),
                None,
            ),
            entry("lib/odd-name.so", file(), Some("libxcb.so.1")),
            entry("libxcb.so.1", file(), None),
            entry(
                "usr/lib/libxcb-cursor.so.0",
                file(),
                Some("libxcb-cursor.so.0"),
            ),
            entry("usr/lib/libxcb.so.10", file(), Some("libxcb.so.10")),
        ];
        assert_eq!(
            app_copies(&entries),
            [
                "lib/odd-name.so",
                "libxcb.so.1",
                "usr/lib/x86_64-linux-gnu/libxcb.so.1.1.0"
            ]
        );
    }

    #[test]
    fn a_copy_of_the_tree_without_the_sign_turns_the_scope_off() {
        use Sign::*;
        let names = |n: usize| (0..n).map(|i| format!("c{i}")).collect::<Vec<_>>();
        // Each copy's sign by its name, and how many were read.
        let run = |system: Sign, copies: &[String], signs: &[Sign]| {
            let mut read = 0;
            let s = for_app(system, copies, |c| {
                read += 1;
                signs[c[1..].parse::<usize>().unwrap()]
            });
            (s, read)
        };
        // The system first: without its sign no copy is read.
        assert_eq!(run(NoSign, &names(1), &[ReadsPath]), (NoSign, 0));
        assert_eq!(run(NoLibrary, &[], &[]), (NoLibrary, 0));
        // No copy, or every copy with the sign: the scope stays on.
        assert_eq!(run(ReadsPath, &[], &[]), (ReadsPath, 0));
        assert_eq!(run(ReadsPath, &names(2), &[ReadsPath; 2]), (ReadsPath, 2));
        // A copy without the sign (Cura 5.14: libxcb 1.15 in usr/lib/x86_64-linux-gnu) or that cannot be read: off, and the reading stops there.
        assert_eq!(
            run(ReadsPath, &names(3), &[NoSign, ReadsPath, ReadsPath]),
            (AppCopy, 1)
        );
        assert_eq!(run(ReadsPath, &names(1), &[Unreadable]), (AppCopy, 1));
        let old = sign_of_bytes(b"\0unix\0/tmp/.X11-unix/X\0");
        assert_eq!(run(ReadsPath, &names(1), &[old]), (AppCopy, 1));
        // Too many copies: off, and none is read.
        let many = vec![ReadsPath; MAX_APP_COPIES + 1];
        assert_eq!(
            run(ReadsPath, &names(MAX_APP_COPIES), &many),
            (ReadsPath, MAX_APP_COPIES)
        );
        assert_eq!(
            run(ReadsPath, &names(MAX_APP_COPIES + 1), &many),
            (AppCopy, 0)
        );
    }

    #[test]
    fn only_a_local_display_becomes_a_path() {
        assert_eq!(path_display(":0").as_deref(), Some("/tmp/.X11-unix/X0"));
        assert_eq!(path_display(":12.0").as_deref(), Some("/tmp/.X11-unix/X12"));
        for d in [
            "",
            ":",
            ":0.1",
            ":x",
            "localhost:0",
            "unix:0",
            "/tmp/.X11-unix/X0",
            ":0/x",
            ":1234567",
            ":0.0.0",
        ] {
            assert_eq!(path_display(d), None, "{d}");
        }
    }
}
