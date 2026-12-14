// SPDX-License-Identifier: MIT OR Apache-2.0
//! Apps with their own sandbox (`permissions.inner_sandbox`, PANPAK-FORMAT.md §3.1.13 and §9.10): the profiles of the browsers.
//!
//! A profile is all that differs from one browser to another: its name, the shapes that the filter of the app lets through, and the
//! rights that Landlock adds. The mechanism (the filter builder in `seccomp`, the test child, the start in the view) is the same for every
//! profile, so a new value of `inner_sandbox` is a new entry of `PROFILES` and nothing else. The shapes are named here and nowhere else.
//!
//! The key is still refused by `validate_manifest` ("update panpak"): no package can start with a profile until the verification of the
//! processes (§9.10) is in the code.

/// The `CLONE_NEW*` bits that the shapes use (the low 32 bits of the flags, as the kernel reads them).
pub const CLONE_NEWUSER: u32 = libc::CLONE_NEWUSER as u32;
pub const CLONE_NEWPID: u32 = libc::CLONE_NEWPID as u32;
pub const CLONE_NEWNET: u32 = libc::CLONE_NEWNET as u32;

/// What one value of `inner_sandbox` opens, for that app only and only in the isolated view.
#[derive(Debug, PartialEq, Eq)]
pub struct Profile {
    /// The value of `permissions.inner_sandbox`.
    pub name: &'static str,
    /// The `CLONE_NEW*` bits of `clone` that pass, each set exactly. No bit at all passes for every app and is not listed.
    pub clone: &'static [u32],
    /// The same for `unshare`.
    pub unshare: &'static [u32],
    /// `chroot` passes.
    pub chroot: bool,
    /// Landlock: the right to write and truncate the files of `/proc` of the view (never to make files).
    pub proc_write: bool,
    /// The app makes network namespaces of its own, of which it is the administrator: the filter also refuses raw IPv4 and IPv6 sockets,
    /// `SOCK_PACKET`, and the administration options of netfilter.
    pub own_network: bool,
    /// The namespaces that the test child of the start makes inside its new user namespace (with `unshare`), before the app runs: the kinds that
    /// the sandbox of the app will make there. They need the capabilities that the child has in its user namespace, so a system that lets the
    /// user namespace be made but takes those capabilities away is found before the app starts.
    pub probe: u32,
}

/// `"chromium"`: the namespace sandbox and seccomp-bpf of Chromium, in browsers and Electron apps (§9.10, the table of the shapes).
pub const CHROMIUM: Profile = Profile {
    name: "chromium",
    clone: &[
        CLONE_NEWUSER,                               // the test before the sandbox
        CLONE_NEWUSER | CLONE_NEWPID | CLONE_NEWNET, // the browser, to start the zygote
        CLONE_NEWPID,                                // the zygote, one PID namespace for each child
    ],
    unshare: &[CLONE_NEWUSER], // the engaging of the sandbox
    chroot: true,              // the short-lived child that changes its root to an empty folder
    proc_write: true, // uid_map, gid_map, setgroups of the user namespaces; oom_score_adj of the children
    own_network: true,
    probe: CLONE_NEWPID | CLONE_NEWNET, // what the zygote is started with, inside its user namespace
};

/// Every profile that this panpak knows.
pub const PROFILES: &[&Profile] = &[&CHROMIUM];

/// The profile of a value of `inner_sandbox`, or None for a value that this panpak does not know.
pub fn profile(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().copied().find(|p| p.name == name)
}

/// The profile of an app (None: no `inner_sandbox`, or a value that is not known; the validation refuses both before a start).
pub fn of(man: &crate::Manifest) -> Option<&'static Profile> {
    man.permissions
        .as_ref()
        .and_then(|p| p.inner_sandbox.as_deref())
        .and_then(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_NAMESPACES: u32 = libc::CLONE_NEWNS as u32
        | libc::CLONE_NEWCGROUP as u32
        | libc::CLONE_NEWUTS as u32
        | libc::CLONE_NEWIPC as u32
        | CLONE_NEWUSER
        | CLONE_NEWPID
        | CLONE_NEWNET;

    #[test]
    fn the_profiles_have_distinct_names_and_shapes_of_namespace_bits_only() {
        for (i, p) in PROFILES.iter().enumerate() {
            assert_eq!(profile(p.name), Some(*p));
            assert!(
                PROFILES[..i].iter().all(|q| q.name != p.name),
                "{} twice",
                p.name
            );
            assert!(
                p.name.len() <= 32
                    && p.name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{}",
                p.name
            );
            for s in p.clone.iter().chain(p.unshare) {
                assert!(*s != 0, "{}: no bit at all is not a shape", p.name);
                assert_eq!(
                    s & !ALL_NAMESPACES,
                    0,
                    "{}: {s:#x} is not a set of namespace bits",
                    p.name
                );
                assert_eq!(
                    s & libc::CLONE_NEWNS as u32,
                    0,
                    "{}: no profile makes a mount namespace",
                    p.name
                );
            }
            // The test child makes its user namespace, then the probe: only kinds that the profile itself makes, and never a user namespace again.
            let made = p.clone.iter().chain(p.unshare).fold(0, |a, s| a | s);
            assert!(
                made & CLONE_NEWUSER != 0,
                "{}: every profile starts with a user namespace",
                p.name
            );
            assert_eq!(
                p.probe & !made,
                0,
                "{}: the probe makes a kind that the profile does not",
                p.name
            );
            assert_eq!(p.probe & CLONE_NEWUSER, 0, "{}", p.name);
            assert!(
                p.probe != 0,
                "{}: a probe of nothing tests only the user namespace",
                p.name
            );
        }
        assert_eq!(profile("firefox"), None);
        assert_eq!(profile(""), None);
    }
}
