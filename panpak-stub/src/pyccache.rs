// SPDX-License-Identifier: MIT OR Apache-2.0
//! The compiled Python files of a tree (PANPAK-FORMAT.md §7.6): a folder of the store per tree, `<store>/pyc/<root>/`, that the app reads through
//! `PYTHONPYCACHEPREFIX` and cannot write (it is in the view read-only, with a Landlock rule for reading only). The stub fills it at the starts of a
//! version until it is complete: one process, in a sealed view (no network, no home, no socket, no bus; only the folder can be written), runs the
//! Python of the tree with the script below (code of Panpak, not of the app), which compiles first the files that the programs of the tree import
//! (read with `ast`, no code of the app is run) at normal priority, in one process, then the rest at the lowest priority. Every `.pyc` is written to a
//! temporary file and renamed, and is of the checked-hash kind: a file the app reads is whole, and one whose source changed is not used. When the
//! process has ended well, the folder is synced to the disk (`syncfs`) and then the mark `.complete` is written; from then on nothing is started.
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

/// The folders of the store for the compiled Python files.
pub fn base(store: &Path) -> PathBuf {
    store.join("pyc")
}

/// The folder of a tree.
pub fn folder(store: &Path, root: &str) -> PathBuf {
    base(store).join(root)
}

/// What a start finds for its tree.
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    /// The folder is complete: the app gets it, nothing is started.
    Complete(PathBuf),
    /// The folder is not complete: the app gets it as it is, and the compile is started with this Python of the tree.
    Pending(PathBuf, PathBuf),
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
    if entries.iter().any(|e| e.path == Path::new("usr/bin/python3") && usable(e)) {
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
    let Some(py) = python else { return State::NoPython };
    let dir = folder(store, root);
    if dir.join(COMPLETE).is_file() {
        return State::Complete(dir);
    }
    if fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).is_err() {
        return State::NoPython;
    }
    State::Pending(dir, tree.join(py))
}

/// The script, run by the Python of the tree as `python -c SCRIPT <folder> <tree>` (a third argument, for a test, names a file for the list of the first
/// files). One process: the measures of the files first (GIMP 3.2: 1.05 s with one process, 1.16 s with a pool) give no reason for more. It runs no code of the app: it reads the sources and compiles them.
/// The files first: every `.py` of the tree with a Python shebang (the programs), the modules they import (followed through the folders of `sys.path` that
/// are in the tree, and relative imports), and the modules Python and `gi` load by name (`encodings`, `gi._option` and the like), which a reading of
/// the imports does not see. Then the rest of the `.py` of the tree, at the lowest priority. A file whose `.pyc` is already right (checked-hash, the hash
/// of its source) is left alone, so a start after an interrupted one goes on where it stopped.
pub const SCRIPT: &str = r#"
import ast, os, sys, importlib.util, py_compile
prefix, root = sys.argv[1], os.path.realpath(sys.argv[2])
sys.pycache_prefix = prefix
sys.dont_write_bytecode = True
CH = py_compile.PycInvalidationMode.CHECKED_HASH
def inside(p):
    p = os.path.realpath(p)
    return p == root or p.startswith(root + os.sep)
paths = [p for p in sys.path if p and os.path.isdir(p) and inside(p)]
# What the interpreter loads by itself at its start (the codecs and `site`, whose imports are followed), and, when the tree has `gi`, its private modules
# and pycairo (PyGObject loads them by name).
FIXED = ['site', 'encodings', 'encodings.aliases', 'encodings.utf_8', 'encodings.utf_8_sig', 'encodings.latin_1', 'encodings.ascii']
def pyfiles():
    for d, subs, fs in os.walk(root):
        subs[:] = sorted(s for s in subs if not s.startswith('.') and s != '__pycache__')
        for f in sorted(fs):
            if f.endswith('.py'):
                yield os.path.join(d, f)
def shebang(p):
    try:
        with open(p, 'rb') as h:
            line = h.readline(256)
        return line.startswith(b'#!') and b'python' in line
    except OSError:
        return False
def resolve(name, bases):
    for base in bases:
        cur, out = base, []
        parts = name.split('.')
        for i, part in enumerate(parts):
            pkg = os.path.join(cur, part)
            if os.path.isfile(os.path.join(pkg, '__init__.py')):
                out.append(os.path.join(pkg, '__init__.py'))
                cur = pkg
            elif i == len(parts) - 1 and os.path.isfile(pkg + '.py'):
                out.append(pkg + '.py')
            else:
                out = None
                break
        if out:
            return out
    return []
def imported(path):
    try:
        with open(path, 'rb') as h:
            t = ast.parse(h.read(), path)
    except (SyntaxError, ValueError, OSError, MemoryError, RecursionError):
        return []
    found = []
    for n in ast.walk(t):
        if isinstance(n, ast.Import):
            found += [(a.name, None) for a in n.names]
        elif isinstance(n, ast.ImportFrom):
            if n.level:
                base = os.path.dirname(path)
                for _ in range(n.level - 1):
                    base = os.path.dirname(base)
                mods = ([n.module] if n.module else []) + [((n.module + '.') if n.module else '') + a.name for a in n.names if a.name != '*']
                found += [(m, [base]) for m in mods]
            elif n.module:
                found += [(n.module, None)] + [(n.module + '.' + a.name, None) for a in n.names if a.name != '*']
    return found
all_py = list(pyfiles())
first, seen = [], set()
# The programs: a `.py` with a Python shebang outside the folders of `sys.path` (a module of a library may have a shebang too, and is not a program).
in_paths = lambda p: any(p.startswith(d.rstrip(os.sep) + os.sep) for d in paths)
todo = [p for p in all_py if shebang(p) and not in_paths(p)]
for n in FIXED:
    todo += resolve(n, paths)
for d in paths:
    gi = os.path.join(d, 'gi')
    if os.path.isfile(os.path.join(gi, '__init__.py')):
        todo += sorted(os.path.join(gi, f) for f in os.listdir(gi) if f.startswith('_') and f.endswith('.py'))
        # PyGObject loads pycairo by name, for its foreign cairo structures
        todo += resolve('cairo', paths)
while todo:
    f = todo.pop()
    if f in seen:
        continue
    seen.add(f)
    first.append(f)
    own = [os.path.dirname(f)]
    for name, bases in imported(f):
        for g in resolve(name, bases if bases is not None else own + paths):
            if g not in seen:
                todo.append(g)
def right(src, cfile):
    try:
        with open(cfile, 'rb') as h:
            head = h.read(16)
        if len(head) == 16 and int.from_bytes(head[4:8], 'little') == 3:
            with open(src, 'rb') as h:
                return head[8:16] == importlib.util.source_hash(h.read())
    except OSError:
        pass
    return False
def compile_one(pair):
    src, cfile = pair
    try:
        if not right(src, cfile):
            py_compile.compile(src, cfile=cfile, doraise=True, invalidation_mode=CH, quiet=2)
        return 1
    except Exception:
        return 0
pairs = [(p, importlib.util.cache_from_source(p)) for p in first]
if len(sys.argv) > 3:
    with open(sys.argv[3], 'w') as h:
        h.write('\n'.join(os.path.relpath(p, root) for p in first) + '\n')
import time
t0 = time.monotonic()
print('first', len(pairs), sum(map(compile_one, pairs)), '%.2f s' % (time.monotonic() - t0), flush=True)
try:
    os.sched_setscheduler(0, os.SCHED_IDLE, os.sched_param(0))
except Exception:
    pass
try:
    import ctypes
    ctypes.CDLL(None, use_errno=True).syscall(251, 1, 0, 3 << 13)
except Exception:
    pass
try:
    os.nice(19)
except Exception:
    pass
rest = [(p, importlib.util.cache_from_source(p)) for p in all_py if p not in seen]
print('rest', len(rest), sum(map(compile_one, rest)), flush=True)
"#;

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
    /// The environment of the start of the app (its library path, and what its record sets).
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

/// Start the compile in a thread of this process, unless another start holds the lock of the tree (it is compiling). The view of the compile ends with this
/// process (`--die-with-parent`); the next start goes on. Returns whether a compile was started.
pub fn start(c: Compile) -> bool {
    let lock_path = base(c.store).join(format!("{}.lock", c.root));
    let Ok(lock) = fs::OpenOptions::new().create(true).truncate(false).write(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&lock_path) else { return false };
    // SAFETY: flock on a descriptor owned by `lock`.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return false;
    }
    let Ok((mut cmd, job_fd)) = command(&c) else { return false };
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
    let Ok(mut child) = cmd.spawn() else { return false };
    let dir = c.dir.clone();
    std::thread::spawn(move || {
        let _lock = lock;
        let ok = child.wait().is_ok_and(|s| s.success());
        drop(job_fd);
        if ok {
            mark_complete(&dir);
        }
    });
    true
}

/// Sync the folder to the disk, then write the mark (a test can stop before the mark: `PANPAK_TEST_PYC_NO_MARK`).
fn mark_complete(dir: &Path) {
    if std::env::var_os("PANPAK_TEST_PYC_NO_MARK").is_some() {
        return;
    }
    let Ok(d) = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir) else { return };
    // SAFETY: syncfs on a descriptor owned by `d`.
    if unsafe { libc::syncfs(d.as_raw_fd()) } != 0 {
        return;
    }
    let tmp = dir.join(".complete.tmp");
    let _ = fs::remove_file(&tmp);
    let written = fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&tmp).and_then(|mut f| f.write_all(b"complete\n").and_then(|_| f.sync_all()));
    if written.is_ok() {
        let _ = fs::rename(&tmp, dir.join(COMPLETE));
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

/// The bubblewrap command of the sealed view: the tree and the folders of the store read-only, the folder of the compiled files writable, no network,
/// no home, no socket, no bus; the inner stub applies Landlock and the seccomp filter, then runs the Python of the tree with the script.
fn command(c: &Compile) -> Result<(Command, OwnedFd)> {
    let stub = std::env::current_exe().context("path of the stub")?;
    let canon = |q: &Path| fs::canonicalize(q).unwrap_or_else(|_| q.to_path_buf());
    let tree = canon(c.tree);
    let mut binds = vec![view::Bind { path: tree.clone(), rw: false }, view::Bind { path: canon(&stub), rw: false }];
    binds.extend(c.store_paths.iter().filter(|q| q.exists()).map(|q| view::Bind { path: canon(q), rw: false }));
    binds.push(view::Bind { path: c.dir.clone(), rw: true });
    let mut env_set: Vec<(String, String)> = c.env_set.iter().filter(|(k, _)| k != VAR && k != "PYTHONDONTWRITEBYTECODE").cloned().collect();
    env_set.retain(|(k, _)| k != panpak_core::envrecord::RECORD_FD_VAR);
    let job = view::Job {
        version: view::JOB_VERSION,
        tree: c.tree.to_path_buf(),
        manifest: c.man.clone(),
        rw: vec![c.dir.clone()],
        ro: Vec::new(),
        sockets: Vec::new(),
        allow_unfiltered: false,
        home_list: None,
        exec: Vec::new(),
        open: None,
        program: c.python.clone(),
        args: vec!["-c".into(), SCRIPT.into(), c.dir.to_string_lossy().into_owned(), tree.to_string_lossy().into_owned()],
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
        runtime_dir: None,
        sockets: Vec::new(),
        ro_run_dirs: Vec::new(),
        x11: Vec::new(),
        home: None,
        private_home: None,
        layers: view::Layers::default(),
        binds: view::merge_binds(binds),
        mounts: Vec::new(),
        symlinks: Vec::new(),
        tmp_size: view::TMP_SIZE,
        var_tmp: None,
        watch_tmp: None,
        shared_shm: None,
        x11_access: false,
        no_network: true,
        tree_link: Some(c.tree.to_path_buf()),
        stub,
        fd: job_fd.as_raw_fd(),
    };
    let mut cmd = Command::new(panpak_core::BWRAP);
    cmd.args(view::bwrap_args(&plan)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok((cmd, job_fd))
}

