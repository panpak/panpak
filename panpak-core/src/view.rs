// SPDX-License-Identifier: MIT OR Apache-2.0
//! The isolated view: whether bubblewrap can build it on this machine, and which
//! sockets belong in it. The view is one of the layers of the sandbox; the stub builds
//! it (`panpak-stub`, module `view`) and `doctor` explains when it is missing.
//! Rules: PANPAK-FORMAT.md §9 and THREAT-MODEL.md §3.
use crate::Permissions;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// `bwrap` of the system (`hostprog`, THREAT-MODEL.md §2.7). Never `PATH`: the stub runs it outside the sandbox, so a program in a folder
/// the user's `PATH` lists must not be picked.
pub fn bwrap() -> Option<PathBuf> {
    crate::hostprog::find("bwrap")
}

/// A command for `bwrap` of the system, or the error that says it was not found.
pub fn bwrap_command() -> anyhow::Result<Command> {
    crate::hostprog::command("bwrap")
        .ok_or_else(|| anyhow::anyhow!(crate::hostprog::not_found("bwrap")))
}

/// Panpak's sandbox helper (PANPAK-FORMAT.md §9.10), installed by root: it runs `/usr/bin/bwrap` for the view of an app with its own sandbox
/// on a system where AppArmor takes the capabilities of a user namespace away. Its place, for the texts; it is found by
/// [`crate::hostprog::panpak_program`].
pub const SANDBOX_HELPER: &str = "/usr/libexec/panpak/sandbox-helper";

/// The name of the sandbox helper in [`crate::hostprog::PANPAK_PROGRAMS_DIR`].
const SANDBOX_HELPER_NAME: &str = "sandbox-helper";

/// The name of the same program as a release and a build have it, beside `panpak`: from there the dialog of the system permission installs it.
pub const SANDBOX_HELPER_FILE: &str = "panpak-sandbox-helper";

/// The sandbox helper that comes with the program `panpak`: the file [`SANDBOX_HELPER_FILE`] beside it (beside the program itself when `panpak` is a link). It is given open,
/// so that what was looked at is what is read. It must be a plain file, not a link and not empty, of root or of this account, and not writable by every account (a build has the group of its account): anything else
/// is no sandbox helper, since root installs it after one password.
pub fn helper_beside(panpak: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let path = panpak
        .canonicalize()
        .ok()?
        .with_file_name(SANDBOX_HELPER_FILE);
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let m = f.metadata().ok()?;
    // SAFETY: geteuid(2) cannot fail.
    let mine = m.uid() == 0 || m.uid() == unsafe { libc::geteuid() };
    (m.is_file() && m.len() > 0 && mine && m.mode() & 0o002 == 0).then_some(f)
}

/// The loaded profiles of AppArmor, one folder each (`<name>.<n>`, with the files `name` and `mode`), readable by every user.
pub const APPARMOR_PROFILES: &str = "/sys/kernel/security/apparmor/policy/profiles";

/// The three profiles of the sandbox helper (`data/apparmor/panpak-sandbox-helper`).
const HELPER_PROFILES: [&str; 3] = ["panpak-sandbox-helper", "panpak-bwrap", "panpak-inner"];

/// Whether the view of an app with its own sandbox can go through the sandbox helper, and if not, why (for the dialogs and `doctor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperState {
    /// The file is in place, its three profiles are loaded in enforce mode, and this account may run it.
    Usable,
    /// No such file, or not one that root alone can change (a link, a file or a folder that another account can write, not owned by root).
    Missing,
    /// The file is there, and its three profiles are not all loaded in enforce mode (or this system has no AppArmor).
    NotLoaded,
    /// The folder and the profiles are there, and this account may not run the file: the ACLs of the folder and of the file have no entry
    /// for it, so the file cannot even be reached (PANPAK-FORMAT.md §9.10). An entry counts at the next start.
    NotAllowed,
}

/// Whether AppArmor takes the capabilities of a user namespace away from programs without a profile
/// (`kernel.apparmor_restrict_unprivileged_userns` = 1): there an app with its own sandbox needs the sandbox helper.
pub fn userns_restricted() -> bool {
    read_number("/proc/sys/kernel/apparmor_restrict_unprivileged_userns") == Some(1)
}

/// The state of the sandbox helper of this system ([`HelperState`]).
pub fn helper_state() -> HelperState {
    helper().0
}

/// The state of the sandbox helper and, when it is usable, its path: one search, the one of the programs of the system
/// ([`crate::hostprog::panpak_program`]), for the stub and for `doctor`.
fn helper() -> (HelperState, Option<PathBuf>) {
    state_of(
        crate::hostprog::panpak_program(SANDBOX_HELPER_NAME),
        Path::new(APPARMOR_PROFILES),
    )
}

/// The state from the place of the file and the folder of the loaded profiles.
fn state_of(place: crate::hostprog::Place, profiles: &Path) -> (HelperState, Option<PathBuf>) {
    use crate::hostprog::Place;
    match place {
        Place::Missing => (HelperState::Missing, None),
        _ if !helper_profiles_loaded(profiles) => (HelperState::NotLoaded, None),
        Place::Hidden => (HelperState::NotAllowed, None),
        Place::Found(p) if !may_execute(&p) => (HelperState::NotAllowed, None),
        Place::Found(p) => (HelperState::Usable, Some(p)),
    }
}

/// [`helper_state`] for a file and a folder of profiles given (tests): the file is looked for in its own folder, with the checks of the
/// programs of the system.
#[cfg(test)]
fn helper_state_at(helper: &Path, profiles: &Path) -> HelperState {
    state_of(place_of(helper), profiles).0
}

#[cfg(test)]
fn place_of(helper: &Path) -> crate::hostprog::Place {
    match (helper.parent(), helper.file_name().and_then(|n| n.to_str())) {
        (Some(dir), Some(name)) => crate::hostprog::place_in(dir, name, 0, None),
        _ => crate::hostprog::Place::Missing,
    }
}

/// The command that builds the view of an app: the sandbox helper for an app with its own sandbox (`own`) when it is usable, otherwise `bwrap`
/// of the system, as for every other app. Without the sandbox helper such an app then fails its test child where AppArmor takes the
/// capabilities away, and the person is told why.
pub fn view_command(own: bool) -> anyhow::Result<Command> {
    if own {
        if let (HelperState::Usable, Some(p)) = helper() {
            return Ok(Command::new(p));
        }
    }
    bwrap_command()
}

#[cfg(test)]
fn helper_in_place(helper: &Path) -> bool {
    matches!(place_of(helper), crate::hostprog::Place::Found(_))
}

/// Who may run the sandbox helper, read from the ACLs of its folder and of the file (PANPAK-FORMAT.md §9.10), for `doctor`: the accounts and
/// the groups whose entry keeps the search or execute right after the mask on both, and whether every other account has it. root always may.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperAccess {
    /// Accounts with an entry of their own (`u:<account>:--x`).
    pub users: Vec<u32>,
    /// Groups with an entry, and the group that owns the folder when it has the right.
    pub groups: Vec<u32>,
    /// Every other account.
    pub others: bool,
}

/// [`HelperAccess`] of [`SANDBOX_HELPER`]; `None` when there is no folder.
pub fn helper_access() -> Option<HelperAccess> {
    helper_access_at(Path::new(SANDBOX_HELPER))
}

/// [`helper_access`] for a file given (tests). The folder counts, and the file too when this account can read its ACL (an account without
/// an entry on the folder cannot): an account must be let through by both. The line is exact for the form of PANPAK-FORMAT.md §9.10 (the
/// same entries on both, no right for the other accounts); outside it, it may name fewer accounts than may run the file, never more.
pub fn helper_access_at(helper: &Path) -> Option<HelperAccess> {
    let of = |p: &Path, dir: bool| {
        let m = fs::symlink_metadata(p).ok().filter(|m| {
            if dir {
                m.file_type().is_dir()
            } else {
                m.file_type().is_file()
            }
        })?;
        let acl = read_xattr(p, c"system.posix_acl_access");
        Some(access_from(m.mode(), m.gid(), acl.as_deref()))
    };
    let folder = of(helper.parent()?, true)?;
    Some(match of(helper, false) {
        Some(file) => HelperAccess {
            users: folder
                .users
                .into_iter()
                .filter(|u| file.users.contains(u))
                .collect(),
            groups: folder
                .groups
                .into_iter()
                .filter(|g| file.groups.contains(g))
                .collect(),
            others: folder.others && file.others,
        },
        None => folder,
    })
}

/// The value of an extended attribute of a file, at most 64 KiB; `None` when it has none or it cannot be read.
fn read_xattr(path: &Path, name: &std::ffi::CStr) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = vec![0u8; 65536];
    // SAFETY: NUL-terminated strings and a buffer of the length given, all alive to the end of the call.
    let n = unsafe {
        libc::getxattr(
            c.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let n = usize::try_from(n).ok()?;
    buf.truncate(n);
    Some(buf)
}

/// [`HelperAccess`] from the mode, the owning group and the value of `system.posix_acl_access` (the format of the kernel: a little-endian
/// version 2, then entries of tag, rights and id). Without an ACL, or with one that does not parse, the mode alone counts.
fn access_from(mode: u32, gid: u32, acl: Option<&[u8]>) -> HelperAccess {
    const SEARCH: u16 = 1;
    const USER: u16 = 0x02;
    const GROUP_OBJ: u16 = 0x04;
    const GROUP: u16 = 0x08;
    const MASK: u16 = 0x10;
    const OTHER: u16 = 0x20;
    let mut a = HelperAccess {
        others: mode & 0o001 != 0,
        ..HelperAccess::default()
    };
    let Some(acl) =
        acl.filter(|b| b.len() > 4 && b[..4] == 2u32.to_le_bytes() && (b.len() - 4) % 8 == 0)
    else {
        if mode & 0o010 != 0 {
            a.groups.push(gid);
        }
        return a;
    };
    let entries: Vec<(u16, u16, u32)> = acl[4..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|e| {
            (
                u16::from_le_bytes([e[0], e[1]]),
                u16::from_le_bytes([e[2], e[3]]),
                u32::from_le_bytes([e[4], e[5], e[6], e[7]]),
            )
        })
        .collect();
    let mask = entries.iter().find(|e| e.0 == MASK).map_or(0o7, |e| e.1);
    for (tag, rights, id) in entries {
        let search = rights & mask & SEARCH != 0;
        match tag {
            USER if search => a.users.push(id),
            GROUP_OBJ if search => a.groups.push(gid),
            GROUP if search => a.groups.push(id),
            OTHER => a.others = rights & SEARCH != 0,
            _ => {}
        }
    }
    a
}

/// Whether this process may execute the file (`access(X_OK)` with the real ids and the groups of the session).
fn may_execute(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a NUL-terminated path that lives to the end of the call.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// Whether the three profiles of the sandbox helper are all loaded in enforce mode, read from `profiles` (the folder of [`APPARMOR_PROFILES`]).
/// No AppArmor, a profile missing or in another mode: false.
pub fn helper_profiles_loaded(profiles: &Path) -> bool {
    let Ok(dir) = fs::read_dir(profiles) else {
        return false;
    };
    let mut found = [false; 3];
    for e in dir.flatten() {
        let folder = e.file_name();
        let folder = folder.to_string_lossy();
        for (i, want) in HELPER_PROFILES.iter().enumerate() {
            if folder
                .strip_prefix(want)
                .is_some_and(|rest| rest.starts_with('.'))
            {
                let read = |f: &str| fs::read_to_string(e.path().join(f)).unwrap_or_default();
                if read("name").trim() == *want && read("mode").trim() == "enforce" {
                    found[i] = true;
                }
            }
        }
    }
    found == [true; 3]
}

/// How long the quick test may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Why the view cannot be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewProblem {
    /// `bwrap` is not a program of the system (`hostprog`) or cannot be run.
    Missing,
    /// The kernel has no user namespaces for ordinary users.
    UserNamespacesOff,
    /// AppArmor stops ordinary programs from creating user namespaces.
    AppArmor,
    /// bubblewrap ran and failed for another reason (its first error line).
    Failed(String),
    /// A `bwrap` of the system that is not run: others can change it, or it or a folder on its way does not belong to root (why).
    Refused(String),
}

impl ViewProblem {
    /// One line: what is wrong.
    pub fn reason(&self) -> String {
        match self {
            ViewProblem::Missing => "bubblewrap (bwrap) is not installed as a system program, or cannot be run".to_string(),
            ViewProblem::UserNamespacesOff => "the kernel does not allow user namespaces for ordinary users".to_string(),
            ViewProblem::AppArmor => "AppArmor does not let bubblewrap create a user namespace (kernel.apparmor_restrict_unprivileged_userns=1)".to_string(),
            ViewProblem::Failed(e) => format!("bubblewrap failed its quick test: {e}"),
            ViewProblem::Refused(e) => format!("bubblewrap is not run: {e}"),
        }
    }

    /// How to fix it, in one sentence (a message id of `messages`, in English). For AppArmor, the sentence for a system that ships no profile:
    /// `remedy_lines` gives the commands where it does.
    pub fn remedy(&self) -> &'static str {
        use crate::messages as m;
        match self {
            ViewProblem::Missing => m::VIEW_REMEDY_MISSING,
            ViewProblem::UserNamespacesOff => m::VIEW_REMEDY_USERNS,
            ViewProblem::AppArmor => m::VIEW_APPARMOR_OTHER,
            ViewProblem::Failed(_) => m::VIEW_REMEDY_FAILED,
            ViewProblem::Refused(_) => m::VIEW_REMEDY_REFUSED,
        }
    }

    /// How to fix it, in the language of the environment, for the system at `root` (`/`; a parameter for the tests): the lines to print and the
    /// detail of `--details`. For AppArmor, the commands that turn on the bubblewrap profile of the system (`apparmor_steps`), else the sentence
    /// that asks the distribution for one.
    pub fn remedy_lines(&self, root: &Path) -> (Vec<String>, Option<String>) {
        self.remedy_lines_in(crate::i18n::current(), root)
    }

    /// `remedy_lines` in the language of `cat` (`None`: English).
    pub fn remedy_lines_in(
        &self,
        cat: Option<&crate::i18n::Catalog>,
        root: &Path,
    ) -> (Vec<String>, Option<String>) {
        use crate::i18n::fill;
        use crate::messages as m;
        let tr = |id| crate::i18n::tr_in(cat, id);
        if *self == ViewProblem::AppArmor {
            if apparmor_profile_off(root) {
                return (vec![tr(m::VIEW_APPARMOR_OFF).into_owned()], None);
            }
            return match apparmor_steps(root) {
                Some(cmds) => {
                    let mut lines = vec![tr(m::VIEW_APPARMOR_STEPS).into_owned()];
                    lines.extend(cmds.into_iter().map(|c| format!("  {c}")));
                    (lines, Some(tr(m::VIEW_APPARMOR_DETAILS).into_owned()))
                }
                None => (vec![tr(m::VIEW_APPARMOR_OTHER).into_owned()], None),
            };
        }
        let remedy = tr(self.remedy()).into_owned();
        (
            vec![fill(&tr(m::VIEW_TO_GET_IT), &[("remedy", remedy)])],
            None,
        )
    }
}

/// The AppArmor profile for bubblewrap that the package `apparmor-profiles` installs, not turned on (Ubuntu 24.04, measured 2026-12-04;
/// Ubuntu 26.04 ships it turned on, in the package `apparmor`).
pub const APPARMOR_EXTRA_PROFILE: &str = "/usr/share/apparmor/extra-profiles/bwrap-userns-restrict";
/// Where the profile is turned on: copied there and loaded.
pub const APPARMOR_ACTIVE_PROFILE: &str = "/etc/apparmor.d/bwrap-userns-restrict";

/// Where AppArmor keeps the profiles that the administrator turned off (`aa-disable` puts a link there; the profile is not loaded at boot).
pub const APPARMOR_DISABLED_PROFILE: &str = "/etc/apparmor.d/disable/bwrap-userns-restrict";

/// Whether the bubblewrap profile of the system at `root` is known to be turned off: it is in `/etc/apparmor.d/` and also in
/// `/etc/apparmor.d/disable/`. Only this case is certain; a profile that is there but not loaded for another reason gets the sentence for
/// another system.
pub fn apparmor_profile_off(root: &Path) -> bool {
    let rel = |p: &str| root.join(p.trim_start_matches('/'));
    fs::symlink_metadata(rel(APPARMOR_ACTIVE_PROFILE)).is_ok()
        && fs::symlink_metadata(rel(APPARMOR_DISABLED_PROFILE)).is_ok()
}

/// The commands that turn on the bubblewrap profile of the system at `root`, as administrator, when AppArmor stops bubblewrap: the profile is
/// copied into `/etc/apparmor.d/` (where it stays after a restart) and loaded. With the profile on disk, two commands; without it, and with
/// `apt`, first the package that ships it. `None` otherwise: the system has no known profile to turn on, or `/etc/apparmor.d/` already has
/// one with that name (Ubuntu 26.04 ships it there; copying over it would replace a file of the system, and one turned off by the administrator
/// would be turned on again). Decided from the files, never from the name of the system (Linux Mint 22 ships the same package as Ubuntu 24.04).
pub fn apparmor_steps(root: &Path) -> Option<Vec<String>> {
    let rel = |p: &str| root.join(p.trim_start_matches('/'));
    if fs::symlink_metadata(rel(APPARMOR_ACTIVE_PROFILE)).is_ok() {
        return None;
    }
    let mut cmds = Vec::new();
    if !rel(APPARMOR_EXTRA_PROFILE).is_file() {
        if !rel("/usr/bin/apt").is_file() {
            return None;
        }
        cmds.push("sudo apt install apparmor-profiles".to_string());
    }
    cmds.push(format!(
        "sudo install -m 0644 {APPARMOR_EXTRA_PROFILE} /etc/apparmor.d/"
    ));
    cmds.push(format!("sudo apparmor_parser -r {APPARMOR_ACTIVE_PROFILE}"));
    Some(cmds)
}

/// Result of the quick test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewStatus {
    Usable,
    Unusable(ViewProblem),
}

impl ViewStatus {
    pub fn usable(&self) -> bool {
        matches!(self, ViewStatus::Usable)
    }
}

/// Classify a failed quick test. The arguments are what the host says about user
/// namespaces; they are parameters so that the test needs no particular host.
fn classify(
    stderr: &str,
    max_userns: Option<u64>,
    unpriv_clone: Option<bool>,
    apparmor_restrict: bool,
) -> ViewProblem {
    let first = stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no error message")
        .trim()
        .to_string();
    let namespace_error = [
        "uid map",
        "gid map",
        "namespace",
        "Operation not permitted",
        "Permission denied",
    ]
    .iter()
    .any(|m| stderr.contains(m));
    if max_userns == Some(0) || unpriv_clone == Some(false) {
        ViewProblem::UserNamespacesOff
    } else if namespace_error && apparmor_restrict {
        ViewProblem::AppArmor
    } else {
        ViewProblem::Failed(first)
    }
}

fn read_number(path: &str) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Run `bwrap` once with the options the real start needs and see whether it works.
fn probe(bwrap: &Path) -> ViewStatus {
    let Some(truebin) = ["/usr/bin/true", "/bin/true"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
    else {
        return ViewStatus::Unusable(ViewProblem::Failed("no /usr/bin/true to run".to_string()));
    };
    let child = Command::new(bwrap)
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
        ])
        .args(["--tmpfs", "/tmp", "--tmpfs", "/run", "--", truebin])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return ViewStatus::Unusable(ViewProblem::Missing);
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < PROBE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(2))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return ViewStatus::Unusable(ViewProblem::Failed(
                    "the quick test did not finish".to_string(),
                ));
            }
        }
    };
    if status.success() {
        return ViewStatus::Usable;
    }
    let mut text = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read as _;
        let mut buf = vec![0u8; 4096];
        if let Ok(n) = e.read(&mut buf) {
            text = String::from_utf8_lossy(&buf[..n]).into_owned();
        }
    }
    let restrict = read_number("/proc/sys/kernel/apparmor_restrict_unprivileged_userns") == Some(1);
    let clone = read_number("/proc/sys/kernel/unprivileged_userns_clone").map(|v| v != 0);
    ViewStatus::Unusable(classify(
        &text,
        read_number("/proc/sys/user/max_user_namespaces"),
        clone,
        restrict,
    ))
}

/// The files of the host that decide the result of the quick test, relative to `/`. A change in any of them
/// makes the next start run the test again. Each is one small read; a missing file counts as "-".
const SIGNALS: &[&str] = &[
    // The kernel and the boot: a new kernel (or a reboot with other settings) gets a new test.
    "proc/sys/kernel/osrelease",
    "proc/sys/kernel/random/boot_id",
    // User namespaces, which bubblewrap needs.
    "proc/sys/user/max_user_namespaces",
    "proc/sys/user/max_mnt_namespaces",
    "proc/sys/user/max_pid_namespaces",
    "proc/sys/kernel/unprivileged_userns_clone",
    // The AppArmor rules on user namespaces (Ubuntu 23.10 and later).
    "proc/sys/kernel/apparmor_restrict_unprivileged_userns",
    "proc/sys/kernel/apparmor_restrict_unprivileged_unconfined",
    // The revision of the AppArmor policy in the kernel: it grows whenever a profile is loaded, replaced or
    // removed, whatever the file it came from. Only what is loaded acts on bubblewrap.
    "sys/kernel/security/apparmor/revision",
    // The security label of the process that runs the test: bubblewrap starts with it. A profile can give user
    // namespaces to one program (a stub at a system path) and not to another (the copy in the store), and both
    // use the same cache. The second file is the AppArmor label when several security modules are stacked.
    "proc/self/attr/current",
    "proc/self/attr/apparmor/current",
];

/// The folder of the AppArmor profiles: its inode and times change when a profile file is added, removed or renamed.
const APPARMOR_DIR: &str = "etc/apparmor.d";

/// One signal for the cache line: the first bytes of the file, spaces made visible, or "-" when it cannot be read.
/// One `read` only, without blocking: the `revision` file of AppArmor waits for the next change of the policy
/// when it is read a second time.
fn signal(path: &Path) -> String {
    use std::{io::Read as _, os::unix::fs::OpenOptionsExt};
    let Ok(mut f) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
    else {
        return "-".to_string();
    };
    let mut buf = [0u8; 128];
    match f.read(&mut buf) {
        Ok(n) if n > 0 => String::from_utf8_lossy(&buf[..n])
            .trim()
            .chars()
            .map(|c| {
                if c.is_whitespace() || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect(),
        _ => "-".to_string(),
    }
}

/// What identifies the test result: the program (path, inode, times, size: a new version of bubblewrap is a new
/// file), the kernel, the settings of user namespaces and of AppArmor, the AppArmor profiles (the revision of
/// the loaded policy and the folder of the profile files) and the security label of this process. `root` is `/`,
/// or a folder in the tests.
fn cache_line(bwrap: &Path, root: &Path) -> Option<String> {
    let m = fs::metadata(bwrap).ok()?;
    let mut line = format!(
        "3 {} {} {}.{} {}.{} {}",
        bwrap.display(),
        m.ino(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
        m.len()
    );
    for s in SIGNALS {
        line.push(' ');
        line.push_str(&signal(&root.join(s)));
    }
    match fs::metadata(root.join(APPARMOR_DIR)) {
        Ok(d) => line.push_str(&format!(
            " {} {}.{} {}.{}",
            d.ino(),
            d.mtime(),
            d.mtime_nsec(),
            d.ctime(),
            d.ctime_nsec()
        )),
        Err(_) => line.push_str(" -"),
    }
    Some(line)
}

/// The quick test for `bwrap`, with its result kept in `cache_dir` (a private folder such as
/// `$XDG_RUNTIME_DIR/panpak`). Only a success is kept: a failure is tested again at every start,
/// so a fix (installing a package, loading a profile) takes effect at once. The success is kept only
/// while the program, the kernel and the settings of the host that decide it stay the same (`cache_line`):
/// a new AppArmor profile, a changed rule on user namespaces or a new bubblewrap make the next start test
/// again. A wrong cache entry cannot weaken anything: bubblewrap would fail to start the app, which is an
/// error, not a fallback.
pub fn view_status_at(bwrap: &Path, cache_dir: Option<&Path>) -> ViewStatus {
    view_status_in(bwrap, cache_dir, Path::new("/"), true)
}

/// `view_status_at` with the root the signals are read from, and whether a kept success may answer.
fn view_status_in(
    bwrap: &Path,
    cache_dir: Option<&Path>,
    root: &Path,
    use_cache: bool,
) -> ViewStatus {
    let meta = match fs::metadata(bwrap) {
        Ok(m) if m.is_file() && m.mode() & 0o111 != 0 => m,
        _ => return ViewStatus::Unusable(ViewProblem::Missing),
    };
    // bubblewrap must not be writable by others: it runs outside the sandbox.
    if meta.mode() & 0o022 != 0 {
        return ViewStatus::Unusable(ViewProblem::Refused(refused_text(bwrap)));
    }
    let line = cache_line(bwrap, root);
    let file = cache_dir.map(|d| d.join("view-probe"));
    if let (true, Some(f), Some(l)) = (use_cache, &file, &line) {
        if fs::read_to_string(f).is_ok_and(|c| c.trim() == l) {
            return ViewStatus::Usable;
        }
    }
    let status = probe(bwrap);
    if !status.usable() {
        // A failure is not kept, and a success kept before it no longer answers.
        if let Some(f) = &file {
            let _ = fs::remove_file(f);
        }
    }
    if let (ViewStatus::Usable, Some(f), Some(l), Some(d)) = (&status, &file, &line, cache_dir) {
        // The cache only saves the next probe: if it cannot be written, the probe runs again.
        let _ = fs::DirBuilder::new().recursive(true).mode(0o700).create(d);
        let tmp = d.join(format!(".view-probe.{}", std::process::id()));
        if fs::write(&tmp, format!("{l}\n")).is_ok() && fs::rename(&tmp, f).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    status
}

/// Where the cache lives: `$XDG_RUNTIME_DIR/panpak` (a private folder of the user).
fn runtime_cache_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?);
    d.is_absolute().then(|| d.join("panpak"))
}

/// Whether the view can be built here: the quick test of `bwrap` of the system.
pub fn view_status() -> ViewStatus {
    match bwrap() {
        Some(b) => view_status_at(&b, runtime_cache_dir().as_deref()),
        None => no_bwrap(),
    }
}

/// No `bwrap` passed the checks of `hostprog`: missing, or there and refused (then installing it again would not help).
fn no_bwrap() -> ViewStatus {
    match crate::hostprog::refused("bwrap") {
        Some(p) => ViewStatus::Unusable(ViewProblem::Refused(refused_text(&p))),
        None => ViewStatus::Unusable(ViewProblem::Missing),
    }
}

/// Why a `bwrap` of the system is not run: others can change it, or it (or a folder on its way) does not belong to root.
fn refused_text(p: &Path) -> String {
    if fs::metadata(p).is_ok_and(|m| m.mode() & 0o022 != 0) {
        format!("{} is writable by others", p.display())
    } else {
        format!(
            "{} or a folder on its way is not owned by root, or others can modify it",
            p.display()
        )
    }
}

/// The quick test run now, whatever is kept (for `doctor`, which must say the state of this moment). A success
/// is kept for the next starts; a failure removes the kept success.
pub fn view_status_fresh() -> ViewStatus {
    match bwrap() {
        Some(b) => view_status_in(&b, runtime_cache_dir().as_deref(), Path::new("/"), false),
        None => no_bwrap(),
    }
}

/// `bwrap --version` (for `doctor`), if it runs.
pub fn bwrap_version() -> Option<String> {
    let out = bwrap_command()
        .ok()?
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the manifest asks for any network: `network = true`, or a TCP port to connect to or to bind.
/// Without it the isolated view has no network but the loopback interface.
pub fn network_requested(perms: Option<&Permissions>) -> bool {
    perms.is_some_and(|p| {
        p.network == Some(true)
            || p.network_allow_tcp.as_ref().is_some_and(|v| !v.is_empty())
            || p.network_bind_tcp.as_ref().is_some_and(|v| !v.is_empty())
    })
}

/// Path sockets every app may reach without listing them: the Wayland compositor, the
/// PulseAudio socket when `audio = true`, the journal (logs) and, when the manifest asks for network, the
/// resolver of systemd.
/// Only the ones that exist matter; the caller filters. The same list feeds the view
/// (what is mounted into it) and Landlock V9 (`ResolveUnix` rules).
pub fn implied_sockets(
    perms: Option<&Permissions>,
    runtime_dir: Option<&Path>,
    wayland_display: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(rt) = runtime_dir {
        if let Some(w) = wayland_display.filter(|w| !w.is_empty()) {
            let p = Path::new(w);
            out.push(if p.is_absolute() {
                p.to_path_buf()
            } else {
                rt.join(p)
            });
        }
        // Only the socket of the PulseAudio protocol: it carries sound and nothing else. The native socket of PipeWire also shows the
        // cameras and the other video streams of the session (THREAT-MODEL.md, KL-30), so it is given only when `sockets_allow` names it.
        if perms.is_some_and(|p| p.audio == Some(true)) {
            out.push(rt.join(PULSE_SOCKET));
        }
    }
    out.push(PathBuf::from("/run/systemd/journal/socket"));
    out.push(PathBuf::from("/run/systemd/journal/dev-log"));
    // The resolver does the lookups for the app: an app with no network must not have it, or it could
    // send names to a server of its choice through the resolver.
    if network_requested(perms) {
        out.push(PathBuf::from("/run/systemd/resolve/io.systemd.Resolve"));
    }
    out
}

/// The socket of the PulseAudio protocol under the runtime folder of the user (served by pipewire-pulse or by PulseAudio).
pub const PULSE_SOCKET: &str = "pulse/native";

/// The value of `PULSE_SERVER` in the view: the socket of the PulseAudio protocol, when the app has `audio` and the socket is among
/// `sockets`, the ones the runtime found at the start (so it is not looked up again). A client configuration of the user that names another
/// server (a TCP address, another path) would send the app past what the view holds.
pub fn pulse_server(
    perms: Option<&Permissions>,
    runtime_dir: Option<&Path>,
    sockets: &[PathBuf],
) -> Option<String> {
    let sock = runtime_dir?.join(PULSE_SOCKET);
    (perms.is_some_and(|p| p.audio == Some(true)) && sockets.contains(&sock))
        .then(|| format!("unix:{}", sock.display()))
}

/// The folder of the sockets that `gvfsd` makes for each mount, in the runtime folder of the user. An app with the `gvfs` permission may use what is in it.
pub const GVFSD_DIR: &str = "gvfsd";

/// The folder of the sockets of `gvfsd`, ready for an app with the permission `gvfs`: made (mode 0700, ours) when it is not there, left alone when it is a folder of ours. The daemon starts on
/// request and makes the folder itself, but an app that is the first to use GVfs in the session would find none to open, and the mounts with sockets of their own (`sftp://`, `smb://`) would fail,
/// so the folder is made before the app starts, as Flatpak does for `xdg-run/gvfsd`. `gvfsd` accepts a folder that is there (it calls `g_mkdir (socket_dir, 0700)` and does not look at the result).
/// `None` when there is no runtime folder, or the place is not a folder of ours (a link, a file, a folder of another user): nothing is opened then.
pub fn prepare_gvfsd_dir(runtime_dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let dir = runtime_dir.join(GVFSD_DIR);
    // SAFETY: geteuid cannot fail.
    let me = unsafe { libc::geteuid() };
    let mine = |m: &fs::Metadata| m.file_type().is_dir() && m.uid() == me;
    match fs::symlink_metadata(&dir) {
        Ok(m) => mine(&m).then_some(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
            fs::symlink_metadata(&dir).ok().filter(mine).map(|_| dir)
        }
        Err(_) => None,
    }
}

/// The FUSE tree of GVfs (`gvfsd-fuse`): the mounts of the session as paths of files (`$XDG_RUNTIME_DIR/gvfs/sftp:host=...`). It is made by `gvfsd-fuse`, never by us.
pub const GVFS_FUSE_DIR: &str = "gvfs";

/// Undo the octal escapes of `/proc/self/mountinfo` (`\040` is a space, `\134` a backslash).
fn unescape_mountinfo(field: &str) -> String {
    let b = field.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 4 <= b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') as u32 * 64
                + (b[i + 2] - b'0') as u32 * 8
                + (b[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Is `dir` the mount point of a FUSE file system that the user `uid` mounted, according to the text of `/proc/self/mountinfo`? The last line for the path is the
/// one that counts (a later mount covers an earlier one). It never touches the folder: a stat of the root of a stuck FUSE mount waits for its daemon, and the wait cannot be
/// ended (measured, docs/COMPATIBILITY.md, "Network locations with the permission gvfs"). A link is not a mount point, so it never matches.
pub fn is_fuse_mount_of(mountinfo: &str, dir: &Path, uid: u32) -> bool {
    let mut found = false;
    for line in mountinfo.lines() {
        let Some((head, tail)) = line.split_once(" - ") else {
            continue;
        };
        let mut h = head.split(' ');
        let Some(point) = h.nth(4) else { continue };
        if Path::new(&unescape_mountinfo(point)) != dir {
            continue;
        }
        let mut t = tail.split(' ');
        let fstype = t.next().unwrap_or("");
        let super_opts = t.nth(1).unwrap_or("");
        found = fstype.starts_with("fuse")
            && super_opts.split(',').any(|o| {
                o.strip_prefix("user_id=")
                    .and_then(|v| v.parse::<u32>().ok())
                    == Some(uid)
            });
    }
    found
}

/// The FUSE file system that the user `uid` mounted at `dir`, from the text of `/proc/self/mountinfo`: its type (`fuse.gvfsd-fuse`,
/// `fuse.portal`) and its device. The last line for the path counts, as in `is_fuse_mount_of`; the folder is never touched.
pub(crate) fn fuse_mount(mountinfo: &str, dir: &Path, uid: u32) -> Option<(String, u64)> {
    let mut found = None;
    for line in mountinfo.lines() {
        let Some((head, tail)) = line.split_once(" - ") else {
            continue;
        };
        let h: Vec<&str> = head.split(' ').collect();
        let (Some(dev), Some(point)) = (h.get(2), h.get(4)) else {
            continue;
        };
        if Path::new(&unescape_mountinfo(point)) != dir {
            continue;
        }
        let mut t = tail.split(' ');
        let fstype = t.next().unwrap_or("");
        let super_opts = t.nth(1).unwrap_or("");
        let mine = fstype.starts_with("fuse")
            && super_opts.split(',').any(|o| {
                o.strip_prefix("user_id=")
                    .and_then(|v| v.parse::<u32>().ok())
                    == Some(uid)
            });
        let dev = dev
            .split_once(':')
            .and_then(|(a, b)| Some(libc::makedev(a.parse().ok()?, b.parse().ok()?)));
        found = match (mine, dev) {
            (true, Some(d)) => Some((fstype.to_string(), d)),
            _ => None,
        };
    }
    found
}

/// What the FUSE tree of GVfs is, for an app with the permission `gvfs`.
#[derive(Debug, PartialEq, Eq)]
pub enum GvfsFuse {
    /// A mount of FUSE of the user, and it answers: ready to be put in the view (the canonical path).
    Ready(PathBuf),
    /// Not a mount point of FUSE of the user (absent, a plain folder, a link, a file, a mount of another user): nothing is opened, and nothing is made.
    NotMounted,
    /// A mount that does not answer: its daemon is stuck, or is dead and the mount was left behind (the error is "Transport endpoint is not connected"). Bubblewrap would wait for it, or refuse
    /// the bind and the app would not start at all; so the tree is left out and the app starts without it.
    NotAnswering,
}

/// Does `stat` of `dir` answer within `wait`? The `stat` is made by a child process (`fork`, then only `stat` and `_exit`): the stat of the root of a stuck FUSE mount waits for its
/// daemon and cannot be ended, so nothing of ours may wait for it. A child that does not answer is left behind (it ends when the daemon answers or goes away).
fn answers(dir: &Path, wait: std::time::Duration) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // The child that is left behind must hold nothing of ours: not the pipes of whoever waits for our output (it would never see the end of the file), not a lock of the app
    // (a lock held by a stuck child would never be let go). So its descriptors are the null device and nothing else.
    // SAFETY: opens a file, the descriptor is closed below in the parent.
    let null = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    // SAFETY: after `fork` the child calls only `dup2`, `close_range`, `stat` and `_exit`, which are safe in a child of a process with threads; the C string was made before.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        // SAFETY: `null` is ours (or -1, which `close` refuses).
        unsafe { libc::close(null) };
        return false;
    }
    if pid == 0 {
        // SAFETY: as above; `stat` writes in a buffer that is on the stack of the child.
        unsafe {
            if null >= 0 {
                libc::dup2(null, 0);
                libc::dup2(null, 1);
                libc::dup2(null, 2);
            }
            // If the descriptors cannot be closed the child ends at once: the parent then reads "does not answer" (fail closed), and nothing of ours is held by a child that stays behind.
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0 {
                libc::_exit(2);
            }
            let mut st: libc::stat = std::mem::zeroed();
            libc::_exit(if libc::stat(c.as_ptr(), &mut st) == 0 {
                0
            } else {
                1
            });
        }
    }
    // SAFETY: `null` is ours (or -1).
    unsafe { libc::close(null) };
    let end = std::time::Instant::now() + wait;
    loop {
        let mut status = 0;
        // SAFETY: `pid` is our child; `status` is a valid place.
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r == pid {
            return libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
        }
        if r < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if r < 0 || std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The FUSE tree of GVfs for an app with the permission `gvfs`: opened only when it is there, is a mount point of FUSE, is the user's (see `is_fuse_mount_of`) and answers.
/// It is never made (`gvfsd-fuse` makes it); a link, a file, a folder of another user or a folder where nothing is mounted is `NotMounted`; a mount that does not answer is
/// `NotAnswering`. An app that starts before the mount does not get it until its next start. The path is the canonical one of the runtime folder, so that nothing has to resolve it again.
pub fn gvfs_fuse_state(runtime_dir: &Path) -> GvfsFuse {
    let Some(dir) = fs::canonicalize(runtime_dir)
        .ok()
        .map(|d| d.join(GVFS_FUSE_DIR))
    else {
        return GvfsFuse::NotMounted;
    };
    // SAFETY: geteuid cannot fail.
    let me = unsafe { libc::geteuid() };
    let Ok(info) = fs::read_to_string("/proc/self/mountinfo") else {
        return GvfsFuse::NotMounted;
    };
    if !is_fuse_mount_of(&info, &dir, me) {
        return GvfsFuse::NotMounted;
    }
    if answers(&dir, std::time::Duration::from_millis(500)) {
        GvfsFuse::Ready(dir)
    } else {
        GvfsFuse::NotAnswering
    }
}

/// Is GVfs on this system? The daemon is started by the session bus when something asks for `org.gtk.vfs.Daemon`, so the service file or the program is what tells.
pub fn gvfs_installed() -> bool {
    gvfs_installed_at(&[
        "/usr/share/dbus-1/services/org.gtk.vfs.Daemon.service",
        "/usr/libexec/gvfsd",
        "/usr/lib/gvfs/gvfsd",
        "/usr/lib/gvfsd",
        "/usr/lib/x86_64-linux-gnu/gvfs/gvfsd",
    ])
}

pub fn gvfs_installed_at(paths: &[&str]) -> bool {
    paths.iter().any(|p| Path::new(p).exists())
}

/// Does the view tell GIO to use the local file system only (`GIO_USE_VFS=local`, PANPAK-FORMAT.md §3.1.5)? Yes when the app cannot reach GVfs: no permission
/// `gvfs` and no session bus of its own in `sockets_allow` (that bus is not filtered). Without the variable the GVfs module of GIO opens the session bus in every
/// process of the app for a conversation that the proxy refuses (docs/COMPATIBILITY.md). The manifest's `[launch]` `env` can set the name itself (the `[env]`
/// table has a fixed list that does not hold it); the stub sets it before.
pub fn gio_local_vfs(perms: Option<&crate::Permissions>) -> bool {
    !perms.is_some_and(|p| p.gvfs == Some(true)) && !crate::allows_session_bus(perms)
}

/// The folder in `/run` that holds the target of `/etc/resolv.conf`, if the file is a link
/// into `/run` (systemd-resolved, NetworkManager). The view mounts it read-only so that
/// name resolution works.
pub fn resolv_conf_run_dir() -> Option<PathBuf> {
    let target = fs::canonicalize("/etc/resolv.conf").ok()?;
    let dir = target.parent()?;
    (dir.starts_with("/run") && dir != Path::new("/run")).then(|| dir.to_path_buf())
}

/// Host folders the sandbox opens read-only, one Landlock rule each.
pub const SYSTEM_RULE_PATHS: [&str; 7] =
    ["/usr", "/lib", "/lib64", "/etc", "/proc", "/sys", "/run"];

/// True if the path itself is a socket, without following a link at its end (`lstat`). An entry of `sockets_allow` counts only then: a folder
/// would open every socket under it, and a link could point anywhere, while the person was shown one local service.
pub fn is_socket_path(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

/// `open_o_path` for a socket of `sockets_allow`: a link at the end is not followed, and what is opened must be a socket (else
/// `InvalidInput`), so that the Landlock rule covers that socket and nothing else.
pub fn open_socket_o_path(path: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::ErrorKind::InvalidInput)?;
    // SAFETY: valid C string; the descriptor, if any, is owned by the OwnedFd.
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a new descriptor that nothing else owns.
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    // SAFETY: an all-zero stat is a valid value for fstat to fill.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open and st is a valid out pointer.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if st.st_mode & libc::S_IFMT != libc::S_IFSOCK {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a socket",
        ));
    }
    Ok(fd)
}

/// Open `path` with `O_PATH` for a Landlock rule. `landlock::PathFd` cannot be used on the musl build:
/// the standard library drops `O_PATH` from the custom flags there (musl's `O_ACCMODE` contains it), so the
/// file is opened for reading, which fails on a socket (ENXIO) and may block on a fifo.
pub fn open_o_path(path: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::ErrorKind::InvalidInput)?;
    // SAFETY: valid C string; the descriptor, if any, is owned by the OwnedFd.
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a new descriptor that nothing else owns.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// The paths among `paths` that exist but cannot be opened for a rule, with the reason. A path that is not
/// there is not listed: the sandbox has nothing to allow, and access stays denied.
pub fn unopenable_rule_paths<'a>(
    paths: impl IntoIterator<Item = &'a Path>,
) -> Vec<(PathBuf, std::io::Error)> {
    paths
        .into_iter()
        .filter_map(|p| match open_o_path(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some((p.to_path_buf(), e)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_profiles_of_the_sandbox_helper_count_only_all_three_in_enforce_mode() {
        let t = std::env::temp_dir().join(format!("panpak-aaprofiles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let add = |folder: &str, name: &str, mode: &str| {
            let d = t.join(folder);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("name"), format!("{name}\n")).unwrap();
            fs::write(d.join("mode"), format!("{mode}\n")).unwrap();
        };
        assert!(!super::helper_profiles_loaded(&t.join("missing")));
        add("bwrap.9", "bwrap", "enforce");
        add("panpak-bwrap.31", "panpak-bwrap", "enforce");
        assert!(!super::helper_profiles_loaded(&t));
        add("panpak-inner.32", "panpak-inner", "complain");
        assert!(!super::helper_profiles_loaded(&t));
        add("panpak-inner.32", "panpak-inner", "enforce");
        assert!(!super::helper_profiles_loaded(&t));
        // A folder whose name only begins with the name of a profile is not that profile.
        add(
            "panpak-sandbox-helperX.30",
            "panpak-sandbox-helperX",
            "enforce",
        );
        assert!(!super::helper_profiles_loaded(&t));
        add(
            "panpak-sandbox-helper.30",
            "panpak-sandbox-helper",
            "enforce",
        );
        assert!(super::helper_profiles_loaded(&t));
        add("panpak-bwrap.31", "panpak-bwrap", "unconfined");
        assert!(!super::helper_profiles_loaded(&t));
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn the_acl_of_the_folder_says_who_may_run_the_sandbox_helper() {
        use super::{access_from, HelperAccess};
        let none = u32::MAX;
        let entry = |tag: u16, rights: u16, id: u32| {
            let mut v = tag.to_le_bytes().to_vec();
            v.extend(rights.to_le_bytes());
            v.extend(id.to_le_bytes());
            v
        };
        let acl = |entries: &[Vec<u8>]| {
            let mut v = 2u32.to_le_bytes().to_vec();
            entries.iter().for_each(|e| v.extend(e));
            v
        };
        // What `setfacl -m u:1000:x` leaves on a folder of mode 0750: user::rwx, user:1000:--x, group::r-x, mask::r-x, other::---.
        let one = acl(&[
            entry(0x01, 7, none),
            entry(0x02, 1, 1000),
            entry(0x04, 5, none),
            entry(0x10, 5, none),
            entry(0x20, 0, none),
        ]);
        let want = HelperAccess {
            users: vec![1000],
            groups: vec![0],
            others: false,
        };
        assert_eq!(access_from(0o40750, 0, Some(&one)), want);
        // A mask without the search right takes it from every entry but the owner's and the others'.
        let masked = acl(&[
            entry(0x01, 7, none),
            entry(0x02, 1, 1000),
            entry(0x08, 1, 973),
            entry(0x04, 4, none),
            entry(0x10, 4, none),
            entry(0x20, 0, none),
        ]);
        assert_eq!(
            access_from(0o40740, 0, Some(&masked)),
            HelperAccess::default()
        );
        // A group with an entry of its own, and the others.
        let group = acl(&[
            entry(0x01, 7, none),
            entry(0x04, 4, none),
            entry(0x08, 1, 973),
            entry(0x10, 5, none),
            entry(0x20, 1, none),
        ]);
        let want = HelperAccess {
            users: vec![],
            groups: vec![973],
            others: true,
        };
        assert_eq!(access_from(0o40751, 0, Some(&group)), want);
        // No ACL, or one that does not parse: the mode alone.
        let mode_only = HelperAccess {
            users: vec![],
            groups: vec![0],
            others: false,
        };
        assert_eq!(access_from(0o40750, 0, None), mode_only);
        assert!(access_from(0o40755, 0, None).others);
        assert_eq!(access_from(0o40700, 0, None), HelperAccess::default());
        assert_eq!(
            access_from(0o40700, 0, Some(&[2, 0, 0, 0, 1])),
            HelperAccess::default()
        );
        assert_eq!(
            access_from(0o40700, 0, Some(&acl(&[]))),
            HelperAccess::default()
        );
        let mut version3 = one.clone();
        version3[0] = 3;
        assert_eq!(
            access_from(0o40700, 0, Some(&version3)),
            HelperAccess::default()
        );
        // Through the file system, with no ACL: the folder alone while there is no file, then both (the group of the folder and of the file
        // only when both give it the right), and nothing without a folder.
        let t = std::env::temp_dir().join(format!("panpak-helper-acl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).unwrap();
        fs::set_permissions(&t, fs::Permissions::from_mode(0o751)).unwrap();
        let gid = fs::metadata(&t).unwrap().gid();
        let helper = t.join("sandbox-helper");
        let want = HelperAccess {
            users: vec![],
            groups: vec![gid],
            others: true,
        };
        assert_eq!(super::helper_access_at(&helper), Some(want));
        fs::write(&helper, b"").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o750)).unwrap();
        let want = HelperAccess {
            users: vec![],
            groups: vec![gid],
            others: false,
        };
        assert_eq!(super::helper_access_at(&helper), Some(want));
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            super::helper_access_at(&helper),
            Some(HelperAccess::default())
        );
        assert_eq!(
            super::helper_access_at(&t.join("none/sandbox-helper")),
            None
        );
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_folder_of_root_that_this_account_cannot_enter_means_not_allowed() {
        // `/root` is a folder of root that the other accounts cannot enter on the usual systems; where it is not so (the tests run as root,
        // or the folder is open), there is nothing to check.
        let helper = Path::new("/root/panpak-sandbox-helper");
        let closed = fs::symlink_metadata("/root")
            .is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
            && matches!(fs::symlink_metadata(helper), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied);
        if !closed {
            crate::skip::here("/root is not closed to this account");
            return;
        }
        assert_eq!(super::place_of(helper), crate::hostprog::Place::Hidden);
        let t = std::env::temp_dir().join(format!("panpak-aahidden-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        assert_eq!(
            super::helper_state_at(helper, &t),
            super::HelperState::NotLoaded
        );
        for (folder, name) in [
            ("panpak-sandbox-helper.30", "panpak-sandbox-helper"),
            ("panpak-bwrap.31", "panpak-bwrap"),
            ("panpak-inner.32", "panpak-inner"),
        ] {
            let d = t.join(folder);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("name"), format!("{name}\n")).unwrap();
            fs::write(d.join("mode"), "enforce\n").unwrap();
        }
        assert_eq!(
            super::helper_state_at(helper, &t),
            super::HelperState::NotAllowed
        );
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_sandbox_helper_that_root_did_not_put_there_is_missing() {
        // The tests run as an ordinary user: a file of this user is never one in place.
        let t = std::env::temp_dir().join(format!("panpak-helper-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).unwrap();
        let helper = t.join("sandbox-helper");
        fs::write(&helper, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            super::helper_state_at(&helper, &t),
            super::HelperState::Missing
        );
        assert_eq!(
            super::helper_state_at(&t.join("none"), &t),
            super::HelperState::Missing
        );
        // A file of root in a folder of root, and a link in a folder of root: only the file counts.
        let root_file = |p: &&Path| {
            fs::symlink_metadata(p)
                .is_ok_and(|m| m.file_type().is_file() && m.uid() == 0 && m.mode() & 0o022 == 0)
        };
        if let Some(sh) = [
            "/usr/bin/bash",
            "/bin/bash",
            "/usr/bin/dash",
            "/usr/bin/env",
        ]
        .into_iter()
        .map(Path::new)
        .find(root_file)
        {
            assert!(super::helper_in_place(sh));
            assert!(super::may_execute(sh));
            // Without the profiles loaded (an empty folder), the state says so.
            assert_eq!(
                super::helper_state_at(sh, &t),
                super::HelperState::NotLoaded
            );
        }
        if let Some(link) = ["/usr/bin/sh", "/bin/sh", "/usr/bin/python3"]
            .into_iter()
            .map(Path::new)
            .find(|p| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()))
        {
            // A link of root in a folder of root: a link in /tmp would stop at its folder, which every account may write.
            assert!(!super::helper_in_place(link));
        }
        assert!(!super::helper_in_place(Path::new("/")));
        fs::remove_dir_all(&t).unwrap();
        // For every app but one with its own sandbox the choice is bwrap, whatever the system has.
        assert_eq!(
            super::view_command(false)
                .ok()
                .map(|c| PathBuf::from(c.get_program())),
            super::bwrap()
        );
    }
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-view-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_bwrap(dir: &Path, script: &str) -> PathBuf {
        let p = dir.join("bwrap");
        write_script(&p, &format!("#!/bin/sh\n{script}\n"));
        p
    }

    /// Write a script that a test then runs, through `cp`: a descriptor open for writing on the file in this process could be copied into a child
    /// that another test is starting at that moment, and the kernel refuses to run a file that some process has open for writing (`ETXTBSY`).
    fn write_script(p: &Path, text: &str) {
        let src = p.with_extension("src");
        fs::write(&src, text).unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();
        let ok = Command::new("cp").arg(&src).arg(p).status().unwrap();
        assert!(ok.success());
    }

    #[test]
    fn missing_or_not_executable_bwrap_is_unusable() {
        let d = temp("missing");
        assert_eq!(
            view_status_at(&d.join("nothing"), None),
            ViewStatus::Unusable(ViewProblem::Missing)
        );
        let plain = d.join("plain");
        fs::write(&plain, "x").unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            view_status_at(&plain, None),
            ViewStatus::Unusable(ViewProblem::Missing)
        );
        assert_eq!(
            view_status_at(&d, None),
            ViewStatus::Unusable(ViewProblem::Missing)
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn bwrap_writable_by_others_is_refused() {
        let d = temp("writable");
        let b = fake_bwrap(&d, "exit 0");
        fs::set_permissions(&b, fs::Permissions::from_mode(0o777)).unwrap();
        let got = view_status_at(&b, None);
        let ViewStatus::Unusable(problem) = &got else {
            panic!("{got:?}")
        };
        assert!(matches!(problem, ViewProblem::Refused(_)), "{problem:?}");
        // Not a failed test, and the remedy never says to run it.
        assert_eq!(
            problem.reason(),
            format!(
                "bubblewrap is not run: {} is writable by others",
                b.display()
            )
        );
        assert_eq!(problem.remedy(), crate::messages::VIEW_REMEDY_REFUSED);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_refused_bwrap_says_why_and_is_not_called_missing() {
        let d = temp("refused");
        let b = fake_bwrap(&d, "exit 0");
        fs::set_permissions(&b, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(
            refused_text(&b),
            format!("{} is writable by others", b.display())
        );
        fs::set_permissions(&b, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refused_text(&b).ends_with("is not owned by root, or others can modify it"));
        // A program of the system that passes the checks is not called refused.
        assert_eq!(crate::hostprog::refused("sh"), None);
        assert_eq!(crate::hostprog::refused("no-such-program-here"), None);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn success_is_cached_and_failure_is_not() {
        let d = temp("cache");
        let cache = d.join("cache");
        let ok = fake_bwrap(&d, "exit 0");
        assert_eq!(view_status_at(&ok, Some(&cache)), ViewStatus::Usable);
        let entry = fs::read_to_string(cache.join("view-probe")).unwrap();
        assert!(entry.starts_with("3 "), "{entry}");
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // The entry answers without running the program: swap in one that fails and keep the
        // identity the entry is bound to by writing the same line for it.
        let bad_dir = d.join("bad");
        fs::create_dir_all(&bad_dir).unwrap();
        let bad = fake_bwrap(&bad_dir, "echo 'bwrap: broken' >&2; exit 1");
        let bad_cache = d.join("bad-cache");
        assert!(matches!(
            view_status_at(&bad, Some(&bad_cache)),
            ViewStatus::Unusable(ViewProblem::Failed(_))
        ));
        assert!(
            !bad_cache.join("view-probe").exists(),
            "a failure must not be cached"
        );
        // A different program (other inode) does not reuse the entry of the first one.
        fs::create_dir_all(&bad_cache).unwrap();
        fs::copy(cache.join("view-probe"), bad_cache.join("view-probe")).unwrap();
        assert!(matches!(
            view_status_at(&bad, Some(&bad_cache)),
            ViewStatus::Unusable(_)
        ));
        fs::remove_dir_all(&d).unwrap();
    }

    /// A host for the signals: every file of `SIGNALS` and the profile folder, under `root`.
    fn fake_host(root: &Path) {
        for (i, s) in SIGNALS.iter().enumerate() {
            let f = root.join(s);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, format!("{i}\n")).unwrap();
        }
        fs::create_dir_all(root.join(APPARMOR_DIR)).unwrap();
    }

    /// How many times the counting program ran.
    fn runs(d: &Path) -> usize {
        fs::read_to_string(d.join("runs"))
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    #[test]
    fn a_success_kept_by_a_program_with_a_profile_does_not_answer_for_one_without_it() {
        // Seen on Ubuntu 24.04: a profile gives user namespaces to a stub at a system path; the stub copied in the
        // store has no profile and shares the cache. bubblewrap works only under the first label.
        let d = temp("label");
        let (root, cache) = (d.join("root"), d.join("cache"));
        fake_host(&root);
        let label = root.join("proc/self/attr/current");
        let bwrap = fake_bwrap(
            &d,
            &format!(
                "grep -q panpak-stub '{}' || exit 1; exit 0",
                label.display()
            ),
        );
        fs::create_dir_all(label.parent().unwrap()).unwrap();
        fs::write(&label, "panpak-stub (unconfined)\n").unwrap();
        assert_eq!(
            view_status_in(&bwrap, Some(&cache), &root, true),
            ViewStatus::Usable
        );
        assert!(cache.join("view-probe").exists());
        fs::write(&label, "unconfined\n").unwrap();
        assert!(
            !view_status_in(&bwrap, Some(&cache), &root, true).usable(),
            "the kept success answered for another label"
        );
        assert!(
            !cache.join("view-probe").exists(),
            "the failed test must remove the kept success"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_kept_success_answers_until_a_signal_of_the_host_changes() {
        let d = temp("signals");
        let (root, cache) = (d.join("root"), d.join("cache"));
        fake_host(&root);
        let ok = fake_bwrap(
            &d,
            &format!("echo run >> '{}'; exit 0", d.join("runs").display()),
        );
        let status = |c: bool| view_status_in(&ok, Some(&cache), &root, c);
        // The first test runs the program: there is no entry yet.
        assert_eq!(status(true), ViewStatus::Usable);
        assert_eq!(runs(&d), 1);
        assert!(fs::read_to_string(cache.join("view-probe"))
            .unwrap()
            .starts_with("3 "));
        // Nothing changed: the entry answers.
        assert_eq!(status(true), ViewStatus::Usable);
        assert_eq!(runs(&d), 1);
        // The list is written out here too, so that a signal dropped from `SIGNALS` makes this test fail.
        let expected_signals = [
            "proc/sys/kernel/osrelease",
            "proc/sys/kernel/random/boot_id",
            "proc/sys/user/max_user_namespaces",
            "proc/sys/user/max_mnt_namespaces",
            "proc/sys/user/max_pid_namespaces",
            "proc/sys/kernel/unprivileged_userns_clone",
            "proc/sys/kernel/apparmor_restrict_unprivileged_userns",
            "proc/sys/kernel/apparmor_restrict_unprivileged_unconfined",
            "sys/kernel/security/apparmor/revision",
            "proc/self/attr/current",
            "proc/self/attr/apparmor/current",
        ];
        assert_eq!(SIGNALS, expected_signals);
        // Each signal, changed alone, runs the test once; the new entry then answers.
        let mut expected = 1;
        for s in expected_signals {
            fs::write(root.join(s), "changed\n").unwrap();
            assert_eq!(status(true), ViewStatus::Usable);
            expected += 1;
            assert_eq!(runs(&d), expected, "{s} changed");
            assert_eq!(status(true), ViewStatus::Usable);
            assert_eq!(runs(&d), expected, "{s} kept");
        }
        // A signal that appears or disappears counts too.
        let rev = root.join("sys/kernel/security/apparmor/revision");
        fs::remove_file(&rev).unwrap();
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "the revision went away");
        // A profile file added to the folder (new times of the folder).
        fs::write(
            root.join(APPARMOR_DIR).join("bwrap-userns-restrict"),
            "abi <abi/4.0>,\n",
        )
        .unwrap();
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "a profile was added");
        // A new bubblewrap: the program changes (size and times), then a new file at the same path (other inode).
        fs::write(
            &ok,
            format!(
                "#!/bin/sh\necho run >> '{}'\nexit 0\n",
                d.join("runs").display()
            ),
        )
        .unwrap();
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "bubblewrap changed");
        let moved = d.join("bwrap.new");
        fs::copy(&ok, &moved).unwrap();
        fs::rename(&moved, &ok).unwrap();
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "bubblewrap was replaced");
        // Another path for bubblewrap (the same program): a new test.
        let other = d.join("bwrap2");
        fs::copy(&ok, &other).unwrap();
        view_status_in(&other, Some(&cache), &root, true);
        expected += 1;
        assert_eq!(runs(&d), expected, "another path");
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "back to the first path");
        // Without the folder of profiles the test still runs and is kept.
        fs::remove_dir_all(root.join(APPARMOR_DIR)).unwrap();
        status(true);
        expected += 1;
        assert_eq!(runs(&d), expected, "the profile folder went away");
        status(true);
        assert_eq!(runs(&d), expected);
        // A test that is not allowed to use the entry runs every time (doctor).
        status(false);
        assert_eq!(runs(&d), expected + 1);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_view_lost_or_found_is_seen_at_the_next_test() {
        let d = temp("lost");
        let (root, cache) = (d.join("root"), d.join("cache"));
        fake_host(&root);
        let b = fake_bwrap(&d, "exit 0");
        assert_eq!(
            view_status_in(&b, Some(&cache), &root, true),
            ViewStatus::Usable
        );
        // AppArmor now blocks bubblewrap: the rule is on and the program fails as it does on Ubuntu.
        write_script(
            &b,
            "#!/bin/sh\necho 'bwrap: setting up uid map: Permission denied' >&2\nexit 1\n",
        );
        fs::write(
            root.join("proc/sys/kernel/apparmor_restrict_unprivileged_userns"),
            "1\n",
        )
        .unwrap();
        assert!(
            !view_status_in(&b, Some(&cache), &root, true).usable(),
            "the kept success must not answer after the change"
        );
        assert!(
            !cache.join("view-probe").exists(),
            "a failure must not be kept"
        );
        // The view is back: the failure was not kept, so the next test sees it.
        write_script(&b, "#!/bin/sh\nexit 0\n");
        assert_eq!(
            view_status_in(&b, Some(&cache), &root, true),
            ViewStatus::Usable,
            "the view is back"
        );
        assert!(cache.join("view-probe").exists());
        // A failure seen by a test that ignores the entry (doctor) removes the success kept before it.
        write_script(&b, "#!/bin/sh\necho 'bwrap: no' >&2\nexit 1\n");
        let line = fs::read_to_string(cache.join("view-probe")).unwrap();
        assert!(!view_status_in(&b, Some(&cache), &root, false).usable());
        assert!(
            !cache.join("view-probe").exists(),
            "doctor saw a failure: the old success ({line}) is gone"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_signal_is_read_once_and_never_waits() {
        let d = temp("fifo");
        // A fifo with no writer: a blocking open or read would wait for ever, as the AppArmor revision does on a second read.
        let fifo = d.join("revision");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: plain mkfifo(3) on a path of the test.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(signal(&fifo), "-");
        fs::write(d.join("two"), "a b\nc\n").unwrap();
        assert_eq!(signal(&d.join("two")), "a_b_c");
        assert_eq!(signal(&d.join("missing")), "-");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn failures_are_classified_from_the_host_state() {
        let uid_map = "bwrap: setting up uid map: Permission denied";
        assert_eq!(
            classify(uid_map, Some(0), None, false),
            ViewProblem::UserNamespacesOff
        );
        assert_eq!(
            classify(uid_map, Some(1000), Some(false), false),
            ViewProblem::UserNamespacesOff
        );
        assert_eq!(
            classify(uid_map, Some(1000), Some(true), true),
            ViewProblem::AppArmor
        );
        assert_eq!(
            classify(uid_map, Some(1000), None, false),
            ViewProblem::Failed(uid_map.to_string())
        );
        assert_eq!(
            classify("\n  \n", Some(1000), None, true),
            ViewProblem::Failed("no error message".to_string())
        );
        for p in [
            ViewProblem::Missing,
            ViewProblem::UserNamespacesOff,
            ViewProblem::AppArmor,
            ViewProblem::Failed("x".into()),
        ] {
            assert!(!p.reason().is_empty() && !p.remedy().is_empty());
        }
    }

    #[test]
    fn network_is_requested_by_the_flag_or_by_a_port() {
        assert!(!network_requested(None));
        let none: Permissions = toml::from_str("x11 = true").unwrap();
        assert!(!network_requested(Some(&none)));
        let off: Permissions = toml::from_str("network = false\nnetwork_allow_tcp = []").unwrap();
        assert!(!network_requested(Some(&off)));
        let on: Permissions = toml::from_str("network = true").unwrap();
        assert!(network_requested(Some(&on)));
        let conn: Permissions = toml::from_str("network_allow_tcp = [443]").unwrap();
        assert!(network_requested(Some(&conn)));
        let bind: Permissions = toml::from_str("network_bind_tcp = [8080]").unwrap();
        assert!(network_requested(Some(&bind)));
    }

    #[test]
    fn the_type_and_device_of_a_fuse_mount_of_the_user() {
        let info = "36 35 0:30 / /run/user/1000 rw,nosuid shared:1 - tmpfs tmpfs rw,size=1k\n\
                    8172 39 0:167 / /run/user/1000/gvfs rw,nosuid - fuse.gvfsd-fuse gvfsd-fuse rw,user_id=1000,group_id=1000\n\
                    8173 39 0:168 / /run/user/1000/doc rw,nosuid - fuse.portal portal rw,user_id=1000,group_id=1000\n";
        assert_eq!(
            fuse_mount(info, Path::new("/run/user/1000/gvfs"), 1000),
            Some(("fuse.gvfsd-fuse".to_string(), libc::makedev(0, 167)))
        );
        assert_eq!(
            fuse_mount(info, Path::new("/run/user/1000/doc"), 1000),
            Some(("fuse.portal".to_string(), libc::makedev(0, 168)))
        );
        // Another user, a folder that is not a mount point, a mount that is not FUSE, a later mount that covers it: none.
        assert_eq!(
            fuse_mount(info, Path::new("/run/user/1000/doc"), 1001),
            None
        );
        assert_eq!(
            fuse_mount(info, Path::new("/run/user/1000/doc/x"), 1000),
            None
        );
        assert_eq!(fuse_mount(info, Path::new("/run/user/1000"), 1000), None);
        let covered = format!("{info}9000 39 0:200 / /run/user/1000/doc rw - tmpfs tmpfs rw\n");
        assert_eq!(
            fuse_mount(&covered, Path::new("/run/user/1000/doc"), 1000),
            None
        );
        assert_eq!(fuse_mount("garbage - x\n", Path::new("/x"), 1000), None);
    }

    #[test]
    fn the_fuse_tree_of_gvfs_is_a_mount_of_the_user_and_nothing_else() {
        let info = "36 35 0:30 / /run/user/1000 rw,nosuid shared:1 - tmpfs tmpfs rw,size=1k\n\
                    8172 39 0:167 / /run/user/1000/gvfs rw,nosuid,nodev,relatime shared:2489 - fuse.gvfsd-fuse gvfsd-fuse rw,user_id=1000,group_id=1000\n";
        let dir = Path::new("/run/user/1000/gvfs");
        assert!(is_fuse_mount_of(info, dir, 1000));
        // Another user's mount, a mount of another kind, another path, a parent folder: no.
        assert!(!is_fuse_mount_of(info, dir, 1001));
        assert!(!is_fuse_mount_of(
            &info.replace("fuse.gvfsd-fuse", "tmpfs"),
            dir,
            1000
        ));
        assert!(!is_fuse_mount_of(
            info,
            Path::new("/run/user/1000/gvfsd"),
            1000
        ));
        assert!(!is_fuse_mount_of(info, Path::new("/run/user/1000"), 1000));
        assert!(!is_fuse_mount_of("", dir, 1000));
        assert!(!is_fuse_mount_of("garbage\nmore garbage - x\n", dir, 1000));
        // The last line for the path counts: a later mount that is not FUSE covers it.
        let covered = format!("{info}9000 39 0:200 / /run/user/1000/gvfs rw - tmpfs tmpfs rw\n");
        assert!(!is_fuse_mount_of(&covered, dir, 1000));
        // Escapes in the path: a space is \040.
        let spaced = "1 2 0:3 / /run/user/1000/g\\040vfs rw - fuse.x x rw,user_id=1000\n";
        assert!(is_fuse_mount_of(
            spaced,
            Path::new("/run/user/1000/g vfs"),
            1000
        ));
        // `user_id=10000` is not `user_id=1000`.
        assert!(!is_fuse_mount_of(
            &info.replace("user_id=1000,", "user_id=10000,"),
            dir,
            1000
        ));
    }

    #[test]
    fn a_folder_answers_and_a_missing_path_does_not() {
        assert!(answers(
            &std::env::temp_dir(),
            std::time::Duration::from_millis(500)
        ));
        assert!(!answers(
            Path::new("/nonexistent/panpak-test"),
            std::time::Duration::from_millis(500)
        ));
    }

    #[test]
    fn the_fuse_tree_is_never_made_and_a_plain_folder_or_a_link_is_not_it() {
        let rt = std::env::temp_dir().join(format!("panpak-gvfsfuse-{}", std::process::id()));
        let _ = fs::create_dir_all(&rt);
        let gv = rt.join("gvfs");
        // Absent: nothing is made.
        assert_eq!(gvfs_fuse_state(&rt), GvfsFuse::NotMounted);
        assert!(!gv.exists(), "the tree must not be made by us");
        // A plain folder is not a mount point.
        fs::create_dir(&gv).unwrap();
        assert_eq!(gvfs_fuse_state(&rt), GvfsFuse::NotMounted);
        // A link, and a file, are not either.
        let rt2 = std::env::temp_dir().join(format!("panpak-gvfsfuse2-{}", std::process::id()));
        let _ = fs::create_dir_all(&rt2);
        std::os::unix::fs::symlink("/tmp", rt2.join("gvfs")).unwrap();
        assert_eq!(gvfs_fuse_state(&rt2), GvfsFuse::NotMounted);
        let rt3 = std::env::temp_dir().join(format!("panpak-gvfsfuse3-{}", std::process::id()));
        let _ = fs::create_dir_all(&rt3);
        fs::write(rt3.join("gvfs"), b"x").unwrap();
        assert_eq!(gvfs_fuse_state(&rt3), GvfsFuse::NotMounted);
        assert_eq!(
            gvfs_fuse_state(&rt.join("missing/deeper")),
            GvfsFuse::NotMounted
        );
        for d in [&rt, &rt2, &rt3] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn the_folder_of_the_sockets_of_gvfsd_is_made_when_it_is_not_there() {
        use std::os::unix::fs::PermissionsExt;
        let rt = std::env::temp_dir().join(format!("panpak-gvfsd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&rt);
        fs::create_dir_all(&rt).unwrap();
        // Not there at the start (the app is the first to use GVfs in the session): made, 0700, ours.
        let made = prepare_gvfsd_dir(&rt).expect("made");
        assert_eq!(made, rt.join("gvfsd"));
        assert_eq!(
            fs::metadata(&made).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // There already (the daemon made it, or an earlier start): left as it is, with what is in it.
        fs::write(made.join("socket-abc"), b"").unwrap();
        assert_eq!(prepare_gvfsd_dir(&rt), Some(made.clone()));
        assert!(made.join("socket-abc").exists());
        // A link in its place, or a file: nothing is opened.
        let rt2 = rt.join("other");
        fs::create_dir_all(&rt2).unwrap();
        std::os::unix::fs::symlink("/tmp", rt2.join("gvfsd")).unwrap();
        assert_eq!(prepare_gvfsd_dir(&rt2), None);
        let rt3 = rt.join("third");
        fs::create_dir_all(&rt3).unwrap();
        fs::write(rt3.join("gvfsd"), b"x").unwrap();
        assert_eq!(prepare_gvfsd_dir(&rt3), None);
        // No runtime folder: nothing to make.
        assert_eq!(prepare_gvfsd_dir(&rt.join("missing/deeper")), None);
        let _ = fs::remove_dir_all(&rt);
    }

    #[test]
    fn gio_is_told_to_use_local_files_only_when_the_app_cannot_reach_gvfs() {
        let none = crate::Permissions::default();
        assert!(gio_local_vfs(None));
        assert!(gio_local_vfs(Some(&none)));
        let off = crate::Permissions {
            gvfs: Some(false),
            ..Default::default()
        };
        assert!(gio_local_vfs(Some(&off)));
        let on = crate::Permissions {
            gvfs: Some(true),
            ..Default::default()
        };
        assert!(
            !gio_local_vfs(Some(&on)),
            "an app with the permission gvfs needs the module"
        );
        let bus = crate::Permissions {
            sockets_allow: Some(vec!["$XDG_RUNTIME_DIR/bus".into()]),
            ..Default::default()
        };
        assert!(
            !gio_local_vfs(Some(&bus)),
            "an app with the unfiltered session bus reaches gvfs"
        );
    }

    #[test]
    fn gvfs_is_there_when_one_of_its_files_is() {
        assert!(!gvfs_installed_at(&[
            "/nonexistent/panpak-gvfs-a",
            "/nonexistent/panpak-gvfs-b"
        ]));
        assert!(gvfs_installed_at(&["/nonexistent/panpak-gvfs-a", "/"]));
        assert!(!gvfs_installed_at(&[]));
    }

    #[test]
    fn only_a_socket_itself_is_a_socket_of_sockets_allow() {
        use std::os::unix::net::UnixListener;
        let t = std::env::temp_dir().join(format!("panpak-socket-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("dir")).unwrap();
        let sock = t.join("s.sock");
        let _l = UnixListener::bind(&sock).unwrap();
        std::fs::write(t.join("file"), b"").unwrap();
        std::os::unix::fs::symlink(&sock, t.join("link")).unwrap();
        assert!(is_socket_path(&sock) && open_socket_o_path(&sock).is_ok());
        for p in [t.join("dir"), t.join("file"), t.join("link")] {
            assert!(!is_socket_path(&p), "{}", p.display());
            assert_eq!(
                open_socket_o_path(&p).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput,
                "{}",
                p.display()
            );
        }
        assert_eq!(
            open_socket_o_path(&t.join("none")).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn pulse_server_names_the_socket_only_with_audio_and_when_it_exists() {
        let t = Path::new("/run/user/1000");
        let audio: Permissions = toml::from_str("audio = true").unwrap();
        let none: Permissions = toml::from_str("x11 = true").unwrap();
        assert_eq!(pulse_server(Some(&audio), Some(t), &[]), None, "no socket");
        let found = [t.join("wayland-0"), t.join(PULSE_SOCKET)];
        assert_eq!(
            pulse_server(Some(&audio), Some(t), &found),
            Some("unix:/run/user/1000/pulse/native".to_string())
        );
        assert_eq!(pulse_server(Some(&none), Some(t), &found), None);
        assert_eq!(pulse_server(None, Some(t), &found), None);
        assert_eq!(pulse_server(Some(&audio), None, &found), None);
    }

    #[test]
    fn implied_sockets_follow_the_permissions() {
        let rt = Path::new("/run/user/1000");
        let none = implied_sockets(None, Some(rt), Some("wayland-0"));
        assert_eq!(none[0], PathBuf::from("/run/user/1000/wayland-0"));
        assert!(!none
            .iter()
            .any(|p| p.ends_with("pipewire-0") || p.ends_with("native")));
        assert!(none.contains(&PathBuf::from("/run/systemd/journal/socket")));
        let audio: Permissions = toml::from_str("audio = true").unwrap();
        let with = implied_sockets(Some(&audio), Some(rt), None);
        assert!(!with.iter().any(|p| p.ends_with("pipewire-0")), "{with:?}");
        assert!(with.contains(&PathBuf::from("/run/user/1000/pulse/native")));
        assert!(!with.iter().any(|p| p.ends_with("wayland-0")));
        let abs = implied_sockets(None, Some(rt), Some("/tmp/wl"));
        assert_eq!(abs[0], PathBuf::from("/tmp/wl"));
        // Without a runtime folder only the system sockets remain.
        assert!(implied_sockets(Some(&audio), None, Some("wayland-0"))
            .iter()
            .all(|p| p.starts_with("/run/systemd")));
        // The resolver only for an app that asks for network.
        let resolver = PathBuf::from("/run/systemd/resolve/io.systemd.Resolve");
        assert!(!none.contains(&resolver));
        let net: Permissions = toml::from_str("network = true").unwrap();
        assert!(implied_sockets(Some(&net), Some(rt), None).contains(&resolver));
    }

    #[test]
    fn rule_paths_open_sockets_and_report_what_cannot_be_opened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("panpak-rulepath-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("closed")).unwrap();
        let sock = dir.join("sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        // A socket opens (`O_PATH`), also where the std library would try to read it.
        open_o_path(&sock).unwrap();
        let hidden = dir.join("closed/inner");
        fs::write(&hidden, "x").unwrap();
        fs::set_permissions(dir.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
        let missing = dir.join("missing");
        let bad = unopenable_rule_paths([sock.as_path(), missing.as_path(), hidden.as_path()]);
        fs::set_permissions(dir.join("closed"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        // A missing path is not a problem; a path that exists but cannot be reached is.
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert_eq!(bad[0].0, hidden);
    }

    #[test]
    fn the_apparmor_remedy_is_decided_by_the_files_of_the_system() {
        let d = temp("apparmor");
        let profile = d.join(APPARMOR_EXTRA_PROFILE.trim_start_matches('/'));
        let apt = d.join("usr/bin/apt");
        let install = format!("sudo install -m 0644 {APPARMOR_EXTRA_PROFILE} /etc/apparmor.d/");
        let load = "sudo apparmor_parser -r /etc/apparmor.d/bwrap-userns-restrict".to_string();
        // Neither the profile nor apt: no command, the sentence that asks the distribution.
        assert_eq!(apparmor_steps(&d), None);
        let (lines, detail) = ViewProblem::AppArmor.remedy_lines_in(None, &d);
        assert_eq!(
            lines,
            vec![crate::messages::VIEW_APPARMOR_OTHER.to_string()]
        );
        assert_eq!(detail, None);
        // apt without the profile: the package first.
        fs::create_dir_all(apt.parent().unwrap()).unwrap();
        fs::write(&apt, "").unwrap();
        assert_eq!(
            apparmor_steps(&d),
            Some(vec![
                "sudo apt install apparmor-profiles".to_string(),
                install.clone(),
                load.clone()
            ])
        );
        // The profile on disk: two commands, with or without apt.
        fs::create_dir_all(profile.parent().unwrap()).unwrap();
        fs::write(&profile, "").unwrap();
        assert_eq!(
            apparmor_steps(&d),
            Some(vec![install.clone(), load.clone()])
        );
        fs::remove_file(&apt).unwrap();
        assert_eq!(
            apparmor_steps(&d),
            Some(vec![install.clone(), load.clone()])
        );
        let (lines, detail) = ViewProblem::AppArmor.remedy_lines_in(None, &d);
        assert_eq!(
            lines,
            vec![
                crate::messages::VIEW_APPARMOR_STEPS.to_string(),
                format!("  {install}"),
                format!("  {load}")
            ]
        );
        assert_eq!(
            detail.as_deref(),
            Some(crate::messages::VIEW_APPARMOR_DETAILS)
        );
        // A profile with that name in /etc/apparmor.d (Ubuntu 26.04, or one already copied): nothing is copied over it.
        let active = d.join(APPARMOR_ACTIVE_PROFILE.trim_start_matches('/'));
        fs::create_dir_all(active.parent().unwrap()).unwrap();
        fs::write(&active, "").unwrap();
        assert_eq!(apparmor_steps(&d), None);
        assert!(!apparmor_profile_off(&d));
        // Turned off by the administrator (a link in /etc/apparmor.d/disable): the sentence that says so, only when both files are there.
        let off = d.join(APPARMOR_DISABLED_PROFILE.trim_start_matches('/'));
        fs::create_dir_all(off.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&active, &off).unwrap();
        assert!(apparmor_profile_off(&d));
        assert_eq!(
            ViewProblem::AppArmor.remedy_lines_in(None, &d),
            (vec![crate::messages::VIEW_APPARMOR_OFF.to_string()], None)
        );
        fs::remove_file(&active).unwrap();
        assert!(!apparmor_profile_off(&d));
        fs::remove_file(&off).unwrap();
        // The other problems keep their one sentence.
        let (lines, detail) = ViewProblem::Missing.remedy_lines_in(None, &d);
        assert_eq!(
            lines,
            vec![format!(
                "to get it: {}",
                crate::messages::VIEW_REMEDY_MISSING
            )]
        );
        assert_eq!(detail, None);
        let _ = fs::remove_dir_all(&d);
    }
}
