// SPDX-License-Identifier: MIT OR Apache-2.0
//! Panpak's sandbox helper (PANPAK-FORMAT.md §9.10, decision 0010): `/usr/libexec/panpak/sandbox-helper`, owned by root; only root and
//! the accounts with an entry in the ACL of the file and of its folder may run it. It is the only program to which the AppArmor profile
//! `panpak-sandbox-helper` attaches (`data/apparmor/`). The runtime runs it instead of `/usr/bin/bwrap` for the view of an app with
//! `inner_sandbox`, on a system where AppArmor restricts user namespaces.
//!
//! In this order, and with exit status 1 and one line on standard error when a step fails:
//! 1. it checks that it runs from its own path (the profile attaches by path; a copy elsewhere would run without it);
//! 2. it sets `no_new_privs` and installs the filter of `panpak_core::seccomp::build_sandbox_helper` (the new mount API returns `ENOSYS`, a
//!    call of another architecture `EPERM`), which stays on bubblewrap and on every process below it;
//! 3. it checks `/usr/bin/bwrap`, a path fixed here, as Panpak checks every program of the system that it runs
//!    (`panpak_core::hostprog`, THREAT-MODEL.md §2.7: after its links a regular executable file of root that only root can change, in folders
//!    that only root can change);
//! 4. it executes it, with its own arguments and environment.
//!
//! It takes no option and parses nothing: its arguments and environment go to bubblewrap as they are. Before `main` the Rust runtime opens
//! `/dev/null` for a standard descriptor that is closed (bubblewrap then gets it), and a failed write of the error line would end it with a
//! panic (exit status 101); in both cases bubblewrap is not run without the filter.
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// Where the sandbox helper is installed, and where the profile `panpak-sandbox-helper` attaches.
const SELF: &str = "/usr/libexec/panpak/sandbox-helper";
/// The only program it executes.
const BWRAP: &str = "/usr/bin/bwrap";

fn fail(what: &str, why: impl std::fmt::Display) -> ! {
    eprintln!("panpak sandbox-helper: {what}: {why}");
    std::process::exit(1)
}

fn main() {
    match std::fs::read_link("/proc/self/exe") {
        Ok(p) if p == Path::new(SELF) => {}
        Ok(p) => fail(
            "not at its place",
            format!(
                "it runs from {}, and only {SELF} has the AppArmor profile",
                p.display()
            ),
        ),
        Err(e) => fail("cannot read /proc/self/exe", e),
    }
    if let Err(e) = panpak_core::seccomp::install_sandbox_helper() {
        fail("cannot install the seccomp filter", e);
    }
    let Some(bwrap) = panpak_core::hostprog::at_fixed_path(Path::new(BWRAP)) else {
        fail(
            &format!("cannot run {BWRAP}"),
            "it is missing, or it is not a program that only root can change",
        )
    };
    let err = Command::new(bwrap)
        .arg0(BWRAP)
        .args(std::env::args_os().skip(1))
        .exec();
    fail(&format!("cannot run {BWRAP}"), err)
}
