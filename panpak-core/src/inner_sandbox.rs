// SPDX-License-Identifier: MIT OR Apache-2.0
//! Apps with their own sandbox (`permissions.inner_sandbox`, PANPAK-FORMAT.md §3.1.13 and §9.10): the profiles of the browsers.
//!
//! A profile is all that differs from one browser to another: its name, the shapes that the filter of the app lets through, and the
//! rights that Landlock adds. The mechanism (the filter builder in `seccomp`, the test child, the start in the view) is the same for every
//! profile, so a new value of `inner_sandbox` is a new entry of `PROFILES` and nothing else. The shapes are named here and nowhere else.
//!
//! The verification (§9.10) reads the state of the processes of the app in `/proc` (`read_tree`) and judges it (`judge`): the seccomp filters and
//! `NSpid` are the kernel's, never what the app says. The arguments of a process only say which processes the profile takes as pages.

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
    /// How the verification places the processes of the app.
    pub pages: Pages,
}

/// The processes of a profile, by their arguments (§9.10, "The code says which processes it takes as renderers and why").
#[derive(Debug, PartialEq, Eq)]
pub struct Pages {
    /// The argument of a page process: each one MUST be in a PID namespace below the main process's and have a seccomp filter more than it.
    pub page: &'static str,
    /// The arguments of the other sandboxed processes that may live below the main process: each one MUST have a seccomp filter more than
    /// the main process, as a page, but none of them is needed for "on".
    pub sandboxed_below: &'static [&'static str],
    /// The arguments of the processes that may live in a PID namespace below the view without being pages. Any other process there counts
    /// against "on".
    pub helpers_below: &'static [&'static str],
    /// The argument by which the app turns its own sandbox off, in the main process or in a page.
    pub off: &'static str,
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
    pages: Pages {
        // The renderers show the web pages: Chromium puts each one in a PID namespace of its own and engages its seccomp-bpf in it.
        page: "--type=renderer",
        // The zygote also starts sandboxed utility processes (a PID namespace of their own, Chromium's filter); those with no sandbox
        // live in the view itself and are not looked at (measured on 2026-12-14 with Brave 1.101.63 and ungoogled-chromium 159).
        sandboxed_below: &["--type=utility"],
        // The zygote that starts them lives in the first PID namespace below the view, with no filter of its own (measured on 2026-11-27,
        // docs/bench-data/0010/h1h2-20261127: zygotes with one filter, renderers with two and three levels of NSpid).
        helpers_below: &["--type=zygote"],
        off: "--no-sandbox",
    },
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

/// What a converted app does where its own sandbox does not come on (`permissions.inner_sandbox_else`, PANPAK-FORMAT.md §3.1.13), as `convert` read it from the AppImage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Else {
    /// A browser: it is closed and the person is asked, also when the app itself turned its sandbox off.
    Ask,
    /// It starts as without the permission.
    AsItIs,
    /// The same, with the switch that its author had put in the start and `convert` took away.
    NoSandbox,
}

impl Else {
    pub fn name(self) -> &'static str {
        match self {
            Else::Ask => "ask",
            Else::AsItIs => "as-it-is",
            Else::NoSandbox => "no-sandbox",
        }
    }

    pub fn parse(v: &str) -> Option<Else> {
        [Else::Ask, Else::AsItIs, Else::NoSandbox]
            .into_iter()
            .find(|e| e.name() == v)
    }
}

/// The value of an app. None for a package without the key (built from source, or converted before the key): its sandbox comes on or it is closed, but an app that
/// turned it off is left open.
pub fn otherwise(man: &crate::Manifest) -> Option<Else> {
    man.origin.as_ref()?;
    of(man)?;
    man.permissions
        .as_ref()?
        .inner_sandbox_else
        .as_deref()
        .and_then(Else::parse)
}

/// Take the permission out of a manifest already read: the app has no profile, as an app without the permission.
pub fn leave_out(man: &mut crate::Manifest) {
    if let Some(p) = man.permissions.as_mut() {
        p.inner_sandbox = None;
        p.inner_sandbox_else = None;
    }
}

/// The file name of the setuid helper that the engine of Chromium brings for its sandbox.
pub const HELPER: &str = "chrome-sandbox";

/// Whether a package carries a web engine, from the names of its files: the data without which Chromium does not run, all in one folder; Electron by its app; CEF; the engine of Qt. An
/// app with an engine and no `inner_sandbox` (an Electron app whose code shows no use of the sandbox) still starts its pages with it when the app does not turn it off.
pub fn carries_engine<'a>(paths: impl Iterator<Item = &'a std::path::Path>) -> bool {
    let mut data = std::collections::BTreeMap::new();
    for p in paths {
        let (Some(dir), Some(name)) = (p.parent(), p.file_name().and_then(|f| f.to_str())) else {
            continue;
        };
        if name == "QtWebEngineProcess"
            || name == HELPER
            || name == "libcef.so"
            || p.ends_with("resources/app.asar")
        {
            return true;
        }
        let part = data_of_engine(name);
        if part != 0 {
            let have: &mut u8 = data.entry(dir).or_default();
            *have |= part;
            if *have == ENGINE_DATA {
                return true;
            }
        }
    }
    false
}

/// The parts of the data of Chromium, one bit each: all of them in one folder are the engine.
pub const ENGINE_DATA: u8 = 7;

/// Which part a file is, by its name (0: none).
pub fn data_of_engine(name: &str) -> u8 {
    match name {
        "icudtl.dat" => 1,
        "v8_context_snapshot.bin" | "snapshot_blob.bin" => 2,
        _ if name.ends_with("_100_percent.pak") => 4,
        _ => 0,
    }
}

/// Whether the app starts, and stays open, where its own sandbox does not come on.
pub fn goes_on(man: &crate::Manifest) -> bool {
    matches!(otherwise(man), Some(Else::AsItIs | Else::NoSandbox))
}

/// The test child of an app with its own sandbox (run by the inner stub before the app, and by `panpak doctor` in a view of its own): `clone` with `CLONE_NEWUSER`, as the sandbox of the app will, and in the child the namespaces of
/// `probe` (`Profile::probe`), which need the capabilities that the child has in its user namespace (a system that lets the namespace be made but
/// takes those capabilities away is caught here, not inside the app). True when the child was made and both steps passed. Run before the filter of
/// the app, so it answers what the system allows in the view, not what the filter does.
pub fn test_child(probe: u32) -> bool {
    // SAFETY: a clone without a new stack, as fork: the child makes one system call and `_exit`, which are safe after a fork of a process with threads.
    let pid = unsafe {
        libc::syscall(
            libc::SYS_clone,
            (libc::CLONE_NEWUSER | libc::SIGCHLD) as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
        )
    };
    if pid == 0 {
        // SAFETY: the child of the clone above makes one system call and leaves.
        unsafe {
            libc::_exit(if libc::unshare(probe as libc::c_int) == 0 {
                0
            } else {
                1
            })
        };
    }
    if pid < 0 {
        return false;
    }
    let mut status = 0;
    // SAFETY: wait for the child made above; EINTR is retried.
    loop {
        let r = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, 0) };
        if r == pid as libc::pid_t {
            break;
        }
        if r < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return false;
        }
    }
    libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0
}

/// What the verification reads of one process of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// The number of PID namespaces it is in, as `NSpid` of its `status` lists them (from the namespace of the reader).
    pub depth: usize,
    /// Its number in its innermost PID namespace (the last field of `NSpid`).
    pub ns_pid: i32,
    /// `Seccomp_filters` of its `status`.
    pub filters: u32,
    /// Its arguments (`cmdline`), to place it.
    pub args: Vec<String>,
    /// Its `cmdline` was one string with spaces (no NUL but the last), as Chromium rewrites it, and was split at the spaces: the parts may come
    /// from arguments that had spaces in them (a file name of the person), so the switch that turns the sandbox off is not looked for there in the
    /// main process, whose arguments include the person's.
    pub rewritten: bool,
}

/// The answer of the verification at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every page is in a PID namespace below the main process and has a filter more than it, and at least one page was seen.
    On,
    /// The app turned its own sandbox off (the argument `Pages::off` in the main process or in a page): it starts with no question.
    OffByApp,
    /// No page yet: look again until the time runs out.
    Wait,
    /// A page without its sandbox, or a process that cannot be placed: the protection is not on. The text says which process and why.
    NotOn(String),
}

/// The main process of the app among the processes of the view, placed by the structure that `bwrap` makes and not by what the app writes:
/// process 1 of the view is the init of `bwrap` (the shallowest process numbered 1), and the main process is process 2, its child, which the inner
/// stub became; it has a seccomp filter more than the init (the inner stub installs it right before it becomes the app, and the filters of the
/// outer stub, if it runs under some, are the init's too). A process that leaves its parent is handed to the init, so it is never taken for the
/// main process. `Ok(None)` while there is none yet; `Err(n)` when `n` processes could be the init.
pub fn main_of(procs: &[Proc]) -> Result<Option<i32>, usize> {
    let Some(top) = procs
        .iter()
        .filter(|p| p.ns_pid == 1)
        .map(|p| p.depth)
        .min()
    else {
        return Ok(None);
    };
    let inits: Vec<&Proc> = procs
        .iter()
        .filter(|p| p.ns_pid == 1 && p.depth == top)
        .collect();
    let [init] = inits[..] else {
        return Err(inits.len());
    };
    Ok(procs.iter().find(|p| is_main(p, init)).map(|p| p.pid))
}

/// Process 2 of the view of `init`, its child, with a filter more than it.
fn is_main(p: &Proc, init: &Proc) -> bool {
    p.ppid == init.pid && p.ns_pid == 2 && p.depth == init.depth && p.filters > init.filters
}

/// Whether `arg` is the switch `switch` (written `--name`) as Chromium reads it on Linux: `--name` or `-name`, alone or with `=value`.
pub fn is_switch(arg: &str, switch: &str) -> bool {
    let name = switch.trim_start_matches('-');
    let Some(rest) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return false;
    };
    rest == name || rest.strip_prefix(name).is_some_and(|v| v.starts_with('='))
}

/// The verification of §9.10 on a snapshot of the processes of the app, with `main` its main process. Fails closed: what it cannot place counts
/// against "on".
pub fn judge(profile: &Profile, main: i32, procs: &[Proc]) -> Verdict {
    let Some(m) = procs.iter().find(|p| p.pid == main) else {
        return Verdict::NotOn("the main process of the app is not there".into());
    };
    let has = |p: &Proc, a: &str| p.args.iter().any(|x| x == a);
    let rules = &profile.pages;
    // The switch that turns the sandbox off, in each spelling that Chromium reads: one or two dashes, with or without a value.
    let off = |p: &Proc| p.args.iter().any(|x| is_switch(x, rules.off));
    let pages: Vec<&Proc> = procs
        .iter()
        .filter(|p| p.pid != main && has(p, rules.page))
        .collect();
    // In a rewritten main process the parts may come from the person's arguments: there the switch counts only from the pages, which get it
    // from the browser when it is on.
    if (!m.rewritten && off(m)) || pages.iter().any(|p| off(p)) {
        return Verdict::OffByApp;
    }
    for p in &pages {
        if p.depth <= m.depth {
            return Verdict::NotOn(format!(
                "the page process {} is not in a PID namespace below the main process",
                p.pid
            ));
        }
        if p.filters <= m.filters {
            return Verdict::NotOn(format!(
                "the page process {} has {} seccomp filters, not more than the {} of the main process",
                p.pid, p.filters, m.filters
            ));
        }
    }
    for p in procs
        .iter()
        .filter(|p| p.pid != main && p.depth > m.depth && !has(p, rules.page))
    {
        if rules.sandboxed_below.iter().any(|h| has(p, h)) {
            if p.filters <= m.filters {
                return Verdict::NotOn(format!(
                    "the sandboxed process {} has {} seccomp filters, not more than the {} of the main process",
                    p.pid, p.filters, m.filters
                ));
            }
            continue;
        }
        if !rules.helpers_below.iter().any(|h| has(p, h)) {
            return Verdict::NotOn(format!(
                "the process {} lives in a PID namespace below the app and is neither a page nor a helper of the profile",
                p.pid
            ));
        }
    }
    if pages.is_empty() {
        Verdict::Wait
    } else {
        Verdict::On
    }
}

/// The most processes below the view that the verification reads, and the most bytes of the arguments of one of them: what the app writes is
/// read with a bound, and more is an error (so "not on").
pub const MAX_PROCESSES: usize = 4096;
pub const MAX_ARGS_BYTES: u64 = 64 * 1024;

/// The parent in the text of `/proc/<pid>/stat`. The name between the parentheses is chosen by the process and may hold any byte, `)` and
/// spaces too: the fields after the last `)` are "state ppid ...".
fn ppid_of(stat: &str) -> Option<i32> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// The arguments in the text of `/proc/<pid>/cmdline`, and whether it was rewritten. Chromium rewrites the arguments of its children into one
/// string separated by spaces (measured on 2026-12-14): a text with no NUL but the last one and with whitespace in it is split at the
/// whitespace; any other text only at NUL, so that an argument with spaces stays whole.
fn args_of(cmdline: &[u8]) -> (Vec<String>, bool) {
    let body = cmdline.strip_suffix(b"\0").unwrap_or(cmdline);
    let rewritten = !body.contains(&0) && body.iter().any(u8::is_ascii_whitespace);
    let args = body
        .split(|c| *c == 0 || (rewritten && c.is_ascii_whitespace()))
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    (args, rewritten)
}

/// At most `max` bytes of a file of `/proc`; more is an error of kind `InvalidData`.
fn read_bounded(path: &str, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(max + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{path}: more than {max} bytes"),
        ));
    }
    Ok(buf)
}

/// Whether an error of a read in `/proc` says that the process has ended.
fn gone(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOENT) | Some(libc::ESRCH))
}

/// The children of each process of the machine.
fn children() -> std::io::Result<std::collections::HashMap<i32, Vec<i32>>> {
    use std::io::{Error, ErrorKind};
    let mut children: std::collections::HashMap<i32, Vec<i32>> = std::collections::HashMap::new();
    for e in std::fs::read_dir("/proc")? {
        let Ok(e) = e else { continue };
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        // A process of another user that `/proc` hides (`hidepid`) is not one of the app's, which are all of this user: it is left out.
        let stat = match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(s) => s,
            Err(e) if gone(&e) || e.kind() == std::io::ErrorKind::PermissionDenied => continue,
            Err(e) => return Err(e),
        };
        let ppid = ppid_of(&stat)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, format!("/proc/{pid}/stat")))?;
        children.entry(ppid).or_default().push(pid);
    }
    Ok(children)
}

/// One process, read from `/proc`. None when it has ended.
fn read_proc(pid: i32, ppid: i32) -> std::io::Result<Option<Proc>> {
    use std::io::{Error, ErrorKind};
    let status = match std::fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(s) => s,
        Err(e) if gone(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::trim)
    };
    let bad = |what: &str| {
        Error::new(
            ErrorKind::InvalidData,
            format!("/proc/{pid}/status: no {what}"),
        )
    };
    let nspid: Vec<&str> = field("NSpid:")
        .ok_or_else(|| bad("NSpid"))?
        .split_whitespace()
        .collect();
    let filters = field("Seccomp_filters:")
        .and_then(|v| v.parse::<u32>().ok())
        .ok_or_else(|| bad("Seccomp_filters"))?;
    let (args, rewritten) = match read_bounded(&format!("/proc/{pid}/cmdline"), MAX_ARGS_BYTES) {
        Ok(b) => args_of(&b),
        Err(e) if gone(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let ns_pid = nspid
        .last()
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| bad("NSpid"))?;
    Ok(Some(Proc {
        pid,
        ppid,
        depth: nspid.len(),
        ns_pid,
        filters,
        args,
        rewritten,
    }))
}

/// The processes below `root` (its descendants, not `root` itself), read from `/proc`: `stat` for the parent, `status` for `NSpid` and
/// `Seccomp_filters`, `cmdline` for the arguments. A process that ends while it is read is left out. A process whose state cannot be read is an
/// error, and so are more than `MAX_PROCESSES` processes and arguments of more than `MAX_ARGS_BYTES`: the verification then fails closed.
/// `/proc/<pid>/root` is never read.
pub fn read_tree(root: i32) -> std::io::Result<Vec<Proc>> {
    use std::io::{Error, ErrorKind};
    let children = children()?;
    let mut seen = std::collections::HashSet::new();
    let mut below: Vec<(i32, i32)> = Vec::new();
    let mut frontier = vec![root];
    while let Some(up) = frontier.pop() {
        for pid in children.get(&up).into_iter().flatten() {
            if *pid != root && seen.insert(*pid) {
                below.push((*pid, up));
                frontier.push(*pid);
            }
        }
        if below.len() > MAX_PROCESSES {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("more than {MAX_PROCESSES} processes in the view"),
            ));
        }
    }
    let mut out = Vec::new();
    for (pid, ppid) in below {
        out.extend(read_proc(pid, ppid)?);
    }
    Ok(out)
}

/// The state of one running copy, for `inspect` (§9.10, the table of the lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    On,
    /// Some pages have the whole sandbox of the app, or all have a part of it (a filter and no namespace: Firefox without its namespaces).
    Partly,
    /// Pages without a sandbox, and no switch of the app that says so: also where Panpak started the app without it, because the system does not let it come on.
    NotOn,
    OffByApp,
    /// Started with "Start without protection": the stub put `mark` in the environment of the app.
    OffByYou,
    /// No page process now, or a state that is not "on" (the start lets only "on" and "off" run): no line is shown.
    Unknown,
}

/// The mark that the stub puts in the environment of the view when it starts an app without its own sandbox: the person chose so, or the system does not let it come on.
pub const MARK: &str = "PANPAK_OWN_SANDBOX";
pub const MARK_BY_YOU: &str = "off-by-you";
pub const MARK_NOT_HERE: &str = "not-here";
/// The same as `MARK_NOT_HERE`, when only the inner stub finds it: the name of the process that stays above the app (at most 15 characters). An app below it cannot change it.
pub const NAME_NOT_HERE: &str = "panpak-not-here";

/// What the pages of a running app have, for `inspect`. `main` is the first process of the view, which has what every process of the app has. A page is a process of the
/// profile, or a content process of Firefox (`-contentproc`, with its kind `tab` as the last argument).
fn pages_of(profile: &Profile, main: i32, procs: &[Proc]) -> Running {
    let Some(m) = procs.iter().find(|p| p.pid == main) else {
        return Running::Unknown;
    };
    let has = |p: &Proc, a: &str| p.args.iter().any(|x| x == a);
    let page = |p: &&Proc| {
        has(p, profile.pages.page)
            || has(p, "-contentproc") && p.args.last().is_some_and(|a| a == "tab")
    };
    let below = || procs.iter().filter(|p| p.pid != main);
    let (deeper, filtered) = (
        |p: &Proc| p.depth > m.depth,
        |p: &Proc| p.filters > m.filters,
    );
    let pages: Vec<&Proc> = below().filter(page).collect();
    let whole = pages.iter().filter(|p| deeper(p) && filtered(p)).count();
    if whole > 0 && whole == pages.len() {
        return Running::On;
    }
    if pages.iter().any(|p| deeper(p) || filtered(p)) {
        return Running::Partly;
    }
    // The switch: in the main process unless its arguments may hold the person's, or in a process that the engine started.
    let off = |p: &Proc| p.args.iter().any(|x| is_switch(x, profile.pages.off));
    let engine = |p: &Proc| p.args.iter().any(|a| a.starts_with("--type="));
    if !m.rewritten && off(m) || below().any(|p| engine(p) && off(p)) {
        Running::OffByApp
    } else if pages.is_empty() {
        Running::Unknown
    } else {
        Running::NotOn
    }
}

/// What the stub itself says of a copy that it started without the sandbox of the app: by the environment of the view, or by the name of the process above the app.
fn marked(vars: &[&[u8]], stat: &str) -> Option<Running> {
    let has = |v: &str| vars.contains(&format!("{MARK}={v}").as_bytes());
    if has(MARK_BY_YOU) {
        Some(Running::OffByYou)
    } else if has(MARK_NOT_HERE) || stat.contains(&format!("({NAME_NOT_HERE})")) {
        Some(Running::NotOn)
    } else {
        None
    }
}

/// The states of the running copies of the app `id` with the profile `profile`: one per copy. Each main process is found by the place of `main_of`
/// (process 2 of its view, child of the init, with a filter more than it) and by the environment that the stub gives the view (`PANPAK_APP_ID`, and
/// `mark` after "Start without protection"), read in the init: bwrap keeps the area of its environment as it was given, while Chromium rewrites
/// the area of its own for its process title (measured on 2026-12-14). Its view is read below the init. This is for `inspect` only.
/// Empty when no copy is open (or none can be read). Nothing is saved: the state is read each time.
pub fn running(profile: &Profile, id: &str) -> Vec<Running> {
    let want = format!("PANPAK_APP_ID={id}");
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    // `NSpid` and `Seccomp_filters` of a process.
    let ns = |pid: &str| -> Option<(Vec<i32>, u32)> {
        let st = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let field = |n: &str| st.lines().find_map(|l| l.strip_prefix(n)).map(str::trim);
        let nspid = field("NSpid:")?
            .split_whitespace()
            .map(|x| x.parse().ok())
            .collect::<Option<Vec<i32>>>()?;
        Some((nspid, field("Seccomp_filters:")?.parse().ok()?))
    };
    let mut out = Vec::new();
    for e in dir.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(ppid) = ppid_of(&stat) else {
            continue;
        };
        // The same rule as `main_of`: process 2 of a view, child of its init, with a filter more than it.
        let (Some((me, mf)), Some((up, uf))) = (ns(pid), ns(&ppid.to_string())) else {
            continue;
        };
        if me.last() != Some(&2) || up.last() != Some(&1) || me.len() != up.len() || mf <= uf {
            continue;
        }
        // A larger environment is not one that the stub gave (the line of that copy is left out).
        let Ok(env) = read_bounded(&format!("/proc/{ppid}/environ"), 1024 * 1024) else {
            continue;
        };
        let vars: Vec<&[u8]> = env.split(|b| *b == 0).collect();
        if !vars.contains(&want.as_bytes()) {
            continue;
        }
        if let Some(r) = marked(&vars, &stat) {
            out.push(r);
            continue;
        }
        let main: i32 = pid.parse().unwrap_or(0);
        out.push(read_tree(ppid).map_or(Running::Unknown, |t| pages_of(profile, main, &t)));
    }
    out
}

/// The states of the copies of an app that run outside the view (full access, PANPAK-FORMAT.md §3.1.14). `tree`: the files of the app. The main process of a copy is a program of
/// the tree, in the namespaces of this process, whose arguments have no `--type=` and which has a child that does. Only a process whose program is in the tree is read, and
/// what its engine started: a process that cannot be read elsewhere on the machine changes nothing. None for a copy that cannot be read.
pub fn running_outside(profile: &Profile, tree: &std::path::Path) -> Vec<Option<Running>> {
    // The kernel names a program by its real path: the home may be reached through a link.
    let tree = match tree.canonicalize() {
        Ok(t) => t,
        // No files of the app: nothing runs from them.
        Err(e) if gone(&e) => return Vec::new(),
        Err(_) => return vec![None],
    };
    let Ok(children) = children() else {
        return vec![None];
    };
    let Ok(Some(own)) = read_proc(std::process::id() as i32, 0) else {
        return vec![None];
    };
    let mut out = Vec::new();
    for pid in children.values().flatten() {
        let of_the_app = std::fs::read_link(format!("/proc/{pid}/exe"));
        if !of_the_app.is_ok_and(|exe| exe.starts_with(&tree)) {
            continue;
        }
        let state = match read_proc(*pid, 0) {
            Ok(Some(p)) if p.depth == own.depth && !of_engine(&p) => {
                engine_below(p, &children, read_proc)
                    .map(|procs| (procs.len() > 1).then(|| pages_of(profile, *pid, &procs)))
            }
            Ok(_) => Ok(None),
            Err(e) => Err(e),
        };
        match state {
            Ok(Some(s)) => out.push(Some(s)),
            Ok(None) => {}
            Err(_) => out.push(None),
        }
    }
    out
}

/// Whether the engine started this process: its kind is among its arguments.
fn of_engine(p: &Proc) -> bool {
    p.args.iter().any(|a| a.starts_with("--type="))
}

/// `main` and the processes of its engine: down only through them, so that what the person starts from the shell of a terminal, another browser too, is not taken for a page of it.
fn engine_below(
    main: Proc,
    children: &std::collections::HashMap<i32, Vec<i32>>,
    read: impl Fn(i32, i32) -> std::io::Result<Option<Proc>>,
) -> std::io::Result<Vec<Proc>> {
    let mut frontier = vec![main.pid];
    let mut seen = std::collections::HashSet::from([main.pid]);
    let mut out = vec![main];
    while let Some(up) = frontier.pop() {
        for pid in children.get(&up).into_iter().flatten() {
            if !seen.insert(*pid) {
                continue;
            }
            if seen.len() > MAX_PROCESSES {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            if let Some(p) = read(*pid, up)?.filter(of_engine) {
                frontier.push(*pid);
                out.push(p);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_outside_the_view_does_not_answer_for_what_its_shell_started() {
        let p = |pid, ppid, depth, filters, args: &[&str]| Proc {
            pid,
            ppid,
            depth,
            ns_pid: pid,
            filters,
            args: args.iter().map(|a| a.to_string()).collect(),
            rewritten: false,
        };
        let page = "--type=renderer";
        let states = |all: Vec<Proc>| {
            let mut children = std::collections::HashMap::<i32, Vec<i32>>::new();
            for q in &all {
                children.entry(q.ppid).or_default().push(q.pid);
            }
            let read = |pid, _| Ok(all.iter().find(|q| q.pid == pid).cloned());
            let procs = engine_below(all[0].clone(), &children, read).unwrap();
            pages_of(&CHROMIUM, all[0].pid, &procs)
        };
        // A terminal without the sandbox of its pages; from its shell a browser that has it.
        let open = vec![
            p(10, 1, 1, 0, &["/t/hyper"]),
            p(11, 10, 1, 0, &["/t/hyper", page, "--no-sandbox"]),
            p(12, 10, 1, 0, &["bash"]),
            p(13, 12, 1, 0, &["chrome"]),
            p(14, 13, 2, 2, &["chrome", page]),
        ];
        assert_eq!(states(open), Running::OffByApp);
        // The contrary: the terminal has it, and what its shell started turned it off.
        let closed = vec![
            p(10, 1, 1, 0, &["/t/wave"]),
            p(11, 10, 2, 0, &["/t/wave", "--type=zygote"]),
            p(15, 11, 2, 2, &["/t/wave", page]),
            p(12, 10, 1, 0, &["bash"]),
            p(13, 12, 1, 0, &["code", "--no-sandbox"]),
            p(14, 13, 1, 0, &["code", page, "--no-sandbox"]),
        ];
        assert_eq!(states(closed), Running::On);
        let unreadable = |_: i32, _: i32| Err(std::io::ErrorKind::InvalidData.into());
        let children = std::collections::HashMap::from([(10, vec![11])]);
        assert!(engine_below(p(10, 1, 1, 0, &["x"]), &children, unreadable).is_err());
    }

    #[test]
    fn a_web_engine_is_known_by_its_files_in_one_folder() {
        let has = |f: &[&str]| carries_engine(f.iter().map(std::path::Path::new));
        assert!(has(&[
            "a/icudtl.dat",
            "a/snapshot_blob.bin",
            "a/chrome_100_percent.pak"
        ]));
        assert!(!has(&[
            "a/icudtl.dat",
            "b/snapshot_blob.bin",
            "a/chrome_100_percent.pak"
        ]));
        assert!(!has(&["a/icudtl.dat", "a/snapshot_blob.bin", "a/app"]));
        assert!(
            has(&["usr/libexec/QtWebEngineProcess"])
                && has(&["x/resources/app.asar"])
                && has(&["x/libcef.so"])
        );
        assert!(!has(&["bin/alacritty", "share/icons/x.png"]));
    }

    #[test]
    fn what_the_stub_says_of_a_copy_comes_before_its_pages() {
        let env = |v: &str| format!("{MARK}={v}").into_bytes();
        let (you, here) = (env(MARK_BY_YOU), env(MARK_NOT_HERE));
        let id: &[u8] = b"PANPAK_APP_ID=org.example.a";
        assert_eq!(marked(&[id, &you], "2 (app) S 1"), Some(Running::OffByYou));
        assert_eq!(marked(&[id, &here], "2 (app) S 1"), Some(Running::NotOn));
        let named = format!("2 ({NAME_NOT_HERE}) S 1");
        assert_eq!(marked(&[id], &named), Some(Running::NotOn));
        assert_eq!(marked(&[id], "2 (app) S 1"), None);
    }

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
        assert!(PROFILES
            .iter()
            .all(|p| !p.pages.page.is_empty() && !p.pages.off.is_empty()));
        assert_eq!(profile(""), None);
    }

    /// A process of a made-up tree: the view is at depth 2 as the outer stub sees it (the host, the view).
    fn proc(pid: i32, ppid: i32, depth: usize, filters: u32, args: &[&str]) -> Proc {
        Proc {
            pid,
            ppid,
            depth,
            ns_pid: pid,
            filters,
            args: args.iter().map(|a| a.to_string()).collect(),
            rewritten: false,
        }
    }

    fn ns(mut p: Proc, n: i32) -> Proc {
        p.ns_pid = n;
        p
    }

    /// The tree of Brave in the view as measured on 2026-11-27 (docs/bench-data/0010/h1h2-20261127): the init of bwrap (process 1 of the view),
    /// the main process (process 2), the crash handler that a double fork left to the init, the zygotes (one level below, Panpak's filter
    /// only), the renderers (two levels below, Panpak's filter and Chromium's), a GPU process in the view. The numbers in the namespaces are
    /// those of `NSpid`; the host numbers are made up.
    fn chromium_tree() -> Vec<Proc> {
        vec![
            ns(proc(10, 9, 2, 0, &["bwrap"]), 1),
            ns(proc(11, 10, 2, 1, &["/t/brave"]), 2),
            ns(
                proc(
                    16,
                    10,
                    2,
                    1,
                    &["/t/chrome_crashpad_handler", "--monitor-self"],
                ),
                6,
            ),
            proc(
                12,
                11,
                2,
                1,
                &["/t/brave", "--type=zygote", "--no-zygote-sandbox"],
            ),
            ns(proc(13, 11, 3, 1, &["/t/brave", "--type=zygote"]), 1),
            ns(proc(15, 13, 3, 1, &["/t/brave", "--type=zygote"]), 3),
            ns(
                proc(100, 15, 4, 2, &["/t/brave", "--type=renderer", "--lang=en"]),
                1,
            ),
            ns(proc(101, 15, 4, 2, &["/t/brave", "--type=renderer"]), 1),
            proc(20, 11, 2, 2, &["/t/brave", "--type=gpu-process"]),
        ]
    }

    #[test]
    fn the_main_process_is_process_2_of_the_view() {
        let t = chromium_tree();
        // The crash handler, a filtered child of the unfiltered init, is not taken for it.
        assert_eq!(main_of(&t), Ok(Some(11)));
        // Before the inner stub installs the filter and becomes the app: none yet.
        let mut early = t.clone();
        early[1].filters = 0;
        assert_eq!(main_of(&early), Ok(None));
        assert_eq!(main_of(&[ns(proc(10, 9, 2, 0, &["bwrap"]), 1)]), Ok(None));
        // The outer stub under a filter of its own (a container): the baseline is the init's.
        let mut under: Vec<Proc> = t
            .iter()
            .cloned()
            .map(|mut p| {
                p.filters += 3;
                p
            })
            .collect();
        assert_eq!(main_of(&under), Ok(Some(11)));
        under[1].filters = under[0].filters;
        assert_eq!(
            main_of(&under),
            Ok(None),
            "no filter more than the init: not yet the app"
        );
        // Two inits at the top: cannot be placed.
        let mut two = t.clone();
        two.push(ns(proc(30, 9, 2, 0, &["bwrap"]), 1));
        assert_eq!(main_of(&two), Err(2));
    }

    #[test]
    fn chromium_with_its_sandbox_is_on_and_every_way_of_not_being_on_is_found() {
        let p = &CHROMIUM;
        let t = chromium_tree();
        assert_eq!(judge(p, 11, &t), Verdict::On);
        // Before any renderer: wait.
        let early: Vec<Proc> = t
            .iter()
            .filter(|x| !x.args.iter().any(|a| a == "--type=renderer"))
            .cloned()
            .collect();
        assert_eq!(judge(p, 11, &early), Verdict::Wait);
        // A renderer not in a PID namespace below the main process, or without its own filter: not on, naming it.
        let mut flat = t.clone();
        flat.iter_mut().find(|x| x.pid == 100).unwrap().depth = 2;
        assert!(matches!(judge(p, 11, &flat), Verdict::NotOn(w) if w.contains("100")));
        let mut bare = t.clone();
        bare.iter_mut().find(|x| x.pid == 101).unwrap().filters = 1;
        assert!(matches!(judge(p, 11, &bare), Verdict::NotOn(w) if w.contains("101")));
        // A sandboxed utility process below the view, as the zygote starts it (with Chromium's filter): it does not count against.
        let mut util = t.clone();
        util.push(ns(
            proc(
                43,
                15,
                4,
                2,
                &["/t/brave", "--type=utility", "--utility-sub-type=x"],
            ),
            1,
        ));
        assert_eq!(judge(p, 11, &util), Verdict::On);
        // The same without Chromium's filter: not on, naming it.
        let mut bare_util = t.clone();
        bare_util.push(ns(proc(44, 15, 4, 1, &["/t/brave", "--type=utility"]), 1));
        assert!(matches!(judge(p, 11, &bare_util), Verdict::NotOn(w) if w.contains("44")));
        // A process below the view that is neither a renderer, a sandboxed utility nor a zygote counts against.
        let mut odd = t.clone();
        odd.push(proc(40, 15, 3, 2, &["/t/brave", "--type=gpu-process"]));
        assert!(matches!(judge(p, 11, &odd), Verdict::NotOn(w) if w.contains("40")));
        // Other processes in the view itself are not looked at (a utility process, a helper the app runs).
        let mut busy = t.clone();
        busy.push(proc(41, 11, 2, 1, &["/t/brave", "--type=utility"]));
        busy.push(proc(42, 11, 2, 1, &["/usr/bin/xdg-open"]));
        assert_eq!(judge(p, 11, &busy), Verdict::On);
        // The app turned its own sandbox off, in the main process or in a renderer: no question.
        let mut off = t.clone();
        off.iter_mut()
            .find(|x| x.pid == 11)
            .unwrap()
            .args
            .push("--no-sandbox".into());
        assert_eq!(judge(p, 11, &off), Verdict::OffByApp);
        let mut page_off = early.clone();
        page_off.push(proc(
            102,
            11,
            2,
            1,
            &["/t/brave", "--type=renderer", "--no-sandbox"],
        ));
        assert_eq!(judge(p, 11, &page_off), Verdict::OffByApp);
        // One dash, or a value: Chromium reads them as the same switch.
        for spelling in ["-no-sandbox", "--no-sandbox=1", "-no-sandbox=x"] {
            let mut off = t.clone();
            off.iter_mut()
                .find(|x| x.pid == 11)
                .unwrap()
                .args
                .push(spelling.into());
            assert_eq!(judge(p, 11, &off), Verdict::OffByApp, "{spelling}");
        }
        assert!(!is_switch("--no-sandboxes", "--no-sandbox"));
        assert!(!is_switch("no-sandbox", "--no-sandbox"));
        // The main process is gone.
        assert!(matches!(judge(p, 99, &t), Verdict::NotOn(_)));
    }

    #[test]
    fn the_arguments_rewritten_into_one_string_are_split() {
        // As Chromium leaves them in its children (measured on 2026-12-14): one string, a NUL at the end.
        let (a, rewritten) =
            args_of(b"/t/brave --type=zygote --change-stack-guard-on-fork=enable\0");
        assert!(rewritten);
        assert_eq!(
            a,
            [
                "/t/brave",
                "--type=zygote",
                "--change-stack-guard-on-fork=enable"
            ]
        );
        // Arguments separated by NUL stay whole, spaces and all.
        let (a, rewritten) = args_of(b"sh\0-c\0sleep 30\0");
        assert!(!rewritten);
        assert_eq!(a, ["sh", "-c", "sleep 30"]);
        assert_eq!(
            args_of(b"/t/brave\0"),
            (vec!["/t/brave".to_string()], false)
        );
        let of = |b: &[u8]| {
            let (args, rewritten) = args_of(b);
            Proc {
                args,
                rewritten,
                ..proc(0, 0, 0, 0, &[])
            }
        };
        let t = vec![
            ns(proc(10, 9, 2, 0, &["bwrap"]), 1),
            ns(proc(11, 10, 2, 1, &["/t/brave"]), 2),
            ns(
                Proc {
                    pid: 13,
                    ppid: 11,
                    depth: 3,
                    filters: 1,
                    ..of(b"/t/brave --type=zygote\0")
                },
                1,
            ),
            ns(
                Proc {
                    pid: 100,
                    ppid: 13,
                    depth: 4,
                    filters: 2,
                    ..of(b"/t/brave --type=renderer --lang=en\0")
                },
                1,
            ),
        ];
        assert_eq!(judge(&CHROMIUM, 11, &t), Verdict::On);
        // A file of the person with " --no-sandbox" in its name: as a whole argument, or in a rewritten main process, it does not turn the
        // sandbox off.
        let mut named = t.clone();
        named[1].args.push("/home/u/a --no-sandbox b.html".into());
        assert_eq!(judge(&CHROMIUM, 11, &named), Verdict::On);
        let mut rewritten_main = t.clone();
        rewritten_main[1] = Proc {
            pid: 11,
            ppid: 10,
            depth: 2,
            filters: 1,
            ..of(b"/t/brave /home/u/a --no-sandbox b.html\0")
        };
        let rewritten_main = rewritten_main
            .into_iter()
            .map(|p| if p.pid == 11 { ns(p, 2) } else { p })
            .collect::<Vec<_>>();
        assert_eq!(judge(&CHROMIUM, 11, &rewritten_main), Verdict::On);
        // The switch in a page still counts, rewritten or not.
        let mut off = t.clone();
        off[3] = Proc {
            pid: 100,
            ppid: 13,
            depth: 4,
            filters: 2,
            ..of(b"/t/brave --type=renderer --no-sandbox\0")
        };
        let off = off
            .into_iter()
            .map(|p| if p.pid == 100 { ns(p, 1) } else { p })
            .collect::<Vec<_>>();
        assert_eq!(judge(&CHROMIUM, 11, &off), Verdict::OffByApp);
    }

    #[test]
    fn what_the_app_writes_in_proc_is_read_with_a_bound() {
        // A name with ')' and spaces does not move the parent.
        assert_eq!(ppid_of("12 (a) S 99 (b) S 7 12 12 0"), Some(7));
        assert_eq!(ppid_of("12 (sh) S 1 12"), Some(1));
        assert_eq!(ppid_of("12 (sh"), None);
        let dir = std::env::temp_dir().join(format!("panpak-bounded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("args");
        std::fs::write(&f, vec![b'a'; 10]).unwrap();
        let path = f.to_str().unwrap();
        assert_eq!(read_bounded(path, 10).unwrap().len(), 10);
        let e = read_bounded(path, 9).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        let _ = std::fs::remove_file(&f);
        let _ = std::fs::remove_dir(&dir);
    }

    /// The app of the view of `start_in_view`: run by `bwrap` as process 2 (this test binary, with `PANPAK_TEST_APP=1`), it installs Panpak's
    /// filter itself, as the inner stub does, and becomes `sleep`.
    #[test]
    #[ignore = "run only by the test of the running copies, inside a view"]
    fn app_in_view() {
        use std::os::unix::process::CommandExt;
        if std::env::var_os("PANPAK_TEST_APP").is_none_or(|v| v != "1") {
            return;
        }
        crate::seccomp::install_for(false, true, None).unwrap();
        let e = std::process::Command::new("sleep").arg("30").exec();
        panic!("exec: {e}");
    }

    /// A real view: `bwrap` with its init, and the app as process 2 with a filter that it installs itself (`app_in_view`), as the stub's view
    /// has. The environment is given to bwrap, as the stub gives it; with `inner_only`, only to the app (`--setenv`), so the init does not have
    /// it. None when this system cannot make one (the test then checks only that a filtered process outside a view is never a copy).
    fn start_in_view(id: &str, marked: bool, inner_only: bool) -> Option<std::process::Child> {
        if !matches!(crate::view_status_fresh(), crate::ViewStatus::Usable) {
            return None;
        }
        let me = std::env::current_exe().unwrap();
        let mut c = crate::bwrap_command().unwrap();
        c.args([
            "--die-with-parent",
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
        .args(["--setenv", "PANPAK_TEST_APP", "1"]);
        if inner_only {
            c.args(["--setenv", "PANPAK_APP_ID", id]);
        } else {
            c.env("PANPAK_APP_ID", id);
        }
        if marked {
            c.env("PANPAK_OWN_SANDBOX", "off-by-you");
        }
        c.arg("--").arg(me).args([
            "--exact",
            "inner_sandbox::tests::app_in_view",
            "--ignored",
            "--test-threads=1",
        ]);
        c.stdout(std::process::Stdio::null());
        Some(c.spawn().unwrap())
    }

    #[test]
    fn the_running_copies_are_found_by_their_place_in_the_view() {
        use std::os::unix::process::CommandExt;
        let id = format!("org.panpak.test-running-{}", std::process::id());
        // A filtered process with the environment of the app, outside a view: not a copy (it is not process 2 of a view).
        let prog = crate::seccomp::build_for(false, true, None).unwrap();
        let mut outside = std::process::Command::new("sleep");
        outside.arg("30").env("PANPAK_APP_ID", &id);
        // SAFETY: after the fork the child only calls prctl and seccomp on a program built before it (no allocation).
        unsafe {
            outside.pre_exec(move || {
                crate::seccomp::install_program(&prog).map_err(|_| std::io::Error::other("seccomp"))
            });
        }
        let mut outside = outside.spawn().unwrap();
        let alone = running(&CHROMIUM, &id);
        let on = start_in_view(&id, false, false);
        let off = start_in_view(&id, true, false);
        // The id only in the environment of the app (as when the init does not have it): not a copy. Chromium rewrites the area of its own
        // environment, so the id is read in the init.
        let inner = start_in_view(&id, false, true);
        let mut found = Vec::new();
        if on.is_some() {
            // The view takes a moment to start the app.
            // Up to 10 s: a loaded machine takes a while to start the test binary in the view.
            for _ in 0..500 {
                found = running(&CHROMIUM, &id);
                if found.len() == 2 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // The copy with the id only in the app may start after the other two: read again once it has had the time to.
            std::thread::sleep(std::time::Duration::from_millis(500));
            found = running(&CHROMIUM, &id);
        }
        let _ = outside.kill();
        let _ = outside.wait();
        for mut c in [on, off, inner].into_iter().flatten() {
            let _ = c.kill();
            let _ = c.wait();
        }
        assert_eq!(alone, []);
        if found.is_empty() {
            crate::skip::here("no isolated view here: only the process outside a view was checked");
            return;
        }
        found.sort_by_key(|r| *r as u8);
        // No page process: the state is not on, and has no line; the copy started without protection has its mark.
        assert_eq!(found, [Running::OffByYou, Running::Unknown]);
        assert_eq!(running(&CHROMIUM, "org.panpak.no-such-app"), []);
    }

    #[test]
    fn the_pages_of_a_running_app_have_all_of_their_sandbox_a_part_or_none() {
        let p = |pid, depth, filters, args: &str| Proc {
            pid,
            ppid: 1,
            depth,
            ns_pid: pid,
            filters,
            args: args.split(' ').map(String::from).collect(),
            rewritten: false,
        };
        let main = |args: &str| p(2, 2, 1, args);
        let whole = || p(5, 4, 2, "app --type=renderer");
        let bare = || p(6, 2, 1, "app --type=renderer");
        let told = || p(7, 2, 1, "app --type=zygote --no-sandbox");
        let tab = |filters| p(8, 2, filters, "zen -contentproc {1} tab");
        for (procs, want) in [
            (vec![main("app"), whole()], Running::On),
            (vec![main("app"), whole(), bare()], Running::Partly),
            (vec![main("app"), whole(), bare(), told()], Running::Partly),
            (vec![main("app"), bare()], Running::NotOn),
            (vec![main("app"), bare(), told()], Running::OffByApp),
            (vec![main("app --no-sandbox"), bare()], Running::OffByApp),
            (vec![main("app"), told()], Running::OffByApp),
            (vec![main("app")], Running::Unknown),
            // Firefox without its namespaces: a filter of its own in each page.
            (vec![main("zen"), tab(2), tab(2)], Running::Partly),
            (vec![main("zen"), tab(1)], Running::NotOn),
            (
                vec![main("zen"), p(9, 2, 1, "zen -contentproc {1} rdd")],
                Running::Unknown,
            ),
        ] {
            assert_eq!(pages_of(&CHROMIUM, 2, &procs), want, "{procs:?}");
        }
        assert_eq!(pages_of(&CHROMIUM, 3, &[main("app")]), Running::Unknown);
    }

    #[test]
    fn the_tree_of_a_real_child_is_read_from_proc() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 30", "sh", "--type=renderer"])
            .spawn()
            .unwrap();
        let me = std::process::id() as i32;
        let found = read_tree(me);
        let _ = child.kill();
        let _ = child.wait();
        let t = found.unwrap();
        let c = t
            .iter()
            .find(|p| p.pid == child.id() as i32)
            .expect("the child is below this process");
        assert_eq!(c.ppid, me);
        assert!(c.depth >= 1);
        assert_eq!(c.args, ["sh", "-c", "sleep 30", "sh", "--type=renderer"]);
        assert!(
            t.iter().all(|p| p.pid != me),
            "the root itself is not in the list"
        );
    }
}
