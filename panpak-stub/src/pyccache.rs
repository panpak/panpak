// SPDX-License-Identifier: MIT OR Apache-2.0
//! The compiled Python files of a tree (PANPAK-FORMAT.md §7.6): a folder of the store per tree, `<store>/pyc/<root>/`, that the app reads through
//! `PYTHONPYCACHEPREFIX` and cannot write (it is in the view read-only, with a Landlock rule for reading only). The stub fills it at the starts of a
//! version until it is complete: one process, in a sealed view (no network, no home, no socket, no bus; only the folder can be written), runs the
//! interpreter of the tree (a file of the package) as `python -I -S -c <script>`: isolated from the environment and without `site`, so no `.pth` file and
//! no `sitecustomize` of the tree runs. The script (code of Panpak) compiles first, at normal priority, the files that the programs of the tree import
//! (the list `<store>/pyc/<root>.first`, made by `panpak_core::pyfirst` when the tree is made, without running anything of the tree), then the rest at
//! the lowest priority. Every `.pyc` is written to a temporary file and renamed, and is of the
//! checked-hash kind: a file the app reads is whole, and one whose source changed is not used. When the process has ended well, the folder is synced to
//! the disk (`syncfs`) and then the mark `.complete` is written; from then on nothing is started. A Python older than 3.8 (no prefix) or a compile that
//! fails `MAX_FAILURES` times in a row gets the mark `.stopped`.
use crate::view;
use anyhow::{Context, Result};
use std::{
    fs,
    io::Write,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The variable that points the Python of the app at the folder.
pub const VAR: &str = "PYTHONPYCACHEPREFIX";
/// The mark of a complete folder, written after `syncfs`.
pub const COMPLETE: &str = ".complete";
/// The mark of a folder whose compile stopped for good: the Python of the tree is older than 3.8 (it does not read `PYTHONPYCACHEPREFIX`), or the
/// compile failed `MAX_FAILURES` times in a row. Nothing is started any more; `panpak doctor --fix` takes the folder away and the next start tries again.
pub const STOPPED: &str = ".stopped";
/// How many compiles in a row may fail before the folder is stopped.
pub const MAX_FAILURES: u32 = 3;
/// The exit status of the script when the Python of the tree is too old for a prefix: nothing to compile.
const TOO_OLD: i32 = 3;
/// The exit status of the script after the first files only (the test mode `first-only`): neither a mark nor a failure.
const FIRST_ONLY: i32 = 4;

/// The folders of the store for the compiled Python files.
pub fn base(store: &Path) -> PathBuf {
    store.join("pyc")
}

/// The folder of a tree.
pub fn folder(store: &Path, root: &str) -> PathBuf {
    base(store).join(root)
}

/// The list of the first Python files of a tree: `<store>/pyc/<root>.first`.
pub fn first_list(store: &Path, root: &str) -> PathBuf {
    base(store).join(format!("{root}.first"))
}

/// The `.py` regular files of a signed index, relative to the tree.
pub fn py_files(entries: &[panpak_core::Entry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| matches!(e.kind, panpak_core::Kind::File { .. }))
        .filter_map(|e| {
            e.path
                .to_str()
                .filter(|p| p.ends_with(".py"))
                .map(String::from)
        })
        .collect()
}

/// The list of the first files, from the tree and its index (`panpak_core::pyfirst`), one relative path per line.
fn compute_first(tree: &Path, files: &[String]) -> String {
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut text = panpak_core::pyfirst::first_files(tree, &refs).join("\n");
    text.push('\n');
    text
}

/// Write the list of the first files of a tree just made (the install, or a start that made it), when the tree has a Python: the start then gives it to
/// the compile, ready. Written to a temporary file and renamed; a list that is missing or lost is made again by the compile.
pub fn write_first(store: &Path, root: &str, tree: &Path, entries: &[panpak_core::Entry]) {
    if python_in_index(entries).is_none() || first_list(store, root).is_file() {
        return;
    }
    let text = compute_first(tree, &py_files(entries));
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(base(store))
        .is_err()
    {
        return;
    }
    let tmp = base(store).join(format!("{root}.first.tmp"));
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    if written.is_ok() {
        let _ = fs::rename(&tmp, first_list(store, root));
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// Whether the view gives `dir` read-only: under a read-only bind and under no writable one. When it does not (the folder went away between the
/// decision of the start and the view), the start does not give the app the variable (PANPAK-FORMAT.md §7.6).
pub fn bound_read_only(dir: &Path, binds: &[view::Bind]) -> bool {
    binds.iter().any(|b| !b.rw && dir.starts_with(&b.path))
        && !binds.iter().any(|b| b.rw && dir.starts_with(&b.path))
}

/// What a start finds for its tree.
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    /// The folder is complete: the app gets it, nothing is started.
    Complete(PathBuf),
    /// The folder is not complete: the app gets it as it is, and the compile is started with this Python of the tree.
    Pending(PathBuf, PathBuf),
    /// The compile stopped for good (`STOPPED`): the app gets the folder as it is, nothing is started.
    Stopped(PathBuf),
    /// The tree has no Python (the signed index says so): nothing at all, and nothing is read.
    NoPython,
}

/// The Python of a tree, from its signed index (already read for the start, so an app without Python costs no read): `usr/bin/python3`, else the
/// highest `usr/bin/python3.N`, a file that the index marks as ELF or a link of the tree.
pub fn python_in_index(entries: &[panpak_core::Entry]) -> Option<PathBuf> {
    let usable = |e: &panpak_core::Entry| match &e.kind {
        panpak_core::Kind::File { .. } => e.info.is_elf(),
        panpak_core::Kind::Link(_) => true,
        panpak_core::Kind::Dir => false,
    };
    if entries
        .iter()
        .any(|e| e.path == Path::new("usr/bin/python3") && usable(e))
    {
        return Some(PathBuf::from("usr/bin/python3"));
    }
    entries
        .iter()
        .filter(|e| usable(e))
        .filter_map(|e| {
            let name = e.path.strip_prefix("usr/bin").ok()?.to_str()?;
            let minor: u32 = name.strip_prefix("python3.")?.parse().ok()?;
            Some((minor, e.path.clone()))
        })
        .max_by_key(|(m, _)| *m)
        .map(|(_, p)| p)
}

/// The state of the folder of `root` for a tree whose Python is `python` (relative to the tree, from `python_in_index`). A start with a complete folder
/// makes one `stat`; an app without Python makes none.
pub fn state(store: &Path, root: &str, tree: &Path, python: Option<&Path>) -> State {
    let Some(py) = python else {
        return State::NoPython;
    };
    let dir = folder(store, root);
    if dir.join(COMPLETE).is_file() {
        return State::Complete(dir);
    }
    if dir.join(STOPPED).is_file() {
        return State::Stopped(dir);
    }
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .is_err()
    {
        return State::NoPython;
    }
    State::Pending(dir, tree.join(py))
}

/// The script, in three parts (`script()`), run by the Python of the tree as `python -I -S -c <script> <folder> <tree>`, with the list of the first files on its standard input
/// (paths relative to the tree, one per line, made by `panpak_core::pyfirst` when the tree was made). One process: the measures of the first files (GIMP
/// 3.2: 1.05 s with one process, 1.16 s with a pool) give no reason for more. It compiles the listed files at normal priority, in their order, then every
/// other `.py` of the tree at the lowest priority. A file whose `.pyc` is already right (this Python's magic, checked-hash, the hash of its source, a body
/// that loads) is left alone, so a start after an interrupted one goes on where it stopped.
///
/// The path of a `.pyc` copies the path of its source, so each source is named as the app names it: the tree by the path the stub gives the app, and a
/// file under a folder of `sys.path` by the name this interpreter gives that folder (the app runs the same interpreter at the same path, so it computes the
/// same `sys.prefix`). No path is resolved to its real form.
const SCRIPT_HEAD: &str = r#"
import os, sys
if sys.version_info < (3, 8):
    sys.exit(3)
import importlib.util, marshal, py_compile, site
prefix, tree = sys.argv[1], sys.argv[2].rstrip('/')
"#;
/// The script after its arguments are read, up to the end of the listed files.
const SCRIPT_FIRST: &str = r#"sys.pycache_prefix = prefix
sys.dont_write_bytecode = True
real_tree = os.path.realpath(tree)
names = {}
for d in list(sys.path) + site.getsitepackages():
    if d and os.path.isdir(d):
        names.setdefault(os.path.realpath(d), d)
longest = sorted(names, key=len, reverse=True)
def as_app(rel):
    real = os.path.join(real_tree, rel)
    for r in longest:
        if real.startswith(r + os.sep):
            return names[r] + real[len(r):]
    return os.path.join(tree, rel)
MAGIC = importlib.util.MAGIC_NUMBER
try:
    from importlib._bootstrap_external import _code_to_hash_pyc, _write_atomic
except ImportError:
    _code_to_hash_pyc = _write_atomic = None
def right(data, source):
    # Kept only when the whole file is right: a power cut can leave a header without its body, and Python does not fall back to the source for a body
    # it cannot load.
    try:
        if len(data) > 16 and data[:4] == MAGIC and int.from_bytes(data[4:8], 'little') == 3 and data[8:16] == importlib.util.source_hash(source):
            return type(marshal.loads(data[16:])).__name__ == 'code'
    except (ValueError, EOFError, TypeError):
        pass
    return False
def one(src):
    cfile = importlib.util.cache_from_source(src)
    try:
        with open(src, 'rb') as h:
            source = h.read()
    except OSError:
        return
    try:
        with open(cfile, 'rb') as h:
            if right(h.read(), source):
                return
    except OSError:
        pass
    try:
        if _code_to_hash_pyc and _write_atomic:
            os.makedirs(os.path.dirname(cfile), exist_ok=True)
            _write_atomic(cfile, _code_to_hash_pyc(compile(source, src, 'exec', dont_inherit=True), importlib.util.source_hash(source), True), 0o644)
        else:
            py_compile.compile(src, cfile=cfile, doraise=True, invalidation_mode=py_compile.PycInvalidationMode.CHECKED_HASH, quiet=2)
    except Exception:
        pass
def usable(rel):
    parts = rel.split('/')
    return rel.endswith('.py') and not rel.startswith('/') and '..' not in parts and '' not in parts
first = [l for l in sys.stdin.read().splitlines() if usable(l)]
done = set(first)
for rel in first:
    one(as_app(rel))
"#;
/// The script after the listed files: the rest, at the lowest priority.
const SCRIPT_REST: &str = r#"try:
    os.sched_setscheduler(0, os.SCHED_IDLE, os.sched_param(0))
except Exception:
    pass
try:
    # ioprio_set(IOPRIO_WHO_PROCESS, 0, the class idle): the number of the call differs between architectures
    import ctypes, platform
    nr = {'x86_64': 251, 'aarch64': 30}.get(platform.machine())
    if nr:
        ctypes.CDLL(None, use_errno=True).syscall(nr, 1, 0, 3 << 13)
except Exception:
    pass
try:
    os.nice(19)
except Exception:
    pass
for d, subs, fs in os.walk(tree):
    subs[:] = sorted(s for s in subs if not s.startswith('.') and s != '__pycache__')
    for f in sorted(fs):
        if f.endswith('.py'):
            rel = os.path.relpath(os.path.join(d, f), tree)
            if rel not in done:
                one(as_app(rel))
"#;

/// The script of a release: the three parts, nothing else.
#[cfg(not(feature = "failpoints"))]
fn script() -> String {
    [SCRIPT_HEAD, SCRIPT_FIRST, SCRIPT_REST].concat()
}

/// The script of a test build (feature `failpoints`, never in a release; `scripts/check-no-failpoints.sh` checks it): the test mode of
/// `PANPAK_TEST_PYC_MODE` is the third argument. `fail` ends at once with a failure; `probe` writes what the sealed view shows (`probe.json` in the
/// folder) and goes on; `first-only` ends after the listed files.
#[cfg(feature = "failpoints")]
fn script() -> String {
    const TEST_START: &str = r#"
mode = sys.argv[3] if len(sys.argv) > 3 else ''
if mode == 'fail':
    sys.exit(5)
if mode == 'probe':
    import json
    with open('/proc/net/dev') as h:
        net = [l.split(':')[0].strip() for l in h.readlines()[2:]]
    seen = {p: os.path.exists(p) for p in os.environ.get('PYCTEST_PROBE_PATHS', '').split(':') if p}
    with open(os.path.join(prefix, 'probe.json'), 'w') as h:
        json.dump({'net': net, 'env': sorted(os.environ), 'seen': seen, 'flags': [sys.flags.isolated, sys.flags.no_site]}, h)
"#;
    const TEST_AFTER_FIRST: &str = r#"
if mode == 'first-only':
    sys.exit(4)
"#;
    [
        SCRIPT_HEAD,
        TEST_START,
        SCRIPT_FIRST,
        TEST_AFTER_FIRST,
        SCRIPT_REST,
    ]
    .concat()
}

/// The test mode for the script, from `PANPAK_TEST_PYC_MODE` (a test build only).
#[cfg(feature = "failpoints")]
fn test_mode() -> Option<String> {
    std::env::var("PANPAK_TEST_PYC_MODE")
        .ok()
        .filter(|m| ["first-only", "fail", "probe"].contains(&m.as_str()))
}

#[cfg(not(feature = "failpoints"))]
fn test_mode() -> Option<String> {
    None
}

/// What the compile needs from the start.
pub struct Compile<'a> {
    pub store: &'a Path,
    pub root: &'a str,
    pub tree: &'a Path,
    pub man: &'a panpak_core::Manifest,
    pub dir: PathBuf,
    pub python: PathBuf,
    /// Folders of the store that the Python of the tree reads (the farm, the loader).
    pub store_paths: Vec<PathBuf>,
    /// The `.py` files of the index, to make the list of the first files when it is missing (`py_files`).
    pub py_files: Vec<String>,
    /// The environment of the start of the app (its library path, and what its record sets).
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

/// Start the compile in a thread of this process, unless another start holds the lock of the tree (it is compiling). The view of the compile ends with this
/// process (`--die-with-parent`); the next start goes on. Returns whether a compile was started.
pub fn start(c: Compile) -> bool {
    let lock_path = base(c.store).join(format!("{}.lock", c.root));
    let Ok(lock) = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&lock_path)
    else {
        return false;
    };
    // SAFETY: flock on a descriptor owned by `lock`.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return false;
    }
    let Ok((mut cmd, job_fd)) = command(&c) else {
        return false;
    };
    let inherit = job_fd.as_raw_fd();
    // SAFETY: only fcntl, which is async-signal-safe, between fork and exec: the job is inheritable in the child that becomes bubblewrap, and nowhere else.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(move || {
            if libc::fcntl(inherit, libc::F_SETFD, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let dir = c.dir.clone();
    let fails = base(c.store).join(format!("{}.fails", c.root));
    let list = first_list(c.store, c.root);
    let (tree, files) = (c.tree.to_path_buf(), c.py_files);
    std::thread::spawn(move || {
        let _lock = lock;
        // The list made when the tree was made; a tree made before it existed gets it here, in this thread, while the app starts.
        let first = fs::read_to_string(&list).unwrap_or_else(|_| compute_first(&tree, &files));
        let Ok(mut child) = cmd.spawn() else { return };
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(first.as_bytes());
        }
        let status = child.wait().ok().and_then(|s| s.code());
        drop(job_fd);
        match status {
            Some(0) => {
                let _ = fs::remove_file(&fails);
                mark(&dir, COMPLETE);
            }
            Some(TOO_OLD) => mark(&dir, STOPPED),
            Some(FIRST_ONLY) => {}
            // A failure (the view or the interpreter could not run, the disk is full): counted; after MAX_FAILURES in a row the folder is stopped.
            // An end by a signal is not counted: that is the app ending (`--die-with-parent`), and the next start goes on.
            Some(_) => {
                let n = fs::read_to_string(&fails)
                    .ok()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                    .unwrap_or(0)
                    + 1;
                if n >= MAX_FAILURES {
                    let _ = fs::remove_file(&fails);
                    mark(&dir, STOPPED);
                } else {
                    let _ = fs::write(&fails, n.to_string());
                }
            }
            None => {}
        }
    });
    true
}

/// Sync the folder to the disk, then write the mark `name` (a test build can stop before the mark: `PANPAK_TEST_PYC_NO_MARK`).
fn mark(dir: &Path, name: &str) {
    #[cfg(feature = "failpoints")]
    if std::env::var_os("PANPAK_TEST_PYC_NO_MARK").is_some() {
        return;
    }
    let Ok(d) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
    else {
        return;
    };
    // SAFETY: syncfs on a descriptor owned by `d`.
    if unsafe { libc::syncfs(d.as_raw_fd()) } != 0 {
        return;
    }
    let tmp = dir.join(format!("{name}.tmp"));
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(name.as_bytes()).and_then(|_| f.sync_all()));
    if written.is_ok() {
        let _ = fs::rename(&tmp, dir.join(name));
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// The bubblewrap command of the sealed view: the tree and the folders of the store read-only, the folder of the compiled files writable, no network,
/// no home, no socket, no bus; the inner stub applies Landlock and the seccomp filter, then runs the Python of the tree with the script.
fn command(c: &Compile) -> Result<(Command, OwnedFd)> {
    let stub = std::env::current_exe().context("path of the stub")?;
    let canon = |q: &Path| fs::canonicalize(q).unwrap_or_else(|_| q.to_path_buf());
    // The tree and the folders of the store are mounted where the view of the app shows them (below the folder of the mounts of the home when the
    // store is in the home, `view::store_place`), and the script is given those paths: the paths of the `.pyc` copy the paths of the sources as the
    // app reads them.
    let home = dirs::home_dir()
        .and_then(|h| fs::canonicalize(h).ok())
        .filter(|h| h.is_dir() && h != Path::new("/"));
    let alias = home.as_deref().and_then(view::home_alias);
    let at = |q: &Path| view::store_place(home.as_deref(), alias.as_deref(), q);
    let binds = vec![view::Bind {
        path: canon(&stub),
        rw: false,
    }];
    let mut mounts = vec![view::Mount::ro(canon(c.tree), at(&canon(c.tree)))];
    // A path below the tree is in the view with the tree, and is not resolved on the host (a link on its way could lead out of it).
    mounts.extend(
        c.store_paths
            .iter()
            .filter(|q| !q.starts_with(c.tree) && q.exists())
            .map(|q| view::Mount::ro(canon(q), at(&canon(q)))),
    );
    let mut binds = binds;
    binds.push(view::Bind {
        path: c.dir.clone(),
        rw: true,
    });
    let mut env_set: Vec<(String, String)> = c
        .env_set
        .iter()
        .filter(|(k, _)| k != VAR && k != "PYTHONDONTWRITEBYTECODE")
        .cloned()
        .collect();
    env_set.retain(|(k, _)| k != panpak_core::envrecord::RECORD_FD_VAR);
    // The compile needs no sandbox of the app, and gets nothing of its rights.
    let mut manifest = c.man.clone();
    panpak_core::inner_sandbox::leave_out(&mut manifest);
    let job = view::Job {
        version: view::JOB_VERSION,
        tree: at(&canon(c.tree)),
        manifest,
        rw: vec![c.dir.clone()],
        ro: Vec::new(),
        sockets: Vec::new(),
        allow_unfiltered: false,
        home_list: None,
        cameras: Vec::new(),
        // No display in the view of the compile (no X11, no network): the scope of abstract sockets stays on (PANPAK-FORMAT.md §9).
        x11_path: Some(String::new()),
        sound_dir: None,
        exec: Vec::new(),
        own_else: None,
        stay: false,
        open: None,
        program: at(&c.python),
        args: {
            let mut a: Vec<String> = vec![
                "-I".into(),
                "-S".into(),
                "-c".into(),
                script(),
                c.dir.to_string_lossy().into_owned(),
                at(c.tree).to_string_lossy().into_owned(),
            ];
            a.extend(test_mode());
            a
        },
        env_set,
        env_remove: c.env_remove.clone(),
        dbus_wait: None,
    };
    let fd = view::job_memfd(&job)?;
    // SAFETY: the memfd was just made; it is closed when this value goes. Close-on-exec here, inheritable in the child only.
    let job_fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: fcntl on a descriptor owned here.
    unsafe { libc::fcntl(job_fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    let plan = view::ViewPlan {
        root: view::root_layout(Path::new("/")),
        hidden: Vec::new(),
        runtime_dir: None,
        sockets: Vec::new(),
        ro_run_dirs: Vec::new(),
        x11: Vec::new(),
        home: None,
        home_alias: None,
        private_home: None,
        layers: view::Layers::default(),
        binds: view::merge_binds(binds),
        mounts,
        symlinks: Vec::new(),
        tmp_size: view::TMP_SIZE,
        shared_tmp: None,
        var_tmp: None,
        watch_tmp: None,
        shared_shm: None,
        x11_access: false,
        no_network: true,
        tree_link: Some(at(&canon(c.tree))),
        cameras: Vec::new(),
        env: Vec::new(),
        own_sandbox: false,
        stub,
        fd: job_fd.as_raw_fd(),
        systemd_run: None,
    };
    plan.check()?;
    let mut cmd = panpak_core::bwrap_command()?;
    cmd.args(view::bwrap_args(&plan))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok((cmd, job_fd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_needs_a_read_only_bind() {
        let dir = Path::new("/h/.local/share/panpak/pyc/abc");
        let ro = |p: &str| view::Bind {
            path: PathBuf::from(p),
            rw: false,
        };
        let rw = |p: &str| view::Bind {
            path: PathBuf::from(p),
            rw: true,
        };
        assert!(bound_read_only(
            dir,
            &[ro("/h/.local/share/panpak/pyc/abc")]
        ));
        // the folder was not bound (it went away): no variable
        assert!(!bound_read_only(
            dir,
            &[ro("/h/.local/share/panpak/trees/abc")]
        ));
        assert!(!bound_read_only(dir, &[]));
        // a writable bind over it (the home, a folder the app may write) wins over the read-only one
        assert!(!bound_read_only(
            dir,
            &[ro("/h/.local/share/panpak/pyc/abc"), rw("/h")]
        ));
        // a name that only starts the same is not under it
        assert!(!bound_read_only(
            dir,
            &[ro("/h/.local/share/panpak/pyc/ab")]
        ));
    }
}
