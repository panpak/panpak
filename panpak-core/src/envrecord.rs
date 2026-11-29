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
pub const RECORD_VERSION: u32 = 1;
/// The most bytes the outer stub reads from the recorder, and keeps in a record file.
pub const MAX_OBSERVED: usize = 1 << 20;
/// The most programs the recorder may report in one probe: a frame more than one is already a refusal.
const MAX_FRAMES: usize = 8;
/// The most variables, and the longest value, a record takes.
const MAX_VARS: usize = 512;
const MAX_VALUE: usize = 32 * 1024;
const MAGIC: &[u8; 8] = b"PPENVR01";

/// Names that are never taken from the script: the library path and everything the loader reads (`LD_*`), the variables of Panpak, the folders the
/// runtime sets itself, the ways to the session that the runtime gives or takes away (the buses, the agents, the display, the opener), the ones the
/// AppImage runtime gives (`OWD`, `APPIMAGE`, `ARGV0`: of the launcher, not of the app) and the shell's own bookkeeping.
pub const NEVER: &[&str] = &[
    "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_DIRS", "TMPDIR", "SQLITE_TMPDIR",
    "DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS", "SSH_AUTH_SOCK", "GPG_AGENT_INFO", "SSH_AGENT_PID", "WAYLAND_DISPLAY",
    "DISPLAY", "XAUTHORITY", "BROWSER",
    "OWD", "APPIMAGE", "ARGV0", "PWD", "OLDPWD", "SHLVL", "_",
];
const NEVER_PREFIXES: &[&str] = &["LD_", "PANPAK_"];

/// Is this name one that is never recorded?
pub fn never_recorded(name: &str) -> bool {
    NEVER.contains(&name) || NEVER_PREFIXES.iter().any(|p| name.starts_with(p))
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

/// The frames of `data`, strictly: a damaged or oversized stream is an error (no record).
pub fn decode(data: &[u8]) -> Result<Vec<Observed>, String> {
    if data.len() > MAX_OBSERVED {
        return Err("the recorder wrote more than 1 MiB".into());
    }
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
        let end = at.checked_add(n).filter(|&e| e <= data.len()).ok_or("the record of the start is cut short")?;
        let s = &data[*at..end];
        *at = end;
        Ok(s)
    };
    let num = |at: &mut usize| -> Result<usize, String> { Ok(u32::from_le_bytes(take(at, 4)?.try_into().expect("4 bytes")) as usize) };
    let mut frames = Vec::new();
    while at < data.len() {
        if frames.len() == MAX_FRAMES {
            return Err("the recorder ran too many times".into());
        }
        if take(&mut at, MAGIC.len())? != MAGIC {
            return Err("the record of the start does not begin with the mark of the recorder".into());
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
        frames.push(Observed { exe, argv0, args, env });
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
        Refusal { reason: reason.into(), var: None, value: None }
    }
    fn at(reason: impl Into<String>, var: &str, value: &str) -> Refusal {
        Refusal { reason: reason.into(), var: Some(shown(var)), value: Some(shown(value)) }
    }
}

/// A text of the app, as it may be shown: no control character, at most 200 characters.
pub fn shown(s: &str) -> String {
    let mut t: String = s.chars().map(|c| if c.is_control() { '?' } else { c }).take(200).collect();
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
}

/// Is `p` a path inside `tree`: absolute, with plain names only (no `.`, no `..`), and the tree or below it?
pub fn path_in_tree(p: &str, tree: &Path) -> bool {
    // The text itself, not `Path::components`, which drops a `.` in the middle: every name between the slashes is a plain one (a slash at the end is allowed).
    let plain = p.strip_prefix('/').is_some_and(|r| r.strip_suffix('/').unwrap_or(r).split('/').all(|c| !c.is_empty() && c != "." && c != ".."));
    let path = Path::new(p);
    plain && path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_))) && path.starts_with(tree)
}

/// One entry of a value: a path must be inside the tree; a plain word (no `/`) is taken as it is. `G_RESOURCE_OVERLAYS` has the documented form
/// `<resource path>=<folder>`: the resource path names no file (it is the name of a resource inside the program), so only the folder is a path.
fn entry_ok(name: &str, e: &str, tree: &Path) -> bool {
    if name == "G_RESOURCE_OVERLAYS" {
        if let Some((res, dir)) = e.split_once('=') {
            let res_ok = res.starts_with('/') && res.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) && !res.split('/').any(|c| c == "..");
            return res_ok && path_in_tree(dir, tree);
        }
        return false;
    }
    if e.contains('/') {
        return path_in_tree(e, tree);
    }
    true
}

/// Validate what the probe saw. `start` is the environment the script was started with, `launch_args` the arguments it was given (the fixed ones of the
/// manifest), `programs` the programs of the tree (relative paths), `tree` the root of the tree as the view showed it. All or nothing.
pub fn validate(frames: &[Observed], start: &BTreeMap<String, String>, launch_args: &[String], programs: &BTreeSet<String>, tree: &Path) -> Result<Accepted, Refusal> {
    let o = match frames {
        [] => return Err(Refusal::new("the start script ran no program of the app")),
        [o] => o,
        more => return Err(Refusal::new(format!("the start script ran {} programs of the app, not one", more.len()))),
    };
    let text = |b: &[u8], what: &str| String::from_utf8(b.to_vec()).map_err(|_| Refusal::new(format!("{what} is not UTF-8")));
    let exe = text(&o.exe, "the path of the program")?;
    let tree_text = tree.to_str().ok_or_else(|| Refusal::new("the path of the tree is not UTF-8"))?;
    let rel_of = |p: &str| p.strip_prefix(tree_text).and_then(|r| r.strip_prefix('/')).map(str::to_string);
    let exe_rel = match rel_of(&exe) {
        Some(r) if path_in_tree(&exe, tree) && programs.contains(&r) => r,
        _ => return Err(Refusal::at("the start script ran a program that is not one of the programs of the app", "program", &exe)),
    };
    // The name the script ran it by (often a link of the tree, as `org.gimp.GIMP.Stable`): kept when it is a path of the tree that leads to the same file.
    let argv0 = text(&o.argv0, "the name of the program")?;
    let same_file = |a: &str| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(&exe).ok()).is_some_and(|(x, y)| x == y);
    let program = match rel_of(&argv0) {
        Some(r) if path_in_tree(&argv0, tree) && same_file(&argv0) => r,
        _ => exe_rel,
    };
    // Arguments: the script may put some in front of the ones it was given; a path among them must be inside the tree.
    let args = o.args.iter().map(|a| text(a, "an argument")).collect::<Result<Vec<_>, _>>()?;
    if args.len() < launch_args.len() || args[args.len() - launch_args.len()..] != *launch_args {
        return Err(Refusal::new("the start script did not pass on the arguments it was given"));
    }
    let args_prefix = args[..args.len() - launch_args.len()].to_vec();
    for a in &args_prefix {
        if a.chars().any(char::is_control) || (a.contains('/') && !path_in_tree(a, tree)) {
            return Err(Refusal::at("the start script added an argument with a path outside the tree", "argument", a));
        }
    }
    // The environment.
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in &o.env {
        let (k, v) = (text(k, "a variable name")?, text(v, "the value of a variable")?);
        seen.insert(k, v);
    }
    if seen.len() > MAX_VARS {
        return Err(Refusal::new("the start script made too many variables"));
    }
    let mut acc = Accepted { program, args_prefix, ..Accepted::default() };
    let names: BTreeSet<&String> = seen.keys().chain(start.keys()).collect();
    for name in names {
        if never_recorded(name) {
            continue;
        }
        let ok_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !name.as_bytes()[0].is_ascii_digit();
        let (was, now) = (start.get(name), seen.get(name));
        match (was, now) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(_), None) => {
                acc.remove.push(name.clone());
                continue;
            }
            (_, None) => continue,
            (_, Some(b)) => {
                if !ok_name {
                    return Err(Refusal::at("a variable name is not of letters, digits and _", name, b));
                }
                if b.len() > MAX_VALUE || b.chars().any(char::is_control) {
                    return Err(Refusal::at("a value is too long or has a control character", name, b));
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
                    Some(a) if b.len() > a.len() && b.ends_with(&format!(":{a}")) => Some(&b[..b.len() - a.len() - 1]),
                    _ => None,
                };
                match added {
                    Some(p) => {
                        let entries: Vec<String> = p.split(':').map(str::to_string).collect();
                        if let Some(e) = entries.iter().find(|e| !entry_ok(name, e, tree)) {
                            return Err(Refusal::at(format!("an entry put in front of {name} is not a path of the tree"), name, e));
                        }
                        acc.front.insert(name.clone(), entries);
                    }
                    None => {
                        if let Some(e) = b.split(':').find(|e| !entry_ok(name, e, tree)) {
                            return Err(Refusal::at(format!("the value of {name} has a path outside the tree"), name, e));
                        }
                        acc.set.insert(name.clone(), b.clone());
                    }
                }
            }
        }
    }
    Ok(acc)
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
    pub fn of(root: &str, man: &crate::Manifest, entry: &Path, env: &dyn Fn(&str) -> Option<String>) -> std::io::Result<Key> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(entry)?;
        let session = if env("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
            "wayland"
        } else if env("DISPLAY").is_some_and(|v| !v.is_empty()) {
            "x11"
        } else {
            "none"
        };
        let lang = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"].iter().map(|k| format!("{k}={}", env(k).unwrap_or_default())).collect::<Vec<_>>().join(";");
        Ok(Key { root: root.to_string(), manifest: manifest_part(man), entry_dev: m.dev(), entry_ino: m.ino(), entry_size: m.size(), entry_mtime: m.mtime(), session: session.into(), lang })
    }
}

/// The BLAKE3 hash of the part of the manifest that a start uses: the entry, `[launch]` and `[env]`.
pub fn manifest_part(man: &crate::Manifest) -> String {
    let text = format!("{:?}\n{:?}\n{:?}", man.app.entry, man.launch.as_ref().map(|l| (&l.args, &l.env)), man.env);
    crate::hex(blake3::hash(text.as_bytes()).as_bytes())
}

/// The file in the store: the key, and either the environment or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub version: u32,
    pub key: Key,
    pub accepted: Option<Accepted>,
    pub refused: Option<Refusal>,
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
    (r.version == RECORD_VERSION && r.key.root == root && (r.accepted.is_some() != r.refused.is_some())).then_some(r)
}

/// Write the record of its root (a temporary file, then a rename; mode 0600; the folder 0700).
pub fn write(store: &Path, r: &Record) -> anyhow::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = store.join("captured");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let text = toml::to_string(r)?;
    anyhow::ensure!(text.len() <= MAX_OBSERVED, "the record is too large");
    crate::durable::write_file(&record_path(store, &r.key.root), text.as_bytes(), 0o600)
}

/// The value of `name` after the record, from its value at the start (`current`): `None` to remove it.
pub fn applied_value(acc: &Accepted, name: &str, current: Option<&std::ffi::OsStr>) -> Option<Option<OsString>> {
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
    let mut v: Vec<String> = acc.set.keys().chain(acc.front.keys()).chain(acc.remove.iter()).cloned().collect();
    v.sort();
    v.dedup();
    v
}

/// What the recorder saw, from its own process: `/proc/self/exe`, `argv` and the environment.
pub fn observe_self() -> Observed {
    let exe = std::fs::read_link("/proc/self/exe").map(|p| p.into_os_string().into_vec()).unwrap_or_default();
    let mut argv = std::env::args_os().map(|a| a.into_vec());
    let argv0 = argv.next().unwrap_or_default();
    let args = argv.collect();
    let env = std::env::vars_os().map(|(k, v)| (k.into_vec(), v.into_vec())).collect();
    Observed { exe, argv0, args, env }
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

    const T: &str = "/s/trees/abc";

    fn tree() -> PathBuf {
        PathBuf::from(T)
    }

    fn progs() -> BTreeSet<String> {
        ["usr/bin/gimp-3.2", "usr/bin/gimptool-3.2"].iter().map(|s| s.to_string()).collect()
    }

    fn start() -> BTreeMap<String, String> {
        [("PATH", "/usr/bin:/bin"), ("XDG_DATA_DIRS", "/usr/share"), ("LANG", "it_IT.UTF-8"), ("KEEP", "1"), ("GONE", "x")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn frame(env: &[(&str, &str)]) -> Observed {
        let mut e: Vec<(Vec<u8>, Vec<u8>)> = start().into_iter().filter(|(k, _)| k != "GONE").map(|(k, v)| (k.into_bytes(), v.into_bytes())).collect();
        for (k, v) in env {
            e.retain(|(x, _)| x != k.as_bytes());
            e.push((k.as_bytes().to_vec(), v.as_bytes().to_vec()));
        }
        Observed { exe: format!("{T}/usr/bin/gimp-3.2").into_bytes(), argv0: format!("{T}/usr/bin/gimp-3.2").into_bytes(), args: vec![], env: e }
    }

    fn check(env: &[(&str, &str)]) -> Result<Accepted, Refusal> {
        validate(&[frame(env)], &start(), &[], &progs(), &tree())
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
        assert!(acc.set.contains_key("G_RESOURCE_OVERLAYS") && acc.set.contains_key("GJS_PATH") && acc.set.contains_key("GIO_MODULE_DIR"));
        assert_eq!(acc.remove, vec!["GONE".to_string()]);
        for never in ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_LINUX", "OWD", "APPIMAGE", "ARGV0", "PWD", "SHLVL"] {
            assert!(!changed_names(&acc).iter().any(|n| n == never), "{never} must never be recorded");
        }
        assert!(!changed_names(&acc).iter().any(|n| n == "KEEP" || n == "LANG"), "unchanged names are not recorded");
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
        assert!(!never_recorded("GIO_MODULE_DIR") && !never_recorded("PATH") && !never_recorded("XDG_DATA_DIRS"));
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
    }

    #[test]
    fn one_value_with_a_path_outside_the_tree_refuses_the_whole_record_and_names_it() {
        for (name, value) in [
            ("GIO_MODULE_DIR", "/usr/lib/gio/modules"),
            ("GTK_PATH", &format!("{T}/../etc") as &str),
            ("GTK_PATH", &format!("{T}/./x")),
            ("GTK_PATH", &format!("{T}x/lib")),
            ("PYTHONHOME", "relative/dir"),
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
        let acc = check(&[("XDG_DATA_DIRS", &format!("{T}/usr/share"))]).unwrap();
        assert_eq!(acc.set["XDG_DATA_DIRS"], format!("{T}/usr/share"));
        let e = check(&[("XDG_DATA_DIRS", &format!("/usr/share:{T}/usr/share"))]).unwrap_err();
        assert_eq!(e.var.as_deref(), Some("XDG_DATA_DIRS"), "an entry put behind is not the form taken: the whole value is checked, and /usr/share is outside");
    }

    #[test]
    fn the_program_must_be_one_of_the_tree_and_the_only_one() {
        let mut f = frame(&[]);
        f.exe = b"/usr/bin/sh".to_vec();
        assert!(validate(&[f], &start(), &[], &progs(), &tree()).unwrap_err().reason.contains("not one of the programs"));
        let mut f = frame(&[]);
        f.exe = format!("{T}/usr/bin/other").into_bytes();
        assert!(validate(&[f], &start(), &[], &progs(), &tree()).is_err(), "a file of the tree that is not a listed program");
        assert!(validate(&[frame(&[]), frame(&[])], &start(), &[], &progs(), &tree()).unwrap_err().reason.contains("2 programs"));
        assert!(validate(&[], &start(), &[], &progs(), &tree()).unwrap_err().reason.contains("no program"));
    }

    #[test]
    fn arguments_put_in_front_are_kept_and_the_given_ones_must_follow() {
        let mut f = frame(&[]);
        f.args = vec![b"--no-splash".to_vec(), b"--fixed".to_vec()];
        let acc = validate(&[f.clone()], &start(), &["--fixed".to_string()], &progs(), &tree()).unwrap();
        assert_eq!(acc.args_prefix, vec!["--no-splash".to_string()]);
        assert!(validate(&[f.clone()], &start(), &["--other".to_string()], &progs(), &tree()).is_err());
        f.args = vec![b"/etc/passwd".to_vec()];
        assert_eq!(validate(&[f], &start(), &[], &progs(), &tree()).unwrap_err().var.as_deref(), Some("argument"));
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
        f.env.retain(|(k, _)| k != b"PATH");
        let acc = validate(&[f.clone()], &start(), &[], &progs(), &d).unwrap();
        assert_eq!(acc.program, "usr/bin/org.gimp.GIMP.Stable");
        f.argv0 = format!("{p}/usr/bin/other").into_bytes();
        assert_eq!(validate(&[f.clone()], &start(), &[], &progs(), &d).unwrap().program, "usr/bin/gimp-3.2", "another file: the file itself is run");
        f.argv0 = b"gimp".to_vec();
        assert_eq!(validate(&[f], &start(), &[], &progs(), &d).unwrap().program, "usr/bin/gimp-3.2");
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
            front: [("PATH".to_string(), vec!["/t1".to_string(), "/t2".to_string()])].into(),
            remove: vec!["R".into()],
            ..Default::default()
        };
        assert_eq!(applied_value(&acc, "PATH", Some(os(b"/usr/bin"))), Some(Some(OsString::from("/t1:/t2:/usr/bin"))));
        assert_eq!(applied_value(&acc, "PATH", None), Some(Some(OsString::from("/t1:/t2"))));
        assert_eq!(applied_value(&acc, "A", Some(os(b"0"))), Some(Some(OsString::from("1"))));
        assert_eq!(applied_value(&acc, "R", Some(os(b"x"))), Some(None));
        assert_eq!(applied_value(&acc, "OTHER", Some(os(b"x"))), None);
    }

    #[test]
    fn options_send_the_start_through_the_script() {
        assert!(args_allow_record(&[]));
        assert!(args_allow_record(&["photo.png".into(), "/home/u/b.xcf".into()]));
        assert!(!args_allow_record(&["--gimptool".into()]));
        assert!(!args_allow_record(&["a.png".into(), "-n".into()]));
        assert!(!args_allow_record(&["-dash-file.png".into()]));
    }

    #[test]
    fn records_are_written_privately_and_read_only_when_whole_and_of_this_version() {
        let store = std::env::temp_dir().join(format!("panpak-envrecord-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&store);
        let key = Key { root: "abc".into(), manifest: "m".into(), entry_dev: 1, entry_ino: 2, entry_size: 3, entry_mtime: 4, session: "wayland".into(), lang: "LANG=C".into() };
        let r = Record { version: RECORD_VERSION, key: key.clone(), accepted: Some(Accepted { program: "p".into(), ..Default::default() }), refused: None };
        write(&store, &r).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(record_path(&store, "abc")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(store.join("captured")).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(read(&store, "abc"), Some(r));
        assert_eq!(read(&store, "other"), None);
        fs::write(record_path(&store, "abc"), "version = 2\n").unwrap();
        assert_eq!(read(&store, "abc"), None, "damaged or another version: no record");
        let _ = fs::remove_dir_all(&store);
    }
}
