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
    process::Stdio,
    time::{Duration, Instant},
};

/// How long the script has to reach its program; a script that waits for something (a dialog, the network) gets no record and runs as before.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// The time limit of a probe: `PROBE_TIMEOUT`, or a shorter one that a test asks for with `PANPAK_TEST_PROBE_TIMEOUT_MS` (never a longer one).
fn probe_timeout() -> Duration {
    std::env::var("PANPAK_TEST_PROBE_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(Duration::from_millis)
        .filter(|d| *d < PROBE_TIMEOUT)
        .unwrap_or(PROBE_TIMEOUT)
}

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
    let fd: i32 = std::env::var(panpak_core::envrecord::RECORD_FD_VAR)
        .ok()?
        .parse()
        .ok()
        .filter(|fd| *fd > 2)?;
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    // Only a copy that runs as a file of a tree (`.../trees/<root>/...`), never the stub at its own place: a variable left in an environment does not turn
    // a start into a recorder.
    if !exe_in_a_tree(&exe) {
        return None;
    }
    let frame = panpak_core::envrecord::encode(&panpak_core::envrecord::observe_self());
    // SAFETY: the descriptor was given by the outer stub for this; it is written once and dropped.
    let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
    let ok = std::io::Write::write_all(&mut f, &frame).is_ok();
    Some(if ok { 0 } else { 1 })
}

/// Is `exe` a file below a folder `trees/<root of 64 hex digits>`, as the programs of an installed tree are?
pub fn exe_in_a_tree(exe: &Path) -> bool {
    exe.ancestors().skip(1).any(|a| {
        a.parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "trees")
            && a.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

/// The real paths in the tree of the programs, their links resolved inside the tree, never outside it (`treefs::Tree::real_path`, at most 40
/// links each). A name that does not resolve inside the tree is left out: it gets no stub, and if the script runs it, it runs in the view of the
/// probe. The links are the package's: past `limit` from `began` the probe stops, as at its time limit.
fn program_points(
    tree_fs: Option<&panpak_core::treefs::Tree>,
    programs: &[String],
    began: Instant,
    limit: Duration,
) -> Result<Vec<PathBuf>, String> {
    let Some(tree_fs) = tree_fs else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for rel in programs.iter().filter(|rel| plain_relative(rel)) {
        if began.elapsed() > limit {
            return Err(format!(
                "the programs of the tree were not found in {:.1} s",
                limit.as_secs_f64()
            ));
        }
        out.extend(tree_fs.real_path(Path::new(rel.as_str())).ok());
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Is `rel` a plain relative path (names only, no `..`, no `.`, not absolute), as a mount place inside the tree must be?
fn plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// What a probe that ran to its end gave: the bytes read from the pipe (the start mark of the inner stub, then the frames of the recorder) and how
/// bubblewrap ended.
pub struct Outcome {
    pub data: Vec<u8>,
    pub status: std::process::ExitStatus,
    /// The tree as the view of the probe showed it (below `HOME_MOUNTS` when the store is in the home): the paths the recorder saw begin with it.
    pub tree_seen: PathBuf,
}

/// Run the probe and return what was read, or, as an error, why the probe did not run to its end (a fault of the machine: the pipe, bubblewrap, the
/// time limit).
pub fn run(p: &Probe) -> Result<Outcome, String> {
    run_inner(p).map_err(|e| panpak_core::err_text(&e))?
}

fn run_inner(p: &Probe) -> Result<Result<Outcome, String>> {
    let stub = std::env::current_exe().context("path of the stub")?;
    let canon = |q: &Path| std::fs::canonicalize(q).unwrap_or_else(|_| q.to_path_buf());
    let tree = canon(p.tree);
    // The pipe: the read end stays here, the write end goes through bubblewrap to the recorder.
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 writes two descriptors into the array.
    ensure!(
        unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0,
        "pipe: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: both were just made and are owned here.
    let (read_end, write_end) =
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // The write end keeps O_CLOEXEC in this process: other threads (the bus layer) start programs while the probe runs, and they must not get it. It is made
    // inheritable in the child only, between fork and exec of bubblewrap (below).

    let mut binds = vec![
        view::Bind {
            path: tree.clone(),
            rw: false,
        },
        view::Bind {
            path: canon(&stub),
            rw: false,
        },
    ];
    binds.extend(
        // A path below the tree is in the view with the tree, and is not resolved on the host (a link on its way could lead out of it).
        p.store_paths
            .iter()
            .filter(|q| !q.starts_with(p.tree) && q.exists())
            .map(|q| view::Bind {
                path: canon(q),
                rw: false,
            }),
    );
    let private = p.home.as_ref().map(|_| view::PrivateHome {
        data: p.host_dirs.root.clone(),
        cache: p.host_dirs.cache.clone(),
    });
    // Each program at its real path in the tree (its links resolved inside the tree, never outside it): bubblewrap makes the mount point by that
    // path, so it never follows a link of the tree, and the kernel that runs a program through a link of the tree reaches the stub there.
    // The time limit of the probe counts from here: the links of the tree are the package's.
    let began = Instant::now();
    let limit = probe_timeout();
    let tree_fs = panpak_core::treefs::Tree::open(&tree).ok();
    let mounts: Vec<view::Mount> = match program_points(tree_fs.as_ref(), p.programs, began, limit)
    {
        Ok(points) => points
            .into_iter()
            .map(|real| view::Mount::ro(stub.clone(), tree.join(real)))
            .collect(),
        Err(e) => return Ok(Err(e)),
    };
    let mut env_set = p.env_set.clone();
    env_set.retain(|(k, _)| k != panpak_core::envrecord::RECORD_FD_VAR);
    env_set.push((
        panpak_core::envrecord::RECORD_FD_VAR.to_string(),
        write_end.as_raw_fd().to_string(),
    ));
    let mut plan = view::ViewPlan {
        root: view::root_layout(Path::new("/")),
        hidden: Vec::new(),
        runtime_dir: p.runtime_dir.map(Path::to_path_buf),
        sockets: Vec::new(),
        ro_run_dirs: Vec::new(),
        x11: Vec::new(),
        home: p.home.clone(),
        home_alias: p.home.as_deref().and_then(view::home_alias),
        private_home: private,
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
        tree_link: Some(p.tree.to_path_buf()),
        cameras: Vec::new(),
        env: Vec::new(),
        // As the start that will use the record: a script may ask whether a user namespace can be made.
        own_sandbox: panpak_core::inner_sandbox::of(p.man).is_some(),
        stub,
        fd: -1,
        systemd_run: None,
    };
    plan.check()?;
    // At the first start the home is empty: without its links the script would not find the cache at `~/.cache`, and would make one of its own there.
    if p.home.is_some() {
        crate::homelinks::make_all(&plan, p.host_dirs);
    }
    // The paths of the job are those of the view, as at a start of the app (`ViewPlan::place`): never a name of the private home.
    let mut rw: Vec<PathBuf> = p.home.iter().cloned().collect();
    rw.extend(p.runtime_dir.map(Path::to_path_buf));
    if p.home.is_none() {
        rw.extend(p.host_dirs.roots().iter().map(|r| r.to_path_buf()));
    } else {
        // As at a start of the app: the folder of the mounts of the home only when the view puts something there (the store in the home).
        rw.push(PathBuf::from(view::CACHE_MOUNT));
        if plan.home_links().len() > 1 {
            rw.push(PathBuf::from(view::HOME_MOUNTS));
        }
    }
    let job = view::Job {
        version: view::JOB_VERSION,
        tree: plan.place(&tree),
        manifest: p.man.clone(),
        rw,
        ro: Vec::new(),
        sockets: Vec::new(),
        allow_unfiltered: false,
        home_list: None,
        cameras: Vec::new(),
        // No display in the view of the probe (no X11, its own network namespace): the scope of abstract sockets stays on (PANPAK-FORMAT.md §9).
        x11_path: Some(String::new()),
        sound_dir: None,
        exec: Vec::new(),
        own_else: None,
        stay: false,
        open: None,
        program: plan.place(p.entry),
        args: p.launch_args.to_vec(),
        env_set,
        env_remove: p.env_remove.clone(),
        dbus_wait: None,
    };
    let fd = view::job_memfd(&job)?;
    // SAFETY: the memfd was just made; it is closed when this value goes. Close-on-exec here, inheritable in the child only, as the pipe.
    let job_fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: fcntl on a descriptor owned here.
    unsafe { libc::fcntl(job_fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    plan.fd = job_fd.as_raw_fd();
    // The start script runs as at a start of the app: a converted app with the `systemd-run` of the view (PANPAK-FORMAT.md §7.9), a built package
    // without it.
    let systemd_run = match view::systemd_run_for(p.man.origin.is_some())? {
        Some(fd) => {
            // SAFETY: the memfd was just made; close-on-exec here, inheritable in the child only.
            let f = unsafe { OwnedFd::from_raw_fd(fd) };
            unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
            Some(f)
        }
        None => None,
    };
    plan.systemd_run = systemd_run.as_ref().map(|f| f.as_raw_fd());
    let tree_seen = job.tree.clone();
    let args = view::bwrap_args(&plan);
    let mut inherit = vec![write_end.as_raw_fd(), job_fd.as_raw_fd()];
    inherit.extend(plan.systemd_run);
    let mut cmd = panpak_core::view_command(plan.own_sandbox)?;
    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null());
    // SAFETY: only fcntl, which is async-signal-safe, between fork and exec.
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(move || {
            for &fd in &inherit {
                if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().context("cannot run bwrap")?;
    drop(write_end);
    drop(job_fd);
    drop(systemd_run);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::fs::File::from(read_end)
            .take(panpak_core::envrecord::MAX_OBSERVED as u64 + 1)
            .read_to_end(&mut out);
        let _ = tx.send(out);
    });
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if began.elapsed() > limit {
            // By its PID: bubblewrap was started with --die-with-parent and --unshare-pid, so the view ends with it.
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Err(format!(
                "the start script did not reach its program in {:.1} s",
                limit.as_secs_f64()
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // The view ended; the pipe ends with it. A process of the host that still held the write end would keep it open: the read has a bound too.
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(data) => Ok(Ok(Outcome {
            data,
            status,
            tree_seen,
        })),
        Err(_) => Ok(Err(
            "the record of the start could not be read to its end".into()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_are_found_inside_the_tree_within_the_time_limit() {
        let d = std::env::temp_dir().join(format!("panpak-points-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("usr/bin")).unwrap();
        std::fs::write(d.join("usr/bin/real"), b"").unwrap();
        std::os::unix::fs::symlink("real", d.join("usr/bin/app")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("usr/bin/out")).unwrap();
        std::os::unix::fs::symlink("loop", d.join("usr/bin/loop")).unwrap();
        let tree = panpak_core::treefs::Tree::open(&d).unwrap();
        let programs: Vec<String> = [
            "usr/bin/app",
            "usr/bin/real",
            "usr/bin/out",
            "usr/bin/loop",
            "../x",
            "usr/bin/none",
        ]
        .map(String::from)
        .to_vec();
        let points = program_points(Some(&tree), &programs, Instant::now(), PROBE_TIMEOUT).unwrap();
        assert_eq!(
            points,
            vec![PathBuf::from("usr/bin/real")],
            "a link is resolved inside the tree and counted once; a way out of the tree, a loop, `..` and a missing name get no point"
        );
        let late = Instant::now() - Duration::from_secs(1);
        assert!(
            program_points(Some(&tree), &programs, late, Duration::from_millis(1)).is_err(),
            "past the time limit the probe stops"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_file_of_a_tree_of_the_store_is_a_recorder() {
        let root = "a".repeat(64);
        assert!(exe_in_a_tree(Path::new(&format!(
            "/home/u/.local/share/panpak/trees/{root}/usr/bin/gimp-3.2"
        ))));
        assert!(
            !exe_in_a_tree(Path::new(&format!(
                "/home/u/.local/share/panpak/trees/{root}"
            ))),
            "the folder itself is no file of it"
        );
        assert!(
            !exe_in_a_tree(Path::new(
                "/home/u/.local/share/panpak/runtimes/1/panpak-stub"
            )),
            "the stub at its own place"
        );
        assert!(
            !exe_in_a_tree(Path::new("/home/u/.local/share/panpak/trees/abc/usr/bin/x")),
            "not a root"
        );
        assert!(
            !exe_in_a_tree(Path::new(&format!("/home/u/x/{root}/usr/bin/y"))),
            "not below trees/"
        );
    }

    #[test]
    fn a_program_of_the_report_is_mounted_only_at_a_plain_place_of_the_tree() {
        assert!(plain_relative("usr/bin/gimp-3.2"));
        for bad in ["", "/usr/bin/x", "usr/../../etc/x", "usr/./x", "usr//x"] {
            assert!(!plain_relative(bad), "{bad}");
        }
    }
}
