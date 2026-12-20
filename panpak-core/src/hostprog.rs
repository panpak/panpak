// SPDX-License-Identifier: MIT OR Apache-2.0
//! The programs of the system that Panpak runs outside the sandbox (THREAT-MODEL.md §2.7).
//!
//! They are taken only from the folders of the system, and only when the file, after its links, belongs to root and only root can change it,
//! and so can every folder on its way. Never from `PATH`, from a running process or from a folder of the user: an app that can write the
//! hidden folders of the home could put a program there, and Panpak would run it outside the sandbox.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The folders of the system where these programs are looked for, in this order. A folder that is the same as an earlier one (`/bin` as a
/// link to `/usr/bin`) is looked in once. `/usr/sbin` and `/sbin` hold `ldconfig` on Debian, Ubuntu and openSUSE; the last is NixOS's.
pub const SYSTEM_DIRS: [&str; 5] = [
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
    "/run/current-system/sw/bin",
];

/// The program `name` of the system: its real path, after the links, when it passes the checks of the module.
pub fn find(name: &str) -> Option<PathBuf> {
    find_in(name, &SYSTEM_DIRS, 0, None)
}

/// A command for the program `name` of the system, with `name` as its `argv[0]` (some programs choose what to do by the name they are
/// started with), or None when it is not there.
pub fn command(name: &str) -> Option<std::process::Command> {
    use std::os::unix::process::CommandExt as _;
    let path = find(name)?;
    let mut c = std::process::Command::new(path);
    c.arg0(name);
    Some(c)
}

/// The text that says that `name` was not found as a program of the system.
pub fn not_found(name: &str) -> String {
    format!(
        "{name} was not found among the system programs ({}, owned by root)",
        SYSTEM_DIRS.join(", ")
    )
}

/// A plain file name: no `/`, not `.` or `..`, no control character, not empty.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

/// `find` with the folders and the owner as parameters, for the tests, which also stop the check of the folders at `top` (the temporary
/// folder of the tests may be one that the group can write).
pub(crate) fn find_in(
    name: &str,
    dirs: &[&str],
    owner: u32,
    top: Option<&Path>,
) -> Option<PathBuf> {
    if !plain(name) {
        return None;
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let Ok(real) = std::fs::canonicalize(d) else {
            continue;
        };
        if seen.contains(&real) {
            continue;
        }
        seen.push(real.clone());
        if let Some(p) = checked(&real.join(name), owner, top) {
            return Some(p);
        }
    }
    None
}

/// The real path of `p` when it is a regular executable file of `owner` that only its owner can change, in folders that only `owner` or
/// root can change. A folder that others can write is accepted only with the sticky bit (as `/nix/store`): there they cannot remove or
/// rename what belongs to another, and the next part of the path is checked too.
fn checked(p: &Path, owner: u32, top: Option<&Path>) -> Option<PathBuf> {
    let real = std::fs::canonicalize(p).ok()?;
    let m = std::fs::metadata(&real).ok()?;
    if !m.is_file() || m.uid() != owner || m.mode() & 0o022 != 0 || m.mode() & 0o111 == 0 {
        return None;
    }
    let mut dir = real.parent();
    while let Some(d) = dir.filter(|d| top.is_none_or(|t| d.starts_with(t) && *d != t)) {
        let m = std::fs::metadata(d).ok()?;
        let others_write = m.mode() & 0o022 != 0;
        let sticky = m.mode() & 0o1000 != 0;
        if (m.uid() != owner && m.uid() != 0) || (others_write && !sticky) {
            return None;
        }
        dir = d.parent();
    }
    Some(real)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn uid() -> u32 {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-hostprog-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        d
    }

    fn program(dir: &Path, name: &str, mode: u32) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    fn dirs(v: &[&Path]) -> Vec<String> {
        v.iter().map(|p| p.to_str().unwrap().to_string()).collect()
    }

    fn find_here(name: &str, d: &[String]) -> Option<PathBuf> {
        let refs: Vec<&str> = d.iter().map(String::as_str).collect();
        let top = std::env::temp_dir().canonicalize().unwrap();
        find_in(name, &refs, uid(), Some(&top))
    }

    #[test]
    fn a_program_of_the_owner_that_only_the_owner_can_change_is_found_in_the_first_folder() {
        let base = scratch("found");
        let (a, b) = (base.join("a"), base.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir(d).unwrap();
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        program(&b, "tool", 0o755);
        let d = dirs(&[&a, &b]);
        assert_eq!(
            find_here("tool", &d),
            Some(b.join("tool").canonicalize().unwrap())
        );
        program(&a, "tool", 0o755);
        assert_eq!(
            find_here("tool", &d),
            Some(a.join("tool").canonicalize().unwrap())
        );
        assert_eq!(find_here("none", &d), None);
    }

    #[test]
    fn a_program_that_others_can_change_or_cannot_run_is_not_taken() {
        let base = scratch("modes");
        let d = dirs(&[&base]);
        program(&base, "group", 0o775);
        program(&base, "world", 0o757);
        program(&base, "data", 0o644);
        std::fs::create_dir(base.join("folder")).unwrap();
        for n in ["group", "world", "data", "folder"] {
            assert_eq!(find_here(n, &d), None, "{n}");
        }
    }

    #[test]
    fn the_links_are_followed_and_their_end_is_checked() {
        let base = scratch("links");
        let (bin, real) = (base.join("bin"), base.join("real"));
        for d in [&bin, &real] {
            std::fs::create_dir(d).unwrap();
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let target = program(&real, "tool-1", 0o755);
        std::os::unix::fs::symlink(&target, bin.join("tool")).unwrap();
        let d = dirs(&[&bin]);
        assert_eq!(find_here("tool", &d), Some(target.canonicalize().unwrap()));
        // The end of the link in a folder that others can write: another file could take its place.
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(find_here("tool", &d), None);
        // With the sticky bit they cannot remove or rename the file of another.
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(find_here("tool", &d), Some(target.canonicalize().unwrap()));
        std::os::unix::fs::symlink(base.join("nothing"), bin.join("broken")).unwrap();
        assert_eq!(find_here("broken", &d), None);
    }

    #[test]
    fn a_program_of_another_owner_is_not_taken() {
        let base = scratch("owner");
        program(&base, "tool", 0o755);
        let d = [base.to_str().unwrap()];
        let top = std::env::temp_dir().canonicalize().unwrap();
        assert!(find_in("tool", &d, uid(), Some(&top)).is_some());
        assert_eq!(find_in("tool", &d, uid().wrapping_add(1), Some(&top)), None);
    }

    #[test]
    fn a_folder_that_is_the_same_as_an_earlier_one_is_looked_in_once_and_names_are_plain() {
        let base = scratch("same");
        let usr = base.join("usr");
        std::fs::create_dir(&usr).unwrap();
        std::fs::set_permissions(&usr, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&usr, base.join("bin")).unwrap();
        program(&usr, "tool", 0o755);
        let d = dirs(&[&usr, &base.join("bin")]);
        assert_eq!(
            find_here("tool", &d),
            Some(usr.join("tool").canonicalize().unwrap())
        );
        for bad in ["", ".", "..", "a/tool", "../usr/tool", "to\nol"] {
            assert_eq!(find_here(bad, &d), None, "{bad:?}");
        }
    }

    #[test]
    fn the_folders_of_the_system_are_the_agreed_ones() {
        assert_eq!(
            SYSTEM_DIRS,
            [
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
                "/run/current-system/sw/bin"
            ]
        );
        // `sh` is a program of the system everywhere the tests run.
        let sh = find("sh").expect("sh");
        assert!(sh.is_absolute());
        assert!(command("sh").is_some());
        assert_eq!(
            not_found("bwrap"),
            "bwrap was not found among the system programs (/usr/bin, /bin, /usr/sbin, /sbin, /run/current-system/sw/bin, owned by root)"
        );
    }
}
