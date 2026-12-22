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

/// The folder where the package of Panpak installs the programs of Panpak that root owns (the sandbox helper, PANPAK-FORMAT.md §9.10). It is
/// looked in only for those programs ([`panpak_program`]), never by [`find`].
pub const PANPAK_PROGRAMS_DIR: &str = "/usr/libexec/panpak";

/// Where a program of Panpak that root installs stands, seen from this account ([`panpak_program`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Its path: it passes the checks of the programs of the system and is the same path after the links.
    Found(PathBuf),
    /// Its folder passes the checks and this account may not enter it (the ACL of the folder has no entry for it).
    Hidden,
    /// Anything else: no such file, a link, or a file or a folder on its way that does not pass the checks.
    Missing,
}

/// The program `name` of Panpak that root installs: only in [`PANPAK_PROGRAMS_DIR`], with the checks of [`find`], and never through a link
/// (an AppArmor profile attaches to it by its path). In a build for the tests that is given a folder of fake programs, only that folder.
pub fn panpak_program(name: &str) -> Place {
    #[cfg(feature = "test-fake-programs")]
    match fake_dir() {
        Some(Ok(d)) => {
            // SAFETY: geteuid has no preconditions.
            let me = unsafe { libc::geteuid() };
            return place_in(&d, name, me, Some(&d));
        }
        Some(Err(())) => return Place::Missing,
        None => {}
    }
    place_in(Path::new(PANPAK_PROGRAMS_DIR), name, 0, None)
}

/// [`panpak_program`] with the folder, the owner and the top of the check of the folders as parameters (the tests). The folder that holds the
/// program may not be writable by others at all, not even with the sticky bit: there another account could put a hard link to another file
/// of root under the name of the program while it is missing.
pub(crate) fn place_in(dir: &Path, name: &str, owner: u32, top: Option<&Path>) -> Place {
    if !plain(name) {
        return Place::Missing;
    }
    let own_dir = std::fs::metadata(dir).is_ok_and(|m| m.is_dir() && m.mode() & 0o022 == 0);
    if !own_dir {
        return Place::Missing;
    }
    let p = dir.join(name);
    match std::fs::symlink_metadata(&p) {
        Ok(m) if m.file_type().is_file() => match checked(&p, owner, top) {
            Some(real) if real == p => Place::Found(real),
            _ => Place::Missing,
        },
        Err(e)
            if e.kind() == std::io::ErrorKind::PermissionDenied
                && std::fs::canonicalize(dir).is_ok_and(|real| real == dir)
                && folders_ok(Some(dir), owner, top) =>
        {
            Place::Hidden
        }
        _ => Place::Missing,
    }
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
    folders_ok(real.parent(), owner, top).then_some(real)
}

/// Whether `dir` and every folder above it (up to `top`, not included) belong to `owner` or root and others cannot write them, or can only
/// with the sticky bit.
fn folders_ok(mut dir: Option<&Path>, owner: u32, top: Option<&Path>) -> bool {
    while let Some(d) = dir.filter(|d| top.is_none_or(|t| d.starts_with(t) && *d != t)) {
        let Ok(m) = std::fs::metadata(d) else {
            return false;
        };
        let others_write = m.mode() & 0o022 != 0;
        let sticky = m.mode() & 0o1000 != 0;
        if (m.uid() != owner && m.uid() != 0) || (others_write && !sticky) {
            return false;
        }
        dir = d.parent();
    }
    true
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
    fn a_program_of_panpak_is_taken_only_from_its_folder_with_the_checks_and_never_through_a_link()
    {
        assert_eq!(PANPAK_PROGRAMS_DIR, "/usr/libexec/panpak");
        let root_file = |p: &&Path| {
            std::fs::symlink_metadata(p)
                .is_ok_and(|m| m.file_type().is_file() && m.uid() == 0 && m.mode() & 0o022 == 0)
        };
        let split = |p: &Path| {
            (
                p.parent().unwrap().to_path_buf(),
                p.file_name().unwrap().to_str().unwrap().to_string(),
            )
        };
        // A file of root that is not a link, in folders of root.
        if let Some(f) = ["/usr/bin/bash", "/usr/bin/dash", "/usr/bin/env"]
            .into_iter()
            .map(Path::new)
            .find(root_file)
        {
            let (d, n) = split(f);
            assert_eq!(place_in(&d, &n, 0, None), Place::Found(f.to_path_buf()));
        }
        // A link of root in a folder of root: never taken, even when what it leads to would pass.
        if let Some(l) = ["/usr/bin/sh", "/bin/sh", "/usr/bin/python3"]
            .into_iter()
            .map(Path::new)
            .find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()))
        {
            let (d, n) = split(l);
            assert_eq!(place_in(&d, &n, 0, None), Place::Missing);
        }
        for bad in ["", ".", "..", "a/b"] {
            assert_eq!(
                place_in(Path::new("/usr/bin"), bad, 0, None),
                Place::Missing,
                "{bad:?}"
            );
        }
        assert_eq!(
            place_in(Path::new("/nonexistent"), "sandbox-helper", 0, None),
            Place::Missing
        );
        // A file of this user: missing for root's folder of programs, found when the owner is this user (the fake programs of the tests).
        if uid() != 0 {
            let base = scratch("own");
            let mine = program(&base, "sandbox-helper", 0o755)
                .canonicalize()
                .unwrap();
            assert_eq!(place_in(&base, "sandbox-helper", 0, None), Place::Missing);
            let real_base = base.canonicalize().unwrap();
            std::fs::set_permissions(&real_base, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                place_in(&real_base, "sandbox-helper", uid(), Some(&real_base)),
                Place::Found(mine)
            );
            // The folder of the program writable by others, even with the sticky bit: never.
            for mode in [0o1777, 0o1775, 0o775] {
                std::fs::set_permissions(&real_base, std::fs::Permissions::from_mode(mode))
                    .unwrap();
                assert_eq!(
                    place_in(&real_base, "sandbox-helper", uid(), Some(&real_base)),
                    Place::Missing,
                    "{mode:o}"
                );
            }
            let _ = std::fs::remove_dir_all(&base);
        }
        // A folder of root that this account cannot enter: hidden, not missing (`/root` on the usual systems; nothing to check elsewhere).
        let hidden = Path::new("/root/sandbox-helper");
        let closed = std::fs::symlink_metadata("/root")
            .is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
            && matches!(std::fs::symlink_metadata(hidden), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied);
        if closed {
            assert_eq!(
                place_in(Path::new("/root"), "sandbox-helper", 0, None),
                Place::Hidden
            );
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
        let helper = program(&fake, "sandbox-helper", 0o755)
            .canonicalize()
            .unwrap();
        let system_sh = find("sh").expect("sh");
        let system_helper = panpak_program("sandbox-helper");
        std::env::set_var("PANPAK_TEST_TOOLS_DIR", &fake);
        if READS_FAKE_PROGRAMS {
            assert_eq!(find("sh"), Some(sh.clone()));
            // A program of Panpak: the fake one, and never the one installed on this machine.
            assert_eq!(
                panpak_program("sandbox-helper"),
                Place::Found(helper.clone())
            );
            assert_eq!(panpak_program("other"), Place::Missing);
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
            assert_eq!(panpak_program("sandbox-helper"), Place::Missing);
        } else {
            // A release: the variable changes nothing.
            assert_eq!(find("sh"), Some(system_sh.clone()));
            assert!(find_only_fake_when_set("ls").is_some());
            assert_eq!(panpak_program("sandbox-helper"), system_helper);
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
