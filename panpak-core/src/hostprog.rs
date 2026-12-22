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
    #[cfg(feature = "test-fake-programs")]
    match fake_dir() {
        Some(Ok(d)) => {
            if let Some(p) = fake(&d, name) {
                return Some(p);
            }
        }
        Some(Err(())) => return None,
        None => {}
    }
    find_in(name, &SYSTEM_DIRS, 0, None)
}

/// As `find`, but when a build for the tests is given a folder of fake programs, only that folder: a dialog or a notification that is not
/// there is not shown at all, never the real one.
pub fn find_only_fake_when_set(name: &str) -> Option<PathBuf> {
    #[cfg(feature = "test-fake-programs")]
    match fake_dir() {
        Some(Ok(d)) => return fake(&d, name),
        Some(Err(())) => return None,
        None => {}
    }
    find(name)
}

/// Whether this build reads the folder of fake programs (`PANPAK_TEST_TOOLS_DIR`): only a build for the tests, with the feature
/// `test-fake-programs`. `build.sh` and the reproducible build stop when a binary holds it (`scripts/check-no-fake-programs.sh`).
pub const READS_FAKE_PROGRAMS: bool = cfg!(feature = "test-fake-programs");

/// The folder of fake programs of the tests: None when it is not set, an error when it is set but is not a folder of the user who runs the
/// tests that only that user can change. Then no program is taken at all, not even the system's, so a test cannot reach a real one by mistake.
#[cfg(feature = "test-fake-programs")]
fn fake_dir() -> Option<Result<PathBuf, ()>> {
    let d = PathBuf::from(std::env::var_os("PANPAK_TEST_TOOLS_DIR")?);
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let ok =
        std::fs::metadata(&d).is_ok_and(|m| m.is_dir() && m.uid() == me && m.mode() & 0o022 == 0);
    if !ok {
        eprintln!(
            "PANPAK_TEST_TOOLS_DIR={} is not a folder of this user that only this user can change: no program is run",
            d.display()
        );
        return Some(Err(()));
    }
    Some(d.canonicalize().map_err(|_| ()))
}

/// The fake program `name` in `d`, with the checks of the system programs but the user of the tests as the owner.
#[cfg(feature = "test-fake-programs")]
fn fake(d: &Path, name: &str) -> Option<PathBuf> {
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    find_in(name, &[d.to_str()?], me, Some(d))
}

/// A file `name` in the folders of the system that is not taken because it, or a folder on its way, does not pass the checks (its real path):
/// a program that is there and is refused, not one that is missing.
pub fn refused(name: &str) -> Option<PathBuf> {
    if !plain(name) || find(name).is_some() {
        return None;
    }
    SYSTEM_DIRS
        .iter()
        .filter_map(|d| std::fs::canonicalize(Path::new(d).join(name)).ok())
        .find(|p| p.is_file())
}

/// The program of the system at the fixed path `p`, with the checks of [`find`] (its real path, after the links), never a fake program of the
/// tests: for a program that runs another one at a path that cannot change, as the sandbox helper runs `/usr/bin/bwrap` (its AppArmor profile
/// names that path).
pub fn at_fixed_path(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    checked(p, 0, None)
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
    fn a_program_at_a_fixed_path_has_the_checks_of_the_programs_of_the_system() {
        // A file of root in folders of root passes; the real path after the links is given.
        let sh = at_fixed_path(Path::new("/bin/sh")).expect("/bin/sh of the system");
        assert!(sh.is_absolute() && sh == std::fs::canonicalize("/bin/sh").unwrap());
        assert_eq!(at_fixed_path(Path::new("bin/sh")), None);
        assert_eq!(at_fixed_path(Path::new("/nonexistent/bwrap")), None);
        // A file of another owner than root is refused.
        if uid() != 0 {
            let base = scratch("fixed");
            let mine = program(&base, "bwrap", 0o755);
            assert_eq!(at_fixed_path(&mine), None);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    #[test]
    fn only_a_build_for_the_tests_reads_the_folder_of_fake_programs() {
        if !crate::testutil::alone() {
            return;
        }
        let base = scratch("fake");
        let fake = base.join("fake");
        std::fs::create_dir(&fake).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sh = program(&fake, "sh", 0o755).canonicalize().unwrap();
        let system_sh = find("sh").expect("sh");
        std::env::set_var("PANPAK_TEST_TOOLS_DIR", &fake);
        if READS_FAKE_PROGRAMS {
            assert_eq!(find("sh"), Some(sh.clone()));
            // A program that is not in the folder: the system's for `find`, none at all where a real dialog must never show.
            assert!(find("ls").is_some());
            assert_eq!(find_only_fake_when_set("ls"), None);
            // A fake program that others can change is not taken.
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o775)).unwrap();
            assert_eq!(find("sh"), Some(system_sh.clone()));
            std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
            // A folder that others can change: no program at all, not even the system's.
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o775)).unwrap();
            assert_eq!(find("sh"), None);
            assert_eq!(find_only_fake_when_set("ls"), None);
        } else {
            // A release: the variable changes nothing.
            assert_eq!(find("sh"), Some(system_sh.clone()));
            assert!(find_only_fake_when_set("ls").is_some());
        }
        std::env::remove_var("PANPAK_TEST_TOOLS_DIR");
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
