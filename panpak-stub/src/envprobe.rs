// SPDX-License-Identifier: MIT OR Apache-2.0
//! The probe of the start script (PANPAK-FORMAT.md §7.5): once per version, the entry script runs in a minimal isolated view of the app, with this
//! stub mounted read-only over every program of the tree; the copy of the stub that the script runs (the recorder) writes what it was given on a pipe
//! and ends. See `panpak_core::envrecord` for what is taken and how it is checked.
use crate::view;
use anyhow::{ensure, Context, Result};
use std::{
    io::Read,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How long the script has to reach its program; a script that waits for something (a dialog, the network) gets no record and runs as before.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// What the probe needs from the start that is being prepared.
pub struct Probe<'a> {
    pub tree: &'a Path,
    pub man: &'a panpak_core::Manifest,
    /// The programs of the tree (relative paths), from `.panpak/modules`.
    pub programs: &'a [String],
    /// The private folders of the app on the host, and the home they are seen at in the view (None: no view of the home).
    pub host_dirs: &'a panpak_core::AppDirs,
    pub home: Option<PathBuf>,
    pub runtime_dir: Option<&'a Path>,
    /// Folders of the store the program reads (the farm, the library folders).
    pub store_paths: &'a [PathBuf],
    /// The command of the start as the stub built it: the entry script and the environment.
    pub entry: &'a Path,
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    /// The fixed arguments of the manifest (the probe gives no argument of the person).
    pub launch_args: &'a [String],
}

/// The recorder: this stub, mounted over a program of the tree in the probe, started by the start script. When `PANPAK_ENV_RECORD_FD` names a descriptor and
/// this process is a file of a tree of the store, write what it was given there and end with 0. Returns None when it is not the recorder.
pub fn recorder() -> Option<i32> {
    let fd: i32 = std::env::var(panpak_core::envrecord::RECORD_FD_VAR).ok()?.parse().ok().filter(|fd| *fd > 2)?;
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    // Only a copy that runs as a file of a tree (`.../trees/<root>/...`), never the stub at its own place: a variable left in an environment does not turn
    // a start into a recorder.
    let in_tree = exe.ancestors().any(|a| a.parent().and_then(Path::file_name).is_some_and(|n| n == "trees") && a.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit())));
    if !in_tree {
        return None;
    }
    let frame = panpak_core::envrecord::encode(&panpak_core::envrecord::observe_self());
    // SAFETY: the descriptor was given by the outer stub for this; it is written once and dropped.
    let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
    let ok = std::io::Write::write_all(&mut f, &frame).is_ok();
    Some(if ok { 0 } else { 1 })
}

/// Run the probe and return what the recorder wrote (or why nothing could be read).
pub fn run(p: &Probe) -> Result<Vec<u8>, String> {
    run_inner(p).map_err(|e| panpak_core::err_text(&e))?
}

fn run_inner(p: &Probe) -> Result<Result<Vec<u8>, String>> {
    let stub = std::env::current_exe().context("path of the stub")?;
    let canon = |q: &Path| std::fs::canonicalize(q).unwrap_or_else(|_| q.to_path_buf());
    let tree = canon(p.tree);
    // The pipe: the read end stays here, the write end goes through bubblewrap to the recorder.
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 writes two descriptors into the array.
    ensure!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0, "pipe: {}", std::io::Error::last_os_error());
    // SAFETY: both were just made and are owned here.
    let (read_end, write_end) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // SAFETY: fcntl on a descriptor owned here: the write end is inherited by bubblewrap and what it runs.
    unsafe { libc::fcntl(write_end.as_raw_fd(), libc::F_SETFD, 0) };

    let mut binds = vec![view::Bind { path: tree.clone(), rw: false }, view::Bind { path: canon(&stub), rw: false }];
    binds.extend(p.store_paths.iter().filter(|q| q.exists()).map(|q| view::Bind { path: canon(q), rw: false }));
    let private = p.home.as_ref().map(|_| view::PrivateHome { data: p.host_dirs.root.clone(), cache: p.host_dirs.cache.clone() });
    let mounts: Vec<view::Mount> = p.programs.iter().map(|rel| view::Mount::ro(stub.clone(), tree.join(rel))).collect();
    let mut env_set = p.env_set.clone();
    env_set.retain(|(k, _)| k != panpak_core::envrecord::RECORD_FD_VAR);
    env_set.push((panpak_core::envrecord::RECORD_FD_VAR.to_string(), write_end.as_raw_fd().to_string()));
    let mut rw: Vec<PathBuf> = p.home.iter().cloned().collect();
    rw.extend(p.runtime_dir.map(Path::to_path_buf));
    if p.home.is_none() {
        rw.extend(p.host_dirs.roots().iter().map(|r| r.to_path_buf()));
    }
    let job = view::Job {
        version: view::JOB_VERSION,
        tree: p.tree.to_path_buf(),
        manifest: p.man.clone(),
        rw,
        ro: Vec::new(),
        sockets: Vec::new(),
        allow_unfiltered: false,
        home_list: None,
        exec: Vec::new(),
        open: None,
        program: p.entry.to_path_buf(),
        args: p.launch_args.to_vec(),
        env_set,
        env_remove: p.env_remove.clone(),
        dbus_wait: None,
    };
    let fd = view::job_memfd(&job)?;
    // SAFETY: the memfd was just made; it is closed when this value goes.
    let job_fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let plan = view::ViewPlan {
        root: view::root_layout(Path::new("/")),
        runtime_dir: p.runtime_dir.map(Path::to_path_buf),
        sockets: Vec::new(),
        ro_run_dirs: Vec::new(),
        x11: Vec::new(),
        home: p.home.clone(),
        private_home: private,
        layers: view::Layers::default(),
        binds: view::merge_binds(binds),
        mounts,
        symlinks: Vec::new(),
        tmp_size: view::TMP_SIZE,
        var_tmp: None,
        watch_tmp: None,
        shared_shm: None,
        x11_access: false,
        no_network: true,
        tree_link: Some(p.tree.to_path_buf()),
        stub,
        fd: job_fd.as_raw_fd(),
    };
    let args = view::bwrap_args(&plan);
    let mut child = Command::new(panpak_core::BWRAP).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).spawn().with_context(|| format!("cannot run {}", panpak_core::BWRAP))?;
    drop(write_end);
    drop(job_fd);
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::fs::File::from(read_end).take(panpak_core::envrecord::MAX_OBSERVED as u64 + 1).read_to_end(&mut out);
        out
    });
    let began = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if began.elapsed() > PROBE_TIMEOUT {
            // By its PID: bubblewrap was started with --die-with-parent and --unshare-pid, so the view ends with it.
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Err(format!("the start script did not reach its program in {} s", PROBE_TIMEOUT.as_secs())));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(Ok(reader.join().unwrap_or_default()))
}
