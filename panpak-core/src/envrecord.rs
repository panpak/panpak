// SPDX-License-Identifier: MIT OR Apache-2.0
//! The environment that the start script of an app (the `AppRun` of an AppImage) prepares, recorded once and used at the next starts. PANPAK-FORMAT.md §7.5.
//!
//! At the first start of a version whose entry is a script, the runtime runs the script once in the isolated view of the app with the stub mounted over
//! every program of the tree (the `program` lines of `.panpak/modules`). The script ends by running one of them: that copy of the stub (the recorder) writes
//! what it was given (the program, its arguments, its environment) on a pipe and ends. The outer stub validates it here and keeps the result in the store;
//! the next starts run the program directly with that environment, without the script. What the recorder writes comes from code of the app: it is untrusted,
//! and a record is taken whole or not at all.
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
};

/// The variable that names, in the probe, the descriptor the recorder writes on.
pub const RECORD_FD_VAR: &str = "PANPAK_ENV_RECORD_FD";
/// The version of the record file; another version is not used (the script runs, and a new probe writes the file again).
/// 2: the names the runtime sets are never taken and the lists it extends take only folders of the tree in front (a record of version 1, made before by a
/// build of main, could hold `QT_QPA_PLATFORMTHEME` or a replaced `PATH`: it is not used, and the next start probes again).
/// 3: a variable with a path outside the tree is left out alone, where it used to refuse the whole record (a refused record of version 2 stopped the
/// probes: the next start probes again).
pub const RECORD_VERSION: u32 = 3;
/// The most bytes the outer stub reads from the recorder, and keeps in a record file.
pub const MAX_OBSERVED: usize = 1 << 20;
/// The most programs the recorder may report in one probe: a frame more than one is already a refusal.
const MAX_FRAMES: usize = 8;
/// The most variables, and the longest value, a record takes.
const MAX_VARS: usize = 512;
const MAX_VALUE: usize = 32 * 1024;
const MAGIC: &[u8; 8] = b"PPENVR01";
/// What the inner stub of the probe writes on the descriptor just before it runs the start script: the view was made. Without it, the probe failed
/// before any code of the app ran (bubblewrap, the view), a fault of the machine and not a refusal.
pub const START_MARK: &[u8; 8] = b"PPENVS01";
/// How many probes in a row may fail for a fault of the machine (no view, the time limit) before no new one is made for this version.
pub const MAX_FAILURES: u32 = 3;

/// The names the runtime gives the app a value of its own for (PANPAK-FORMAT.md §9.1 and §9.5): the private folders, the buses and the agents it gives or
/// takes away, the portal switches of the toolkits (`GTK_USE_PORTAL`, `QT_QPA_PLATFORMTHEME`), `GIO_USE_VFS` (§3.1.5), `GTK_THEME`, the opener (`BROWSER`)
/// and the folder of the compiled Python files (`PYTHONPYCACHEPREFIX`, §7.6).
/// A script that changes one of them would override the runtime at every start with the record, so none is ever taken from it. The stub's own sources are
/// checked against this table (`panpak-stub`, `every_name_the_stub_sets_is_never_recorded`): a name the stub starts to set fails that test until it is here
/// or in `EXTENDED_BY_RUNTIME`.
pub const SET_BY_RUNTIME: &[&str] = &[
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_DIRS",
    "TMPDIR",
    "SQLITE_TMPDIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_SYSTEM_BUS_ADDRESS",
    "AT_SPI_BUS_ADDRESS",
    "SSH_AUTH_SOCK",
    "GPG_AGENT_INFO",
    "SSH_AGENT_PID",
    "BROWSER",
    "GTK_USE_PORTAL",
    "IBUS_USE_PORTAL",
    "QT_QPA_PLATFORMTHEME",
    "GIO_USE_VFS",
    "GTK_THEME",
    "CUPS_SERVER",
    "PULSE_SERVER",
    "PYTHONPYCACHEPREFIX",
];
/// The lists the runtime extends with a folder of its own (`PATH`: the opener's `xdg-open`; `XDG_DATA_DIRS`: the shared and private data folders). A script
/// may only put folders of the tree in front of them (the `front` of a record); any other change refuses the record.
pub const EXTENDED_BY_RUNTIME: &[&str] = &["PATH", "XDG_DATA_DIRS"];
/// Names that are never taken from the script: those of `SET_BY_RUNTIME`, the library path and everything the loader reads (`LD_*`), the variables of
/// Panpak, the ways to the session that the runtime leaves as they are (the display, the X authority), the ones the AppImage runtime gives (`OWD`,
/// `APPIMAGE`, `ARGV0`: of the launcher, not of the app) and the shell's own bookkeeping.
pub const NEVER: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XAUTHORITY",
    "OWD",
    "APPIMAGE",
    "ARGV0",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
];
const NEVER_PREFIXES: &[&str] = &["LD_", "PANPAK_"];

/// Is this name one that is never recorded?
pub fn never_recorded(name: &str) -> bool {
    SET_BY_RUNTIME.contains(&name)
        || NEVER.contains(&name)
        || NEVER_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// What one copy of the recorder saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    /// `/proc/self/exe`: the file of the tree that was run.
    pub exe: Vec<u8>,
    /// `argv[0]`, as the script gave it.
    pub argv0: Vec<u8>,
    pub args: Vec<Vec<u8>>,
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
}

fn put(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

/// The frame the recorder writes: the magic, then fields with a 32-bit length each (exe, argv0, the number of arguments and the arguments, the number of
/// variables and each name and value).
pub fn encode(o: &Observed) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    put(&mut out, &o.exe);
    put(&mut out, &o.argv0);
    out.extend_from_slice(&(o.args.len() as u32).to_le_bytes());
    for a in &o.args {
        put(&mut out, a);
    }
    out.extend_from_slice(&(o.env.len() as u32).to_le_bytes());
    for (k, v) in &o.env {
        put(&mut out, k);
        put(&mut out, v);
    }
    out
}

/// Split what the probe read into the start mark (was the start script run?) and the frames of the recorder after it.
pub fn split_start(data: &[u8]) -> (bool, &[u8]) {
    match data.strip_prefix(START_MARK.as_slice()) {
        Some(rest) => (true, rest),
        None => (false, data),
    }
}

/// The frames of `data`, strictly: a damaged or oversized stream is an error (no record).
pub fn decode(data: &[u8]) -> Result<Vec<Observed>, String> {
    if data.len() > MAX_OBSERVED {
        return Err("the recorder wrote more than 1 MiB".into());
    }
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
        let end = at
            .checked_add(n)
            .filter(|&e| e <= data.len())
            .ok_or("the record of the start is cut short")?;
        let s = &data[*at..end];
        *at = end;
        Ok(s)
    };
    let num = |at: &mut usize| -> Result<usize, String> {
        Ok(u32::from_le_bytes(take(at, 4)?.try_into().expect("4 bytes")) as usize)
    };
    let mut frames = Vec::new();
    while at < data.len() {
        if frames.len() == MAX_FRAMES {
            return Err("the recorder ran too many times".into());
        }
        if take(&mut at, MAGIC.len())? != MAGIC {
            return Err(
                "the record of the start does not begin with the mark of the recorder".into(),
            );
        }
        let field = |at: &mut usize| -> Result<Vec<u8>, String> {
            let n = num(at)?;
            Ok(take(at, n)?.to_vec())
        };
        let exe = field(&mut at)?;
        let argv0 = field(&mut at)?;
        let n = num(&mut at)?;
        if n > 4096 {
            return Err("too many arguments".into());
        }
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            args.push(field(&mut at)?);
        }
        let n = num(&mut at)?;
        if n > 4096 {
            return Err("too many variables".into());
        }
        let mut env = Vec::with_capacity(n);
        for _ in 0..n {
            let k = field(&mut at)?;
            let v = field(&mut at)?;
            env.push((k, v));
        }
        frames.push(Observed {
            exe,
            argv0,
            args,
            env,
        });
    }
    Ok(frames)
}

/// Why a probe gave no record: what is said in the log and in `doctor --details` (the variable and the value that refused it, when there is one).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Refusal {
    pub reason: String,
    pub var: Option<String>,
    pub value: Option<String>,
}

impl Refusal {
    fn new(reason: impl Into<String>) -> Refusal {
        Refusal {
            reason: reason.into(),
            var: None,
            value: None,
        }
    }
    fn at(reason: impl Into<String>, var: &str, value: &str) -> Refusal {
        Refusal {
            reason: reason.into(),
            var: Some(shown(var)),
            value: Some(shown(value)),
        }
    }
}

/// A text of the app, as it may be shown: no control character, at most 200 characters.
pub fn shown(s: &str) -> String {
    let mut t: String = s
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(200)
        .collect();
    if s.chars().count() > 200 {
        t.push_str("...");
    }
    t
}

/// The environment taken from the script, to be used at the next starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Accepted {
    /// The program to run, relative to the tree: the name the script used when it leads to the same file, else the file itself.
    pub program: String,
    /// The arguments the script put before the ones it was given.
    pub args_prefix: Vec<String>,
    /// Variables set to a value.
    pub set: BTreeMap<String, String>,
    /// Variables whose value gets these entries in front (joined with `:`), the rest being the value of the start.
    pub front: BTreeMap<String, Vec<String>>,
    /// Variables the script removed.
    pub remove: Vec<String>,
    /// Variables the script set to a value with a path outside the tree: not taken, each with the entry that is outside (PANPAK-FORMAT.md §7.5). The
    /// start says them every time, so that a change of behaviour is never silent.
    #[serde(default)]
    pub left_out: Vec<(String, String)>,
}

/// Is `p` a path inside `tree`, with a `..` taken when it stays in the tree (PANPAK-FORMAT.md §7.5)? Absolute, no empty name and no `.`; a `..` steps
/// back over a name below the tree, and that name and every name before it below the tree is a folder of the copy of the tree at `real` and not a link,
/// so the kernel goes where the path, normalized, says (ScreenCloud 1.6: `PYTHONHOME=<tree>/usr/local/bin/..`). The normalized path is the tree or below
/// it, and no `..` steps out of the tree on the way. The tree is read-only once installed, so the answer holds at later starts.
pub fn path_in_tree_at(p: &str, tree: &Path, real: &Path) -> bool {
    let Some(r) = p.strip_prefix('/') else {
        return false;
    };
    let names: Vec<&str> = r.strip_suffix('/').unwrap_or(r).split('/').collect();
    if !names.contains(&"..") {
        return path_in_tree(p, tree);
    }
    if names.iter().any(|c| c.is_empty() || *c == ".") || p.chars().any(char::is_control) {
        return false;
    }
    let base: Vec<&str> = tree
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => n.to_str(),
            _ => None,
        })
        .collect();
    if tree
        .components()
        .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return false;
    }
    let mut stack: Vec<&str> = Vec::new();
    for c in names {
        if c != ".." {
            stack.push(c);
            continue;
        }
        // Only a name below the tree is stepped back over, and the names below the tree up to it are folders, not links.
        if stack.len() <= base.len() || stack[..base.len()] != base[..] {
            return false;
        }
        let mut at = real.to_path_buf();
        for n in &stack[base.len()..] {
            at.push(n);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.is_dir() => {}
                _ => return false,
            }
        }
        stack.pop();
    }
    stack.len() >= base.len() && stack[..base.len()] == base[..]
}

/// Is `p` a path inside `tree`: absolute, with plain names only (no `.`, no `..`), and the tree or below it?
pub fn path_in_tree(p: &str, tree: &Path) -> bool {
    // The text itself, not `Path::components`, which drops a `.` in the middle: every name between the slashes is a plain one (a slash at the end is allowed).
    let plain = p.strip_prefix('/').is_some_and(|r| {
        r.strip_suffix('/')
            .unwrap_or(r)
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
    });
    let path = Path::new(p);
    plain
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
        && path.starts_with(tree)
}

/// One entry of a value: a path must be inside the tree; a plain word (no `/`) is taken as it is. `G_RESOURCE_OVERLAYS` has the documented form
/// `<resource path>=<folder>` for each entry of its list: the resource path names no file (it is the name of a resource inside the program), so only the
/// folder is a path. Each entry is checked, the separators too: no empty entry, exactly one `=`, a resource path that begins with `/` and has no control
/// character (only letters, digits and `/._-`, no `..`), and a folder of the tree.
fn entry_ok(name: &str, e: &str, tree: &Path, real: &Path) -> bool {
    if name == "G_RESOURCE_OVERLAYS" {
        return overlay_ok(e, tree);
    }
    if e.contains('/') {
        return path_in_tree_at(e, tree, real);
    }
    true
}

/// One entry of `G_RESOURCE_OVERLAYS` (see `entry_ok`).
fn overlay_ok(e: &str, tree: &Path) -> bool {
    let mut parts = e.split('=');
    let (Some(res), Some(dir), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let res_ok = res.len() > 1
        && res.starts_with('/')
        && !res.chars().any(char::is_control)
        && res
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && !res.split('/').any(|c| c == "..");
    res_ok && path_in_tree(dir, tree)
}

/// Validate what the probe saw. `start` is the environment the script was started with, `launch_args` the arguments it was given (the fixed ones of the
/// manifest), `programs` the programs of the tree (relative paths), `tree` the root of the tree as the view showed it, which is also where the host
/// has it. All or nothing.
pub fn validate(
    frames: &[Observed],
    start: &BTreeMap<String, String>,
    launch_args: &[String],
    programs: &BTreeSet<String>,
    tree: &Path,
) -> Result<Accepted, Refusal> {
    validate_seen(frames, start, launch_args, programs, tree, tree)
}

/// `validate`, when the view showed the tree at `tree` and the host has it at `real` (the view mounts it below the folder of the mounts of the home):
/// the paths are compared with `tree`, and the files are read at `real`.
pub fn validate_seen(
    frames: &[Observed],
    start: &BTreeMap<String, String>,
    launch_args: &[String],
    programs: &BTreeSet<String>,
    tree: &Path,
    real: &Path,
) -> Result<Accepted, Refusal> {
    let o = match frames {
        [] => return Err(Refusal::new("the start script ran no program of the app")),
        [o] => o,
        more => {
            return Err(Refusal::new(format!(
                "the start script ran {} programs of the app, not one",
                more.len()
            )))
        }
    };
    let text = |b: &[u8], what: &str| {
        String::from_utf8(b.to_vec()).map_err(|_| Refusal::new(format!("{what} is not UTF-8")))
    };
    let exe = text(&o.exe, "the path of the program")?;
    let tree_text = tree
        .to_str()
        .ok_or_else(|| Refusal::new("the path of the tree is not UTF-8"))?;
    let rel_of = |p: &str| {
        p.strip_prefix(tree_text)
            .and_then(|r| r.strip_prefix('/'))
            .map(str::to_string)
    };
    let exe_rel = match rel_of(&exe) {
        Some(r) if path_in_tree(&exe, tree) && programs.contains(&r) => r,
        _ => {
            return Err(Refusal::at(
                "the start script ran a program that is not one of the programs of the app",
                "program",
                &exe,
            ))
        }
    };
    // The name the script ran it by (often a link of the tree, as `org.gimp.GIMP.Stable`): kept when it is a path of the tree that leads to the same file.
    let argv0 = text(&o.argv0, "the name of the program")?;
    // Both resolved through the tree (`treefs`): a name that leads out of the tree is not the same file.
    let tree_fs = crate::treefs::Tree::open(real).ok();
    let same_file = |a: &str| {
        let Some(t) = &tree_fs else { return false };
        let real = |p: &str| rel_of(p).and_then(|r| t.real_path(Path::new(&r)).ok());
        real(a).zip(real(&exe)).is_some_and(|(x, y)| x == y)
    };
    let program = match rel_of(&argv0) {
        Some(r) if path_in_tree(&argv0, tree) && same_file(&argv0) => r,
        _ => exe_rel,
    };
    // Arguments: the script may put some in front of the ones it was given; a path among them must be inside the tree.
    let args = o
        .args
        .iter()
        .map(|a| text(a, "an argument"))
        .collect::<Result<Vec<_>, _>>()?;
    if args.len() < launch_args.len() || args[args.len() - launch_args.len()..] != *launch_args {
        return Err(Refusal::new(
            "the start script did not pass on the arguments it was given",
        ));
    }
    let args_prefix = args[..args.len() - launch_args.len()].to_vec();
    for a in &args_prefix {
        if a.chars().any(char::is_control) || (a.contains('/') && !path_in_tree(a, tree)) {
            return Err(Refusal::at(
                "the start script added an argument with a path outside the tree",
                "argument",
                a,
            ));
        }
    }
    // The environment.
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in &o.env {
        let (k, v) = (
            text(k, "a variable name")?,
            text(v, "the value of a variable")?,
        );
        seen.insert(k, v);
    }
    if seen.len() > MAX_VARS {
        return Err(Refusal::new("the start script made too many variables"));
    }
    let mut acc = Accepted {
        program,
        args_prefix,
        ..Accepted::default()
    };
    let names: BTreeSet<&String> = seen.keys().chain(start.keys()).collect();
    for name in names {
        if never_recorded(name) {
            continue;
        }
        let ok_name = !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !name.as_bytes()[0].is_ascii_digit();
        let (was, now) = (start.get(name), seen.get(name));
        match (was, now) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(_), None) => {
                if EXTENDED_BY_RUNTIME.contains(&name.as_str()) {
                    return Err(Refusal {
                        reason: format!(
                            "the start script removed {name}, which the runtime gives the app"
                        ),
                        var: Some(name.clone()),
                        value: None,
                    });
                }
                acc.remove.push(name.clone());
                continue;
            }
            (_, None) => continue,
            (_, Some(b)) => {
                if !ok_name {
                    return Err(Refusal::at(
                        "a variable name is not of letters, digits and _",
                        name,
                        b,
                    ));
                }
                if b.len() > MAX_VALUE || b.chars().any(char::is_control) {
                    return Err(Refusal::at(
                        "a value is too long or has a control character",
                        name,
                        b,
                    ));
                }
                if name == "APPDIR" {
                    // Read by the RAW plug-ins of GIMP and by gimptool: taken only as the root of the tree itself.
                    if b.trim_end_matches('/') != tree_text {
                        return Err(Refusal::at("APPDIR is not the root of the tree", name, b));
                    }
                    acc.set.insert(name.clone(), b.clone());
                    continue;
                }
                let added = match was.filter(|a| !a.is_empty()) {
                    Some(a) if b.len() > a.len() && b.ends_with(&format!(":{a}")) => {
                        Some(&b[..b.len() - a.len() - 1])
                    }
                    _ => None,
                };
                match added {
                    Some(p) => {
                        let entries: Vec<String> = p.split(':').map(str::to_string).collect();
                        // An entry of the lists the runtime extends must be a folder of the tree, never a word or an empty entry (in PATH an empty entry is the
                        // working folder, and with a record the program starts in the folder of the person).
                        let extended = EXTENDED_BY_RUNTIME.contains(&name.as_str());
                        // Another variable with an entry outside the tree in front (`PYTHONPATH=/usr/lib/python3:$PYTHONPATH`) is left out alone, as a
                        // value that replaces the start value (below).
                        if !extended && name != "G_RESOURCE_OVERLAYS" {
                            if let Some(e) = entries.iter().find(|e| !entry_ok(name, e, tree, real))
                            {
                                acc.left_out.push((name.clone(), e.to_string()));
                                continue;
                            }
                        }
                        if let Some(e) = entries.iter().find(|e| {
                            !entry_ok(name, e, tree, real)
                                || (extended && (e.is_empty() || !path_in_tree_at(e, tree, real)))
                        }) {
                            return Err(Refusal::at(
                                format!(
                                    "an entry put in front of {name} is not a path of the tree"
                                ),
                                name,
                                e,
                            ));
                        }
                        acc.front.insert(name.clone(), entries);
                    }
                    None if EXTENDED_BY_RUNTIME.contains(&name.as_str()) => {
                        return Err(Refusal::at(format!("the start script replaced {name}, which the runtime extends: only folders of the tree put in front are taken"), name, b));
                    }
                    None => {
                        if let Some(e) = b.split(':').find(|e| !entry_ok(name, e, tree, real)) {
                            // `G_RESOURCE_OVERLAYS` has a form of its own: an entry that breaks it refuses the record, as before.
                            if name == "G_RESOURCE_OVERLAYS" {
                                return Err(Refusal::at(
                                    format!("the value of {name} has a path outside the tree"),
                                    name,
                                    e,
                                ));
                            }
                            // Any other value with a path outside the tree (`FONTCONFIG_FILE=/etc/fonts/fonts.conf`) is left out alone; the rest of the
                            // record is taken.
                            acc.left_out.push((name.clone(), e.to_string()));
                            continue;
                        }
                        acc.set.insert(name.clone(), b.clone());
                    }
                }
            }
        }
    }
    Ok(acc)
}

/// The bounds of the library check: the most files it reads (the program and the libraries of the tree it loads), the most folders of the script's path,
/// the most lookups in all, the longest time, and the largest file whose bytes it compares. Past one of them the record is not taken.
const MAX_CHECKED: usize = 4096;
const MAX_SCRIPT_DIRS: usize = 64;
const MAX_LOOKUPS: usize = 200_000;
const MAX_CHECK_TIME: std::time::Duration = std::time::Duration::from_secs(5);
const MAX_COMPARED: u64 = 256 << 20;

/// The library path the start script set, when it set one: its value of `LD_LIBRARY_PATH` when that is not empty and not the value it was started with.
pub fn script_library_path(o: &Observed, start: &BTreeMap<String, String>) -> Option<String> {
    let v = o
        .env
        .iter()
        .find(|(k, _)| k == b"LD_LIBRARY_PATH")
        .and_then(|(_, v)| String::from_utf8(v.clone()).ok())?;
    (!v.is_empty() && start.get("LD_LIBRARY_PATH") != Some(&v)).then_some(v)
}

/// Where the check looks: the files of the tree through `treefs` (never out of the tree), the farm and the rest as usual.
struct Places {
    tree: crate::treefs::Tree,
}

impl Places {
    /// The real path of `p` (every link resolved), or `None` when it cannot be resolved. A path below the tree is resolved through the tree; a path
    /// outside it (the farm) is resolved one link at a time, and from the moment it reaches the tree, through the tree.
    fn real(&self, p: &Path) -> Option<PathBuf> {
        let in_tree = |p: &Path| {
            self.tree.below(p).map(|rel| {
                self.tree
                    .real_path(rel)
                    .ok()
                    .map(|r| self.tree.root().join(r))
            })
        };
        let mut p = p.to_path_buf();
        for _ in 0..40 {
            if let Some(r) = in_tree(&p) {
                return r;
            }
            let here = std::fs::canonicalize(p.parent()?)
                .ok()?
                .join(p.file_name()?);
            if let Some(r) = in_tree(&here) {
                return r;
            }
            match std::fs::symlink_metadata(&here) {
                Ok(m) if m.file_type().is_symlink() => {
                    let target = std::fs::read_link(&here).ok()?;
                    p = here.parent()?.join(target);
                }
                Ok(_) => return Some(here),
                Err(_) => return None,
            }
        }
        None
    }

    fn metadata(&self, p: &Path) -> std::io::Result<std::fs::Metadata> {
        match self.tree.below(p) {
            Some(rel) => self.tree.metadata(rel),
            None => std::fs::metadata(p),
        }
    }

    fn open(&self, p: &Path) -> std::io::Result<std::fs::File> {
        match self.tree.below(p) {
            Some(rel) => self.tree.open_file(rel),
            None => std::fs::File::open(p),
        }
    }
}

/// The folders of a list of the loader (`DT_RPATH`, `DT_RUNPATH`, `LD_LIBRARY_PATH`), with `$ORIGIN` replaced by `origin`, that are folders of the tree (by
/// their real path). An entry that is not absolute after that, that holds another dynamic string (`$LIB`, `$PLATFORM`), or that leads outside the tree is
/// left out: the check reads nothing of the host but the farm, and does not guess where such an entry leads.
fn loader_dirs<'a>(
    places: &Places,
    list: impl IntoIterator<Item = &'a str>,
    origin: &Path,
) -> Vec<PathBuf> {
    let o = origin.to_string_lossy();
    list.into_iter()
        .map(|d| d.replace("${ORIGIN}", &o).replace("$ORIGIN", &o))
        .filter(|d| d.starts_with('/') && !d.contains('$'))
        .filter_map(|d| places.real(Path::new(&d)))
        .filter(|d| d.starts_with(places.tree.root()))
        .collect()
}

/// The work done so far, against the bounds.
struct Budget {
    lookups: usize,
    began: std::time::Instant,
}

impl Budget {
    fn spend(&mut self, n: usize) -> Result<(), Refusal> {
        self.lookups += n;
        if self.lookups > MAX_LOOKUPS || self.began.elapsed() > MAX_CHECK_TIME {
            return Err(Refusal::new("the libraries of the program are too many to check without LD_LIBRARY_PATH of the start script"));
        }
        Ok(())
    }
}

/// Where the loader finds `name` among `dirs`: the first folder that has it.
fn first_in(
    places: &Places,
    dirs: &[PathBuf],
    name: &str,
    budget: &mut Budget,
) -> Result<Option<PathBuf>, Refusal> {
    for d in dirs {
        budget.spend(1)?;
        let p = d.join(name);
        if places.metadata(&p).is_ok_and(|m| m.is_file()) {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Are two files of the tree the same library: the same file, or files with the same bytes (compared piece by piece, up to `MAX_COMPARED`)?
fn same_library(places: &Places, a: &Path, b: &Path) -> bool {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let (Ok(x), Ok(y)) = (places.metadata(a), places.metadata(b)) else {
        return false;
    };
    if x.dev() == y.dev() && x.ino() == y.ino() {
        return true;
    }
    if !x.is_file() || !y.is_file() || x.len() != y.len() || x.len() > MAX_COMPARED {
        return false;
    }
    let (Ok(mut f), Ok(mut g)) = (places.open(a), places.open(b)) else {
        return false;
    };
    let (mut p, mut q) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    let mut left = x.len();
    while left > 0 {
        let n = left.min(p.len() as u64) as usize;
        if f.read_exact(&mut p[..n]).is_err()
            || g.read_exact(&mut q[..n]).is_err()
            || p[..n] != q[..n]
        {
            return false;
        }
        left -= n as u64;
    }
    true
}

/// The check before a record is taken from a start script that set `LD_LIBRARY_PATH` (PANPAK-FORMAT.md §7.5): every library that the program loads from the
/// tree must be the same without that value. The libraries are looked up as the loader does, from the program through its `DT_NEEDED` names: first with the
/// library path of a start with the record (`record_dirs`: the farm), then with the script's (`script_path`), with the `DT_RPATH` (when there is no
/// `DT_RUNPATH`) before the path and the `DT_RUNPATH` after it. A library that the script's path finds in the tree, and that the record's path does not find,
/// or finds as another file (a library of the system that the farm links counts as another file, and is not read), refuses the record and is named. Only
/// folders of the tree and the farm are looked in: the host is not read (the check runs outside the sandbox, on paths the package chose). `tree` is the
/// real path of the tree.
pub fn check_libraries(
    program: &Path,
    tree: &Path,
    record_dirs: &[PathBuf],
    script_path: &str,
) -> Result<(), Refusal> {
    let places = Places {
        tree: crate::treefs::Tree::open(tree)
            .map_err(|e| Refusal::new(format!("the program cannot be read: {e}")))?,
    };
    let program = places
        .real(program)
        .ok_or_else(|| Refusal::new("the program is not a file of the tree"))?;
    if !program.starts_with(tree) {
        return Err(Refusal::new("the program is not a file of the tree"));
    }
    let main_origin = program.parent().unwrap_or(Path::new("/")).to_path_buf();
    let entries: Vec<&str> = script_path.split(':').filter(|d| !d.is_empty()).collect();
    if entries.len() > MAX_SCRIPT_DIRS {
        return Err(Refusal::new(format!(
            "the LD_LIBRARY_PATH of the start script has more than {MAX_SCRIPT_DIRS} folders"
        )));
    }
    let script_dirs = loader_dirs(&places, entries, &main_origin);
    let mut budget = Budget {
        lookups: 0,
        began: std::time::Instant::now(),
    };
    let real_in_tree = |p: &Path| places.real(p).filter(|c| c.starts_with(tree));
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    // Each file of the tree, by its real path, with the folder its `$ORIGIN` stands for: the folder of the path the loader opened (the program's own folder for
    // the program, the farm for a library the farm gives).
    let mut queue = vec![(program.clone(), main_origin)];
    while let Some((real, origin)) = queue.pop() {
        if !seen.insert(real.clone()) {
            continue;
        }
        if seen.len() > MAX_CHECKED {
            return Err(Refusal::new(format!("the program loads more than {MAX_CHECKED} files, too many to check without LD_LIBRARY_PATH of the start script")));
        }
        let Some(links) = places
            .open(&real)
            .ok()
            .and_then(|f| crate::elfsym::FileSource::of(f).ok())
            .and_then(crate::elfsym::dynamic_links_of)
        else {
            continue;
        };
        budget.spend(links.needs.len())?;
        let rpath = if links.runpath.is_empty() {
            loader_dirs(&places, links.rpath.iter().map(String::as_str), &origin)
        } else {
            Vec::new()
        };
        let runpath = loader_dirs(&places, links.runpath.iter().map(String::as_str), &origin);
        for name in &links.needs {
            if name.contains('/') || name.starts_with("ld-linux") || name == "ld.so" {
                continue;
            }
            let mut order = |path: &[PathBuf]| -> Result<Option<PathBuf>, Refusal> {
                if let Some(p) = first_in(&places, &rpath, name, &mut budget)? {
                    return Ok(Some(p));
                }
                if let Some(p) = first_in(&places, path, name, &mut budget)? {
                    return Ok(Some(p));
                }
                first_in(&places, &runpath, name, &mut budget)
            };
            let with_record = order(record_dirs)?;
            let with_script = order(&script_dirs)?;
            // The real path of the record's copy, when it is a file of the tree (a link of the farm to the system is not followed further).
            let record_real = with_record.as_deref().and_then(real_in_tree);
            if let Some(s) = with_script.as_deref().and_then(real_in_tree) {
                if !record_real
                    .as_deref()
                    .is_some_and(|r| same_library(&places, r, &s))
                {
                    let dir = s
                        .parent()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default();
                    let reason = match &with_record {
                        None => format!("the program needs {name}, which only the LD_LIBRARY_PATH of the start script gives"),
                        Some(_) => format!("the program needs {name}, and the LD_LIBRARY_PATH of the start script gives another copy of it"),
                    };
                    return Err(Refusal::at(reason, "LD_LIBRARY_PATH", &dir));
                }
            }
            if let (Some(found), Some(r)) = (with_record, record_real) {
                let o = found.parent().unwrap_or(Path::new("/")).to_path_buf();
                queue.push((r, o));
            }
        }
    }
    Ok(())
}

/// What a record is bound to: the same tree, the same start script and the same part of the manifest that the start uses (`app.entry`, `[launch]`,
/// `[env]`: two packages may share a tree), and the same session and language (the script may read them).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Key {
    pub root: String,
    pub manifest: String,
    pub entry_dev: u64,
    pub entry_ino: u64,
    pub entry_size: u64,
    pub entry_mtime: i64,
    pub session: String,
    pub lang: String,
}

impl Key {
    /// The key of a start: the root of the tree, the identity of the entry script, the kind of session and the language of this environment.
    pub fn of(
        root: &str,
        man: &crate::Manifest,
        tree: &Path,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> std::io::Result<Key> {
        use std::os::unix::fs::MetadataExt;
        // The entry is looked at through the tree (`treefs`): a link on its way that leads out of the tree is an error.
        let m = crate::treefs::Tree::open(tree)
            .map_err(std::io::Error::other)?
            .metadata(Path::new(&man.app.entry))?;
        let session = if env("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
            "wayland"
        } else if env("DISPLAY").is_some_and(|v| !v.is_empty()) {
            "x11"
        } else {
            "none"
        };
        let lang = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
            .iter()
            .map(|k| format!("{k}={}", env(k).unwrap_or_default()))
            .collect::<Vec<_>>()
            .join(";");
        Ok(Key {
            root: root.to_string(),
            manifest: manifest_part(man),
            entry_dev: m.dev(),
            entry_ino: m.ino(),
            entry_size: m.size(),
            entry_mtime: m.mtime(),
            session: session.into(),
            lang,
        })
    }
}

/// The BLAKE3 hash of the part of the manifest that a start uses: the entry, `[launch]` and `[env]`, whether the app has its own sandbox at this start (it is taken
/// out of the manifest where it cannot come on: a script may ask whether a user namespace can be made and add `--no-sandbox`), and `x11 = "fallback"` that gives no X11.
pub fn manifest_part(man: &crate::Manifest) -> String {
    let mut text = format!(
        "{:?}\n{:?}\n{:?}",
        man.app.entry,
        man.launch.as_ref().map(|l| (&l.args, &l.env)),
        man.env
    );
    if let Some(p) = crate::inner_sandbox::of(man) {
        text.push_str(&format!("\nown sandbox: {}", p.name));
    }
    // Decided for this start (`host::decide_x11`): the script saw no display of X11.
    if man.permissions.as_ref().is_some_and(|p| p.x11_fallback()) {
        text.push_str("\nx11: not in this session");
    }
    crate::hex(blake3::hash(text.as_bytes()).as_bytes())
}

/// Probes of this version that failed for a fault of the machine, in a row: a new probe is made at the next start until there are `MAX_FAILURES`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Failures {
    pub count: u32,
    /// What the last one said.
    pub last: String,
}

impl Failures {
    /// Are there so many that no new probe is made (until `panpak doctor --fix` forgets them)?
    pub fn stopped(&self) -> bool {
        self.count >= MAX_FAILURES
    }
}

/// The file in the store: the key, and one of: the environment, why the app's environment was refused (kept for the version), or the faults of the
/// machine so far.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub version: u32,
    pub key: Key,
    pub accepted: Option<Accepted>,
    pub refused: Option<Refusal>,
    #[serde(default)]
    pub failed: Option<Failures>,
}

impl Record {
    /// Does this record stop the probes of its version: a refusal, or faults of the machine up to the limit? (An accepted record is used, not probed.)
    pub fn stops_probes(&self) -> bool {
        self.refused.is_some() || self.failed.as_ref().is_some_and(Failures::stopped)
    }
}

/// Where the record of the tree `root` is: `<store>/captured/<root>.toml`.
pub fn record_path(store: &Path, root: &str) -> PathBuf {
    store.join("captured").join(format!("{root}.toml"))
}

/// The record of `root`, if there is one that this runtime can read (another version, a damaged file, a file too large: none).
pub fn read(store: &Path, root: &str) -> Option<Record> {
    let p = record_path(store, root);
    let m = std::fs::symlink_metadata(&p).ok()?;
    if !m.is_file() || m.len() as usize > MAX_OBSERVED {
        return None;
    }
    let r: Record = toml::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
    let kinds = [
        r.accepted.is_some(),
        r.refused.is_some(),
        r.failed.is_some(),
    ]
    .iter()
    .filter(|k| **k)
    .count();
    (r.version == RECORD_VERSION && r.key.root == root && kinds == 1).then_some(r)
}

/// Write the record of its root (a temporary file, then a rename; mode 0600; the folder 0700).
pub fn write(store: &Path, r: &Record) -> anyhow::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = store.join("captured");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let text = toml::to_string(r)?;
    anyhow::ensure!(text.len() <= MAX_OBSERVED, "the record is too large");
    crate::durable::write_file(&record_path(store, &r.key.root), text.as_bytes(), 0o600)
}

/// The value of `name` after the record, from its value at the start (`current`): `None` to remove it.
pub fn applied_value(
    acc: &Accepted,
    name: &str,
    current: Option<&std::ffi::OsStr>,
) -> Option<Option<OsString>> {
    if acc.remove.iter().any(|n| n == name) {
        return Some(None);
    }
    if let Some(v) = acc.set.get(name) {
        return Some(Some(OsString::from(v)));
    }
    if let Some(entries) = acc.front.get(name) {
        let mut v = OsString::from(entries.join(":"));
        if let Some(c) = current.filter(|c| !c.is_empty()) {
            v.push(":");
            v.push(c);
        }
        return Some(Some(v));
    }
    None
}

/// The names that a record changes.
pub fn changed_names(acc: &Accepted) -> Vec<String> {
    let mut v: Vec<String> = acc
        .set
        .keys()
        .chain(acc.front.keys())
        .chain(acc.remove.iter())
        .cloned()
        .collect();
    v.sort();
    v.dedup();
    v
}

/// What the recorder saw, from its own process: `/proc/self/exe`, `argv` and the environment.
pub fn observe_self() -> Observed {
    let exe = std::fs::read_link("/proc/self/exe")
        .map(|p| p.into_os_string().into_vec())
        .unwrap_or_default();
    let mut argv = std::env::args_os().map(|a| a.into_vec());
    let argv0 = argv.next().unwrap_or_default();
    let args = argv.collect();
    let env = std::env::vars_os()
        .map(|(k, v)| (k.into_vec(), v.into_vec()))
        .collect();
    Observed {
        exe,
        argv0,
        args,
        env,
    }
}

/// May this start use a record: no argument that begins with `-` (an option can make a script choose another program, as `--gimptool` does for GIMP;
/// a file whose name begins with `-` goes through the script as well).
pub fn args_allow_record(args: &[String]) -> bool {
    !args.iter().any(|a| a.as_bytes().first() == Some(&b'-'))
}

/// `OsStr` of a byte string, for the tests and the stub.
pub fn os(b: &[u8]) -> &std::ffi::OsStr {
    std::ffi::OsStr::from_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// `Places::real` follows links outside the tree one at a time (the farm, a folder that a start script names): a chain into the tree is
    /// followed, and a loop ends after 40 steps instead of going round for ever.
    #[test]
    fn the_real_path_outside_the_tree_ends_on_a_loop() {
        let d = std::env::temp_dir().join(format!("panpak-envrecord-real-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("tree/lib")).unwrap();
        fs::create_dir_all(d.join("out")).unwrap();
        // out/c0 -> c1 -> ... -> c30 -> ../tree/lib
        std::os::unix::fs::symlink("../tree/lib", d.join("out/c30")).unwrap();
        for i in (0..30).rev() {
            std::os::unix::fs::symlink(format!("c{}", i + 1), d.join(format!("out/c{i}"))).unwrap();
        }
        std::os::unix::fs::symlink("l2", d.join("out/l1")).unwrap();
        std::os::unix::fs::symlink("l1", d.join("out/l2")).unwrap();
        let root = fs::canonicalize(d.join("tree")).unwrap();
        let places = Places {
            tree: crate::treefs::Tree::open(&root).unwrap(),
        };
        let out = fs::canonicalize(d.join("out")).unwrap();
        assert_eq!(places.real(&out.join("c0")), Some(root.join("lib")));
        assert_eq!(places.real(&out.join("l1")), None);
        let _ = fs::remove_dir_all(&d);
    }

    const T: &str = "/s/trees/abc";

    fn tree() -> PathBuf {
        PathBuf::from(T)
    }

    fn progs() -> BTreeSet<String> {
        ["usr/bin/gimp-3.2", "usr/bin/gimptool-3.2"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn start() -> BTreeMap<String, String> {
        [
            ("PATH", "/usr/bin:/bin"),
            ("XDG_DATA_DIRS", "/usr/share"),
            ("LANG", "it_IT.UTF-8"),
            ("KEEP", "1"),
            ("GONE", "x"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn frame(env: &[(&str, &str)]) -> Observed {
        let mut e: Vec<(Vec<u8>, Vec<u8>)> = start()
            .into_iter()
            .filter(|(k, _)| k != "GONE")
            .map(|(k, v)| (k.into_bytes(), v.into_bytes()))
            .collect();
        for (k, v) in env {
            e.retain(|(x, _)| x != k.as_bytes());
            e.push((k.as_bytes().to_vec(), v.as_bytes().to_vec()));
        }
        Observed {
            exe: format!("{T}/usr/bin/gimp-3.2").into_bytes(),
            argv0: format!("{T}/usr/bin/gimp-3.2").into_bytes(),
            args: vec![],
            env: e,
        }
    }

    fn check(env: &[(&str, &str)]) -> Result<Accepted, Refusal> {
        validate(&[frame(env)], &start(), &[], &progs(), &tree())
    }

    #[test]
    fn the_paths_are_compared_with_the_tree_as_the_view_showed_it() {
        // The probe's view showed the tree at T (below the folder of the mounts of the home); the host has it elsewhere, where only files are read.
        let f = frame(&[("PATH", &format!("{T}/usr/bin:/usr/bin:/bin"))]);
        let acc = validate_seen(
            std::slice::from_ref(&f),
            &start(),
            &[],
            &progs(),
            &tree(),
            Path::new("/x/trees/abc"),
        )
        .unwrap();
        assert_eq!(acc.program, "usr/bin/gimp-3.2");
        assert_eq!(acc.front.get("PATH"), Some(&vec![format!("{T}/usr/bin")]));
        // The real path of the tree is not the one the paths are compared with.
        assert!(validate_seen(
            &[f],
            &start(),
            &[],
            &progs(),
            Path::new("/x/trees/abc"),
            &tree()
        )
        .is_err());
    }

    #[test]
    fn the_environment_of_the_gimp_apprun_is_taken_without_ld_owd_appimage_argv0_and_pwd() {
        let acc = check(&[
            ("PATH", &format!("{T}/usr/bin/:/usr/bin:/bin")),
            ("XDG_DATA_DIRS", &format!("{T}/usr/share/:/usr/share")),
            ("LD_PRELOAD", &format!("{T}/usr/lib/libgegl.so")),
            ("LD_LIBRARY_PATH", "/elsewhere"),
            ("LD_LINUX", &format!("{T}/usr/lib64/ld-linux-x86-64.so.2")),
            ("OWD", "/home/u/Documents"),
            ("APPIMAGE", T),
            ("ARGV0", "/whatever"),
            ("PWD", T),
            ("SHLVL", "2"),
            ("APPDIR", T),
            ("GIO_MODULE_DIR", &format!("{T}/usr/lib/x86_64-linux-gnu/gio/modules")),
            ("GIO_EXTRA_MODULES", ""),
            ("PYTHONDONTWRITEBYTECODE", "1"),
            ("G_RESOURCE_OVERLAYS", &format!("/org/gtk/libgtk={T}/usr/share/org/gtk/libgtk:/org/gnome/gjs={T}/usr/share/org/gnome/gjs")),
            ("GJS_PATH", &format!("{T}/usr/share/gjs/scripts:{T}/usr/share/gjs/core")),
        ])
        .unwrap();
        assert_eq!(acc.program, "usr/bin/gimp-3.2");
        assert_eq!(acc.front["PATH"], vec![format!("{T}/usr/bin/")]);
        assert_eq!(acc.front["XDG_DATA_DIRS"], vec![format!("{T}/usr/share/")]);
        assert_eq!(acc.set["APPDIR"], T);
        assert_eq!(acc.set["GIO_EXTRA_MODULES"], "");
        assert_eq!(acc.set["PYTHONDONTWRITEBYTECODE"], "1");
        assert!(
            acc.set.contains_key("G_RESOURCE_OVERLAYS")
                && acc.set.contains_key("GJS_PATH")
                && acc.set.contains_key("GIO_MODULE_DIR")
        );
        assert_eq!(acc.remove, vec!["GONE".to_string()]);
        for never in [
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "LD_LINUX",
            "OWD",
            "APPIMAGE",
            "ARGV0",
            "PWD",
            "SHLVL",
        ] {
            assert!(
                !changed_names(&acc).iter().any(|n| n == never),
                "{never} must never be recorded"
            );
        }
        assert!(
            !changed_names(&acc)
                .iter()
                .any(|n| n == "KEEP" || n == "LANG"),
            "unchanged names are not recorded"
        );
    }

    #[test]
    fn no_name_of_the_never_list_is_ever_recorded_whatever_its_value() {
        let mut names: Vec<String> = NEVER.iter().map(|n| n.to_string()).collect();
        names.extend(["LD_AUDIT", "LD_BIND_NOW", "PANPAK_APP_ID", "PANPAK_X"].map(String::from));
        for name in names {
            let acc = check(&[(name.as_str(), &format!("{T}/usr/lib"))]).unwrap();
            assert!(!changed_names(&acc).contains(&name), "{name} was recorded");
            assert!(never_recorded(&name), "{name}");
        }
        assert!(
            !never_recorded("GIO_MODULE_DIR")
                && !never_recorded("PATH")
                && !never_recorded("XDG_DATA_DIRS")
        );
    }

    #[test]
    fn the_key_holds_the_part_of_the_manifest_that_the_start_uses() {
        let base = |extra: &str| -> crate::Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"AppRun\"\n{extra}")).unwrap()
        };
        let a = manifest_part(&base(""));
        assert_eq!(a, manifest_part(&base("")));
        assert_ne!(a, manifest_part(&base("[launch]\nargs = [\"--x\"]\n")));
        assert_ne!(a, manifest_part(&base("[env]\nFOO = \"bar\"\n")));
        // With the app's own sandbox, and at a start where it was taken out: two records.
        let mut own = base("[permissions]\ninner_sandbox = \"chromium\"\n");
        assert_ne!(a, manifest_part(&own));
        crate::inner_sandbox::leave_out(&mut own);
        assert_eq!(a, manifest_part(&own));
        // The script of an app with `x11 = "fallback"` sees a display or not, by the session.
        let mut x11 = base("[permissions]\nx11 = \"fallback\"\n");
        assert_ne!(a, manifest_part(&x11));
        x11.permissions.as_mut().unwrap().x11 = Some(crate::X11::Always(true));
        assert_eq!(a, manifest_part(&x11));
    }

    #[test]
    fn a_dot_dot_is_taken_only_over_folders_of_the_tree_and_never_out_of_it() {
        // The copy of the tree on disk: usr/local/bin a folder, usr/local/bin/app a file, a link to a folder of the tree and one out of it.
        let real =
            std::env::temp_dir().join(format!("panpak-envrecord-dotdot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&real);
        std::fs::create_dir_all(real.join("usr/local/bin")).unwrap();
        std::fs::create_dir_all(real.join("usr/lib")).unwrap();
        std::fs::write(real.join("usr/local/bin/app"), b"").unwrap();
        std::os::unix::fs::symlink("usr/local", real.join("inner")).unwrap();
        std::os::unix::fs::symlink("/etc", real.join("usr/out")).unwrap();
        let tree = tree();
        let ok = |p: &str| path_in_tree_at(&p.replace("<T>", T), &tree, &real);
        // ScreenCloud 1.6: PYTHONHOME=<tree>/usr/local/bin/.. is the folder usr/local of the tree.
        for p in [
            "<T>/usr/local/bin/..",
            "<T>/usr/local/bin/../",
            "<T>/usr/local/bin/../../lib",
            "<T>/usr/local/..",
            "<T>/usr/..",
        ] {
            assert!(ok(p), "{p}");
        }
        // A path without `..` is checked as before, with or without the copy.
        assert!(ok("<T>/usr/lib") && ok("<T>") && ok("<T>/not/there"));
        for p in [
            // Out of the tree, or through its root.
            "<T>/..",
            "<T>/usr/../..",
            "<T>/usr/../../etc",
            "<T>/../T/usr",
            // Over a link (to a folder of the tree, or out of it), a file, or a name that is not there.
            "<T>/inner/bin/..",
            "<T>/inner/..",
            "<T>/usr/out/..",
            "<T>/usr/out/x/..",
            "<T>/usr/local/bin/app/..",
            "<T>/usr/missing/..",
            // A `.` or an empty name next to a `..`, or a path that is not absolute.
            "<T>/usr/./local/..",
            "<T>/usr//local/..",
            "usr/local/..",
            "/elsewhere/a/..",
        ] {
            assert!(!ok(p), "{p}");
        }
        // Through the record: the value is taken as the script set it.
        let f = frame(&[("PYTHONHOME", &format!("{T}/usr/local/bin/.."))]);
        let acc = validate_seen(&[f], &start(), &[], &progs(), &tree, &real).unwrap();
        assert_eq!(
            acc.set.get("PYTHONHOME"),
            Some(&format!("{T}/usr/local/bin/.."))
        );
        assert!(acc.left_out.is_empty());
        // Out of the tree through `..`: left out alone, as any path outside.
        let f = frame(&[("PYTHONHOME", &format!("{T}/usr/out/.."))]);
        let acc = validate_seen(&[f], &start(), &[], &progs(), &tree, &real).unwrap();
        assert_eq!(
            acc.left_out,
            vec![("PYTHONHOME".to_string(), format!("{T}/usr/out/.."))]
        );
        let _ = std::fs::remove_dir_all(&real);
    }

    #[test]
    fn one_value_with_a_path_outside_the_tree_is_left_out_alone_and_named() {
        for (name, value, outside) in [
            (
                "GIO_MODULE_DIR",
                "/usr/lib/gio/modules",
                "/usr/lib/gio/modules",
            ),
            (
                "GTK_PATH",
                &format!("{T}/../etc") as &str,
                &format!("{T}/../etc") as &str,
            ),
            ("GTK_PATH", &format!("{T}/./x"), &format!("{T}/./x")),
            ("GTK_PATH", &format!("{T}x/lib"), &format!("{T}x/lib")),
            ("PYTHONHOME", "relative/dir", "relative/dir"),
            (
                "FONTCONFIG_FILE",
                "/etc/fonts/fonts.conf",
                "/etc/fonts/fonts.conf",
            ),
        ] {
            let both = [
                (name, value),
                ("PYTHONPATH", &format!("{T}/usr/lib/python3") as &str),
            ];
            let acc = check(&both).unwrap_or_else(|e| panic!("{name}={value}: {e:?}"));
            assert!(!acc.set.contains_key(name), "{name}={value}");
            assert_eq!(acc.left_out, vec![(name.to_string(), outside.to_string())]);
            assert_eq!(
                acc.set["PYTHONPATH"],
                format!("{T}/usr/lib/python3"),
                "the rest is taken"
            );
        }
    }

    #[test]
    fn an_entry_outside_the_tree_put_in_front_leaves_that_variable_out_alone() {
        // KEEP is "1" at the start: the script puts a folder of the system in front of it.
        let acc = check(&[
            ("KEEP", "/usr/lib/python3:1"),
            ("PYTHONPATH", &format!("{T}/usr/lib/python3") as &str),
        ])
        .unwrap();
        assert_eq!(
            acc.left_out,
            vec![("KEEP".to_string(), "/usr/lib/python3".to_string())]
        );
        assert!(!acc.front.contains_key("KEEP") && !acc.set.contains_key("KEEP"));
        assert_eq!(
            acc.set["PYTHONPATH"],
            format!("{T}/usr/lib/python3"),
            "the rest is taken"
        );
        // A folder of the tree in front is still taken in front.
        let acc = check(&[("KEEP", &format!("{T}/usr/lib:1") as &str)]).unwrap();
        assert_eq!(acc.front["KEEP"], vec![format!("{T}/usr/lib")]);
        assert!(acc.left_out.is_empty());
        // In front of a list that the runtime extends, an entry outside the tree still refuses the record.
        let e = check(&[("PATH", "/opt/bin:/usr/bin:/bin")]).expect_err("PATH");
        assert_eq!(e.var.as_deref(), Some("PATH"));
    }

    #[test]
    fn a_value_that_breaks_another_rule_still_refuses_the_whole_record_and_names_it() {
        for (name, value) in [
            ("PATH", "/opt/bin:/usr/bin:/bin"),
            ("APPDIR", "/s/trees"),
            ("G_RESOURCE_OVERLAYS", "/org/gtk=/etc/x"),
            ("G_RESOURCE_OVERLAYS", "no-equal-sign"),
        ] {
            let e = check(&[(name, value)]).expect_err(name);
            assert_eq!(e.var.as_deref(), Some(name), "{name}={value}: {e:?}");
            assert!(e.value.is_some(), "{e:?}");
        }
    }

    #[test]
    fn a_value_that_replaces_the_one_of_the_start_must_be_of_the_tree_only() {
        // A name the runtime does not set (KEEP is in the start environment of `check`).
        let acc = check(&[("KEEP", &format!("{T}/usr/share"))]).unwrap();
        assert_eq!(acc.set["KEEP"], format!("{T}/usr/share"));
        let acc = check(&[("KEEP", &format!("/usr/share:{T}/usr/share"))]).unwrap();
        assert!(
            !acc.set.contains_key("KEEP"),
            "the whole value is checked, and /usr/share is outside"
        );
        assert_eq!(
            acc.left_out,
            vec![("KEEP".to_string(), "/usr/share".to_string())]
        );
    }

    #[test]
    fn the_names_the_runtime_sets_are_never_recorded_and_its_lists_only_grow_in_front() {
        // A value of its own (the portal switches, GIO, the theme, the opener, the buses, the folders): a script that changes it changes nothing.
        for name in SET_BY_RUNTIME {
            let acc = check(&[(name, &format!("{T}/usr/lib"))]).unwrap();
            assert!(
                !changed_names(&acc).iter().any(|n| n == name),
                "{name} was recorded"
            );
        }
        // The hook of linuxdeploy-plugin-qt in an AppRun: `export QT_QPA_PLATFORMTHEME=gtk2` over the runtime's xdgdesktopportal.
        let acc = check(&[("QT_QPA_PLATFORMTHEME", "gtk2"), ("GIO_USE_VFS", "gvfs")]).unwrap();
        assert!(
            changed_names(&acc)
                .iter()
                .all(|n| n != "QT_QPA_PLATFORMTHEME" && n != "GIO_USE_VFS"),
            "{acc:?}"
        );
        // The lists it extends: folders of the tree in front are taken; a value that replaces it, or its removal, refuses the record.
        let acc = check(&[("XDG_DATA_DIRS", &format!("{T}/usr/share:/usr/share"))]).unwrap();
        assert_eq!(acc.front["XDG_DATA_DIRS"], vec![format!("{T}/usr/share")]);
        let e = check(&[("XDG_DATA_DIRS", &format!("{T}/usr/share"))]).unwrap_err();
        assert_eq!(e.var.as_deref(), Some("XDG_DATA_DIRS"), "{e:?}");
        let e = check(&[("PATH", &format!("{T}/usr/bin"))]).unwrap_err();
        assert_eq!(e.var.as_deref(), Some("PATH"), "{e:?}");
        // Removed: refused, and the reason names the list.
        let mut f = frame(&[]);
        f.env.retain(|(k, _)| k != b"PATH");
        let e = validate(&[f], &start(), &[], &progs(), &tree()).unwrap_err();
        assert!(
            e.var.as_deref() == Some("PATH")
                && e.value.is_none()
                && e.reason.contains("removed PATH"),
            "{e:?}"
        );
        // In front: a word or an empty entry is not a folder of the tree (an empty entry of PATH is the working folder).
        for front in ["bin", "", "./bin"] {
            let e = check(&[("PATH", &format!("{front}:/usr/bin:/bin"))]).expect_err(front);
            assert_eq!(e.var.as_deref(), Some("PATH"), "{front:?}: {e:?}");
        }
        let acc = check(&[("PATH", &format!("{T}/usr/bin:{T}/opt/bin:/usr/bin:/bin"))]).unwrap();
        assert_eq!(
            acc.front["PATH"],
            vec![format!("{T}/usr/bin"), format!("{T}/opt/bin")]
        );
        for name in EXTENDED_BY_RUNTIME {
            assert!(
                !never_recorded(name),
                "{name} must stay recordable in front"
            );
        }
    }

    #[test]
    fn the_program_must_be_one_of_the_tree_and_the_only_one() {
        let mut f = frame(&[]);
        f.exe = b"/usr/bin/sh".to_vec();
        assert!(validate(&[f], &start(), &[], &progs(), &tree())
            .unwrap_err()
            .reason
            .contains("not one of the programs"));
        let mut f = frame(&[]);
        f.exe = format!("{T}/usr/bin/other").into_bytes();
        assert!(
            validate(&[f], &start(), &[], &progs(), &tree()).is_err(),
            "a file of the tree that is not a listed program"
        );
        assert!(
            validate(&[frame(&[]), frame(&[])], &start(), &[], &progs(), &tree())
                .unwrap_err()
                .reason
                .contains("2 programs")
        );
        assert!(validate(&[], &start(), &[], &progs(), &tree())
            .unwrap_err()
            .reason
            .contains("no program"));
    }

    #[test]
    fn arguments_put_in_front_are_kept_and_the_given_ones_must_follow() {
        let mut f = frame(&[]);
        f.args = vec![b"--no-splash".to_vec(), b"--fixed".to_vec()];
        let acc = validate(
            &[f.clone()],
            &start(),
            &["--fixed".to_string()],
            &progs(),
            &tree(),
        )
        .unwrap();
        assert_eq!(acc.args_prefix, vec!["--no-splash".to_string()]);
        assert!(validate(
            &[f.clone()],
            &start(),
            &["--other".to_string()],
            &progs(),
            &tree()
        )
        .is_err());
        f.args = vec![b"/etc/passwd".to_vec()];
        assert_eq!(
            validate(&[f], &start(), &[], &progs(), &tree())
                .unwrap_err()
                .var
                .as_deref(),
            Some("argument")
        );
    }

    #[test]
    fn the_name_the_script_used_is_kept_only_when_it_leads_to_the_same_file() {
        let d = std::env::temp_dir().join(format!("panpak-envrecord-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("usr/bin")).unwrap();
        fs::write(d.join("usr/bin/gimp-3.2"), b"x").unwrap();
        fs::write(d.join("usr/bin/other"), b"y").unwrap();
        std::os::unix::fs::symlink("gimp-3.2", d.join("usr/bin/org.gimp.GIMP.Stable")).unwrap();
        let p = d.to_str().unwrap().to_string();
        let mut f = frame(&[]);
        f.exe = format!("{p}/usr/bin/gimp-3.2").into_bytes();
        f.argv0 = format!("{p}/usr/bin/org.gimp.GIMP.Stable").into_bytes();
        let acc = validate(&[f.clone()], &start(), &[], &progs(), &d).unwrap();
        assert_eq!(acc.program, "usr/bin/org.gimp.GIMP.Stable");
        f.argv0 = format!("{p}/usr/bin/other").into_bytes();
        assert_eq!(
            validate(&[f.clone()], &start(), &[], &progs(), &d)
                .unwrap()
                .program,
            "usr/bin/gimp-3.2",
            "another file: the file itself is run"
        );
        f.argv0 = b"gimp".to_vec();
        assert_eq!(
            validate(&[f], &start(), &[], &progs(), &d).unwrap().program,
            "usr/bin/gimp-3.2"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_frames_round_trip_and_damage_is_refused() {
        let f = frame(&[("A", "b")]);
        let mut two = encode(&f);
        two.extend(encode(&f));
        assert_eq!(decode(&two).unwrap(), vec![f.clone(), f.clone()]);
        let one = encode(&f);
        assert!(decode(&one[..one.len() - 1]).is_err(), "cut short");
        let mut bad = one.clone();
        bad[0] = b'X';
        assert!(decode(&bad).is_err(), "no mark");
        assert!(decode(&vec![0u8; MAX_OBSERVED + 1]).is_err());
        assert_eq!(decode(&[]).unwrap(), vec![]);
    }

    #[test]
    fn a_record_applies_its_changes_to_the_values_of_the_start() {
        let acc = Accepted {
            program: "p".into(),
            set: [("A".to_string(), "1".to_string())].into(),
            front: [(
                "PATH".to_string(),
                vec!["/t1".to_string(), "/t2".to_string()],
            )]
            .into(),
            remove: vec!["R".into()],
            ..Default::default()
        };
        assert_eq!(
            applied_value(&acc, "PATH", Some(os(b"/usr/bin"))),
            Some(Some(OsString::from("/t1:/t2:/usr/bin")))
        );
        assert_eq!(
            applied_value(&acc, "PATH", None),
            Some(Some(OsString::from("/t1:/t2")))
        );
        assert_eq!(
            applied_value(&acc, "A", Some(os(b"0"))),
            Some(Some(OsString::from("1")))
        );
        assert_eq!(applied_value(&acc, "R", Some(os(b"x"))), Some(None));
        assert_eq!(applied_value(&acc, "OTHER", Some(os(b"x"))), None);
    }

    #[test]
    fn options_send_the_start_through_the_script() {
        assert!(args_allow_record(&[]));
        assert!(args_allow_record(&[
            "photo.png".into(),
            "/home/u/b.xcf".into()
        ]));
        assert!(!args_allow_record(&["--gimptool".into()]));
        assert!(!args_allow_record(&["a.png".into(), "-n".into()]));
        assert!(!args_allow_record(&["-dash-file.png".into()]));
    }

    #[test]
    fn records_are_written_privately_and_read_only_when_whole_and_of_this_version() {
        let store =
            std::env::temp_dir().join(format!("panpak-envrecord-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&store);
        let key = Key {
            root: "abc".into(),
            manifest: "m".into(),
            entry_dev: 1,
            entry_ino: 2,
            entry_size: 3,
            entry_mtime: 4,
            session: "wayland".into(),
            lang: "LANG=C".into(),
        };
        let r = Record {
            version: RECORD_VERSION,
            key: key.clone(),
            accepted: Some(Accepted {
                program: "p".into(),
                ..Default::default()
            }),
            refused: None,
            failed: None,
        };
        write(&store, &r).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(record_path(&store, "abc"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(store.join("captured"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(read(&store, "abc"), Some(r));
        assert_eq!(read(&store, "other"), None);
        // Faults of the machine: kept with their count, and they stop the probes only at the limit.
        let mut f = Record {
            version: RECORD_VERSION,
            key: key.clone(),
            accepted: None,
            refused: None,
            failed: Some(Failures {
                count: 1,
                last: "time".into(),
            }),
        };
        write(&store, &f).unwrap();
        assert_eq!(read(&store, "abc").as_ref(), Some(&f));
        assert!(!f.stops_probes(), "one fault: the next start probes again");
        f.failed = Some(Failures {
            count: MAX_FAILURES,
            last: "time".into(),
        });
        assert!(f.stops_probes(), "at the limit no new probe is made");
        let refused = Record {
            version: RECORD_VERSION,
            key: key.clone(),
            accepted: None,
            refused: Some(Refusal::new("x")),
            failed: None,
        };
        assert!(
            refused.stops_probes(),
            "a refusal of the app's environment is kept for the version"
        );
        let both = Record {
            failed: Some(Failures {
                count: 1,
                last: "t".into(),
            }),
            ..refused
        };
        write(&store, &both).unwrap();
        assert_eq!(
            read(&store, "abc"),
            None,
            "a record of two kinds is not one this runtime wrote"
        );
        fs::write(record_path(&store, "abc"), "version = 2\n").unwrap();
        assert_eq!(
            read(&store, "abc"),
            None,
            "damaged or another version: no record"
        );
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn each_entry_of_g_resource_overlays_is_checked_with_its_separators() {
        let good = format!("/org/gtk/libgtk={T}/usr/share/gtk:/org/gnome/gjs={T}/usr/share/gjs");
        assert!(check(&[("G_RESOURCE_OVERLAYS", &good)]).is_ok());
        let bad: Vec<String> = vec![
            format!("/org/gtk/libgtk={T}/usr/share/gtk::/org/gnome/gjs={T}/usr/share/gjs"),
            format!("/org/gtk/libgtk={T}/usr/share/gtk:"),
            format!(":/org/gtk/libgtk={T}/usr/share/gtk"),
            format!("/org/gtk={T}/a=b"),
            format!("/org/gtk=={T}/a"),
            format!("={T}/a"),
            format!("/={T}/a"),
            format!("org/gtk={T}/a"),
            format!("/org/\u{7}gtk={T}/a"),
            format!("/org/gtk\u{1b}[2J={T}/a"),
            format!("/org/../gtk={T}/a"),
            format!("/org/gtk={T}/a:/org/gnome=/etc"),
        ];
        for v in &bad {
            let e = check(&[("G_RESOURCE_OVERLAYS", v)]).expect_err(v);
            assert_eq!(
                e.var.as_deref(),
                Some("G_RESOURCE_OVERLAYS"),
                "{v:?}: {e:?}"
            );
        }
        // The same rules for entries put in front of the value of the start.
        let mut s = start();
        s.insert("G_RESOURCE_OVERLAYS".into(), format!("/org/x={T}/x"));
        let front = |v: &str| {
            validate(
                &[frame(&[("G_RESOURCE_OVERLAYS", v)])],
                &s,
                &[],
                &progs(),
                &tree(),
            )
        };
        assert_eq!(
            front(&format!("/org/y={T}/y:/org/x={T}/x")).unwrap().front["G_RESOURCE_OVERLAYS"],
            vec![format!("/org/y={T}/y")]
        );
        assert!(
            front(&format!("/org/y={T}/y::/org/x={T}/x")).is_err(),
            "an empty entry put in front"
        );
        assert!(front(&format!("/org/\u{7}y={T}/y:/org/x={T}/x")).is_err());
    }

    #[test]
    fn the_start_mark_comes_before_the_frames() {
        let f = encode(&frame(&[]));
        let mut data = START_MARK.to_vec();
        data.extend(&f);
        let (started, rest) = split_start(&data);
        assert!(started);
        assert_eq!(decode(rest).unwrap().len(), 1);
        assert_eq!(
            split_start(&f),
            (false, f.as_slice()),
            "no mark: the view was not made"
        );
        assert_eq!(split_start(&[]), (false, &[][..]));
        let mut twice = START_MARK.to_vec();
        twice.extend(START_MARK);
        assert!(
            decode(split_start(&twice).1).is_err(),
            "a second mark is not a frame: the app wrote it, and the record is refused"
        );
    }

    /// A library of the test: an ELF file whose dynamic section names `needs` (and a `DT_RUNPATH`), with `tag` in its strings so that two copies differ.
    fn library(path: &Path, needs: &[&str], runpath: Option<&str>, tag: &str) {
        let mut strtab = vec![0u8];
        let mut entries = Vec::new();
        for n in needs {
            entries.push((1u64, strtab.len() as u64));
            strtab.extend(n.as_bytes());
            strtab.push(0);
        }
        if let Some(r) = runpath {
            entries.push((29, strtab.len() as u64));
            strtab.extend(r.as_bytes());
            strtab.push(0);
        }
        strtab.extend(tag.as_bytes());
        strtab.push(0);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            crate::elfsym::glibc_tests::elf_with_dynamic(&entries, &strtab),
        )
        .unwrap();
    }

    #[test]
    fn a_library_that_only_the_library_path_of_the_script_gives_refuses_the_record() {
        let d = std::env::temp_dir().join(format!("panpak-envrecord-libs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let tree = d.join("trees/r");
        let farm = d.join("farms/r");
        fs::create_dir_all(&farm).unwrap();
        // The program needs libneed.so.1 (and libc.so.6, of the system); libneed.so.1 needs libdeep.so.1.
        library(
            &tree.join("usr/bin/prog"),
            &["libneed.so.1", "libc.so.6"],
            None,
            "prog",
        );
        library(
            &tree.join("usr/lib/libneed.so.1"),
            &["libdeep.so.1"],
            None,
            "the farm's copy",
        );
        library(
            &tree.join("usr/lib/real/libneed.so.1"),
            &["libdeep.so.1"],
            None,
            "the script's copy",
        );
        library(&tree.join("usr/lib/libdeep.so.1"), &[], None, "deep");
        let tree = fs::canonicalize(&tree).unwrap();
        let prog = tree.join("usr/bin/prog");
        let dirs = vec![farm.clone()];
        let lib = |rel: &str| tree.join(rel);
        std::os::unix::fs::symlink(lib("usr/lib/libdeep.so.1"), farm.join("libdeep.so.1")).unwrap();

        // Not in the farm, and the script's path gives it: refused, with the library and the folder.
        let script = format!("{}/usr/lib/real", tree.display());
        let e = check_libraries(&prog, &tree, &dirs, &script).unwrap_err();
        assert!(
            e.reason.contains("libneed.so.1") && e.reason.contains("only the LD_LIBRARY_PATH"),
            "{e:?}"
        );
        assert_eq!(
            (e.var.as_deref(), e.value.as_deref()),
            (Some("LD_LIBRARY_PATH"), Some(script.as_str()))
        );

        // In the farm as the same file the script's path gives: taken.
        std::os::unix::fs::symlink(lib("usr/lib/real/libneed.so.1"), farm.join("libneed.so.1"))
            .unwrap();
        check_libraries(&prog, &tree, &dirs, &script).unwrap();
        // In the farm as another copy: refused.
        fs::remove_file(farm.join("libneed.so.1")).unwrap();
        std::os::unix::fs::symlink(lib("usr/lib/libneed.so.1"), farm.join("libneed.so.1")).unwrap();
        let e = check_libraries(&prog, &tree, &dirs, &script).unwrap_err();
        assert!(e.reason.contains("another copy"), "{e:?}");
        // A copy with the same bytes is the same library.
        fs::copy(
            lib("usr/lib/libneed.so.1"),
            lib("usr/lib/real/libneed.so.1"),
        )
        .unwrap();
        check_libraries(&prog, &tree, &dirs, &script).unwrap();

        // A library deeper in the closure is checked too: the script's path gives another libdeep.so.1.
        library(
            &tree.join("usr/lib/real/libdeep.so.1"),
            &[],
            None,
            "another deep",
        );
        let e = check_libraries(&prog, &tree, &dirs, &script).unwrap_err();
        assert!(e.reason.contains("libdeep.so.1"), "{e:?}");
        fs::remove_file(lib("usr/lib/real/libdeep.so.1")).unwrap();

        // A path of the script that leads to no file of the tree (a folder of the system, one that does not exist), and `$ORIGIN`: nothing changes.
        check_libraries(
            &prog,
            &tree,
            &dirs,
            "/usr/lib:/nowhere:$ORIGIN/../lib/none:relative",
        )
        .unwrap();
        // `$ORIGIN` of the program, to the farm's copy itself: the same file.
        check_libraries(&prog, &tree, &dirs, "$ORIGIN/../lib").unwrap();

        // A DT_RUNPATH that leads to the copy comes after the path: with the farm it is the farm's copy, with the script's path the script's.
        library(
            &tree.join("usr/bin/prog"),
            &["libother.so.2"],
            Some("$ORIGIN/../lib/run"),
            "prog2",
        );
        library(
            &tree.join("usr/lib/run/libother.so.2"),
            &[],
            None,
            "runpath copy",
        );
        check_libraries(&prog, &tree, &dirs, &script).unwrap();
        library(
            &tree.join("usr/lib/real/libother.so.2"),
            &[],
            None,
            "script copy",
        );
        assert!(
            check_libraries(&prog, &tree, &dirs, &script).is_err(),
            "the script's path comes before the DT_RUNPATH"
        );
        fs::remove_file(lib("usr/lib/real/libother.so.2")).unwrap();

        // Nothing of the host is read: a folder of the script outside the tree (here with a copy of the library) and a DT_RUNPATH outside it are not looked in.
        let host = d.join("host");
        library(&host.join("libother.so.2"), &[], None, "host copy");
        library(
            &tree.join("usr/bin/prog"),
            &["libother.so.2"],
            Some(&format!("{}:$ORIGIN/../lib/run", host.display())),
            "prog3",
        );
        check_libraries(&prog, &tree, &dirs, &format!("{}:{script}", host.display())).unwrap();
        // A farm link to a library of the system, where the script's path gives the tree's copy: another file, refused without reading the system's.
        library(
            &tree.join("usr/lib/real/libother.so.2"),
            &[],
            None,
            "host copy",
        );
        std::os::unix::fs::symlink(host.join("libother.so.2"), farm.join("libother.so.2")).unwrap();
        let e = check_libraries(&prog, &tree, &dirs, &script).unwrap_err();
        assert!(
            e.reason.contains("another copy"),
            "the same bytes, but a file of the system is not compared: {e:?}"
        );

        // Bounds: too many folders in the script's path.
        let many: Vec<String> = (0..MAX_SCRIPT_DIRS + 1).map(|i| format!("/d{i}")).collect();
        assert!(check_libraries(&prog, &tree, &dirs, &many.join(":"))
            .unwrap_err()
            .reason
            .contains("folders"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_library_path_counts_only_when_the_script_set_one() {
        let mut s = start();
        s.insert(
            "LD_LIBRARY_PATH".into(),
            "/$ORIGIN/.panpak-lib-1/.farm".into(),
        );
        let with = |v: Option<&str>| {
            let mut f = frame(&[]);
            f.env.retain(|(k, _)| k != b"LD_LIBRARY_PATH");
            if let Some(v) = v {
                f.env
                    .push((b"LD_LIBRARY_PATH".to_vec(), v.as_bytes().to_vec()));
            }
            script_library_path(&f, &s)
        };
        assert_eq!(with(None), None, "removed, as GIMP's AppRun does");
        assert_eq!(with(Some("")), None);
        assert_eq!(
            with(Some("/$ORIGIN/.panpak-lib-1/.farm")),
            None,
            "the value of the start, unchanged"
        );
        assert_eq!(
            with(Some("/t/usr/lib:/$ORIGIN/.panpak-lib-1/.farm")).as_deref(),
            Some("/t/usr/lib:/$ORIGIN/.panpak-lib-1/.farm")
        );
    }
}
