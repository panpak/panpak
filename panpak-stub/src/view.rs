// SPDX-License-Identifier: MIT OR Apache-2.0
//! The isolated view. The outer stub (which verified the package) runs
//! `/usr/bin/bwrap`, and bubblewrap runs the stub again inside the view with
//! `--panpak-inner <fd>`. The inner stub reads a job from a sealed memfd, applies
//! Landlock and executes the app. It does not verify the package a second time:
//! see THREAT-MODEL.md §3 for why that is safe.
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{ffi::OsStrExt, io::FromRawFd, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

/// What the inner stub needs: everything the outer stub decided, nothing it must check again.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Job {
    /// The version of this structure; the inner stub refuses another one.
    pub version: u32,
    pub tree: PathBuf,
    pub manifest: panpak_core::Manifest,
    pub rw: Vec<PathBuf>,
    pub ro: Vec<PathBuf>,
    pub sockets: Vec<PathBuf>,
    pub allow_unfiltered: bool,
    /// The home folder may be listed inside the view (see `Access::home_list`).
    #[serde(default)]
    pub home_list: Option<PathBuf>,
    /// The capture devices that the view mounts (category `camera`, PANPAK-FORMAT.md §3.1.5): Landlock gives them read, write and the device ioctl right.
    #[serde(default)]
    pub cameras: Vec<PathBuf>,
    /// `DISPLAY` as a path for an X11 app whose system's libxcb reads it: the inner stub keeps the scope of abstract sockets (PANPAK-FORMAT.md §9).
    #[serde(default)]
    pub x11_path: Option<String>,
    /// Places inside a writable folder where the app may still execute: the names of the opener (`xdg-open`, the stub mounted read-only in the runtime folder).
    #[serde(default)]
    pub exec: Vec<PathBuf>,
    /// The folder of the socket of the sound server of Panpak, as the view shows it (`$XDG_RUNTIME_DIR/pulse`, read-only): Landlock lets the app
    /// connect to the sockets below it, so that a server that restarted, with a new socket, is reached again (PANPAK-FORMAT.md §9.1).
    #[serde(default)]
    pub sound_dir: Option<PathBuf>,
    /// A converted app that starts also where its own sandbox cannot come on (`inner_sandbox::goes_on`): what the inner stub puts back when its test child fails.
    #[serde(default)]
    pub own_else: Option<OwnElse>,
    /// A converted app whose command may leave it in the background: the inner stub stays above it (`stay_above`).
    #[serde(default)]
    pub stay: bool,
    pub open: Option<JobOpen>,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Environment of the app: variables to set, then variables to remove.
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    /// Wait for the proxy of the session bus first.
    #[serde(default)]
    pub dbus_wait: Option<DbusWait>,
}

/// The start of a converted app as its author made it, without the app's own sandbox (PANPAK-FORMAT.md §9.10).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OwnElse {
    /// Where `arg` goes: after the fixed arguments, before those of the person (Electron refuses a switch that follows an address).
    pub at: usize,
    pub arg: Option<String>,
    pub env: Option<(String, String)>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct JobOpen {
    pub path: PathBuf,
    pub write: bool,
    pub rename: bool,
}

/// The inner stub waits for the proxy of the session bus before it starts the app (see `dbus_layer::start`).
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct DbusWait {
    /// The socket of the proxy, as the view shows it.
    pub socket: PathBuf,
    /// A file the outer stub writes when the proxy cannot be made.
    pub failed: PathBuf,
    /// The link to the socket (`$XDG_RUNTIME_DIR/bus`); it is removed when the layer fails.
    pub link: PathBuf,
    /// What the app gets instead in that case: no bus.
    pub on_failure_set: Vec<(String, String)>,
    pub on_failure_remove: Vec<String>,
    /// The accessibility bus (a second proxy): the app is pointed at it by a variable that is taken away when the proxy cannot be made.
    #[serde(default)]
    pub a11y: Option<A11yWait>,
}

/// The socket of the filtered accessibility bus, as the view shows it, and the file that says it could not be made.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct A11yWait {
    pub socket: PathBuf,
    pub failed: PathBuf,
    /// `AT_SPI_BUS_ADDRESS`
    pub env: String,
}

/// How long the inner stub waits for the proxy at most. The scope and the proxy take 20 to 30 ms.
const DBUS_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

impl DbusWait {
    /// Wait until the socket exists (and answers `connect`), or the outer stub says it failed, or the time is over.
    /// Returns whether the bus can be used. Without it the job's environment is changed to give the app no bus.
    pub fn wait(
        &self,
        job_env_set: &mut Vec<(String, String)>,
        job_env_remove: &mut Vec<String>,
    ) -> bool {
        let end = std::time::Instant::now() + DBUS_WAIT;
        let ok = loop {
            if std::os::unix::net::UnixStream::connect(&self.socket).is_ok() {
                break true;
            }
            if self.failed.exists() || std::time::Instant::now() >= end {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_micros(500));
        };
        if !ok {
            eprintln!("panpak: the session bus layer is not ready; the app starts without a bus");
            let _ = std::fs::remove_file(&self.link);
            job_env_set.retain(|(k, _)| {
                !self.on_failure_set.iter().any(|(s, _)| s == k)
                    && !self.on_failure_remove.contains(k)
            });
            job_env_set.extend(self.on_failure_set.iter().cloned());
            job_env_remove.extend(self.on_failure_remove.iter().cloned());
        }
        // The accessibility bus has its own proxy, which starts at the same time: wait a little for it, then do without (the app has no screen reader
        // support, as before) rather than hold the start.
        if ok {
            if let Some(a) = &self.a11y {
                let end = std::time::Instant::now() + A11Y_WAIT;
                let up = loop {
                    if std::os::unix::net::UnixStream::connect(&a.socket).is_ok() {
                        break true;
                    }
                    if a.failed.exists() || std::time::Instant::now() >= end {
                        break false;
                    }
                    std::thread::sleep(std::time::Duration::from_micros(500));
                };
                if !up {
                    job_env_set.retain(|(k, _)| *k != a.env);
                    job_env_remove.push(a.env.clone());
                }
            }
        }
        ok
    }
}

/// How long the inner stub waits for the accessibility proxy at most.
const A11Y_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

pub const JOB_VERSION: u32 = 1;

/// A command taken apart so that it can cross the view.
pub struct CommandParts {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

impl Job {
    /// The command of the app, as the outer stub built it.
    pub fn command_of(cmd: &Command) -> Result<CommandParts> {
        let text = |s: &std::ffi::OsStr| {
            s.to_str()
                .map(str::to_string)
                .context("non-UTF-8 text in the command of the app")
        };
        let args = cmd.get_args().map(text).collect::<Result<Vec<_>>>()?;
        let (mut env_set, mut env_remove) = (Vec::new(), Vec::new());
        for (k, v) in cmd.get_envs() {
            match v {
                Some(v) => env_set.push((text(k)?, text(v)?)),
                None => env_remove.push(text(k)?),
            }
        }
        Ok(CommandParts {
            program: PathBuf::from(cmd.get_program()),
            args,
            env_set,
            env_remove,
        })
    }

    /// An app that goes on without its own sandbox: when no user namespace can be made in the view (`test`), it starts so. True when the test was made.
    pub fn go_on_without_own_sandbox(&mut self, test: impl FnOnce(u32) -> bool) -> bool {
        let (Some(e), Some(p)) = (
            self.own_else.take(),
            panpak_core::inner_sandbox::of(&self.manifest),
        ) else {
            return false;
        };
        if !test(p.probe) {
            self.leave_own_sandbox(e);
        }
        true
    }

    /// Start without the app's own sandbox: no profile (no shape, no right on `/proc`), and the start of the author.
    pub fn leave_own_sandbox(&mut self, e: OwnElse) {
        panpak_core::inner_sandbox::leave_out(&mut self.manifest);
        if let Some(a) = e.arg {
            self.args.insert(e.at.min(self.args.len()), a);
        }
        if let Some((k, v)) = e.env {
            self.env_remove.retain(|r| *r != k);
            self.env_set.retain(|(s, _)| *s != k);
            self.env_set.push((k, v));
        }
    }

    pub fn to_command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.args(&self.args);
        c.envs(self.env_set.iter().map(|(k, v)| (k, v)));
        for k in &self.env_remove {
            c.env_remove(k);
        }
        c
    }
}

/// A memfd with the job, sealed against any change. It is inherited through bubblewrap.
pub fn job_memfd(job: &Job) -> Result<i32> {
    let text = toml::to_string(job).context("encode the job")?;
    // SAFETY: plain system calls on a descriptor created here.
    unsafe {
        let fd = libc::memfd_create(c"panpak-job".as_ptr(), libc::MFD_ALLOW_SEALING);
        ensure!(fd >= 0, "memfd_create: {}", std::io::Error::last_os_error());
        let mut f = std::fs::File::from_raw_fd(fd);
        f.write_all(text.as_bytes())?;
        let seals =
            libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
        ensure!(
            libc::fcntl(fd, libc::F_ADD_SEALS, seals) == 0,
            "seal the job: {}",
            std::io::Error::last_os_error()
        );
        Ok(std::os::unix::io::IntoRawFd::into_raw_fd(f))
    }
}

/// Where `systemd-run` is, on the host and in the view.
pub const SYSTEMD_RUN_PATH: &str = "/usr/bin/systemd-run";

/// `systemd-run` in the view of a converted app (PANPAK-FORMAT.md §7.9): an AppRun may start its program through `systemd-run --user --scope`
/// (KeePassXC 2.8). The app already runs in its own unit and the view has no user manager, so the command runs in place: the options are read and
/// dropped, except `--setenv`/`-E` (exported) and `--working-directory` (the folder of the command). What `systemd-run` would add (limits, a unit
/// name, properties) is not there; nothing of it is a confinement that the view needs.
pub const SYSTEMD_RUN: &str = r#"#!/bin/sh
# systemd-run in the isolated view of Panpak: the app is already in its own unit, the command runs in place.
while [ $# -gt 0 ]; do
  case "$1" in
    --) shift; break ;;
    -E|--setenv) export "$2"; shift 2 ;;
    --setenv=*) export "${1#--setenv=}"; shift ;;
    --working-directory) cd "$2" || exit 1; shift 2 ;;
    --working-directory=*) cd "${1#--working-directory=}" || exit 1; shift ;;
    -p|--property|-u|--unit|--slice|--description|-H|--host|-M|--machine|--uid|--gid|--nice|--service-type|--on-active|--on-boot|--on-startup|--on-unit-active|--on-unit-inactive|--on-calendar|--on-clock-change|--on-timezone-change|--path-property|--socket-property|--timer-property)
      shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
[ $# -gt 0 ] || { echo "systemd-run (Panpak): no command" >&2; exit 1; }
exec "$@"
"#;

/// The memfd of `systemd_run_memfd` for an app that gets the `systemd-run` of the view: only a converted app (`converted`, the manifest has `[origin]`),
/// and only when the host has the program (a regular file, not a link); else none. The start and the probe of the first start both ask here, so a built
/// package never gets the script (PANPAK-FORMAT.md §7.9).
pub fn systemd_run_for(converted: bool) -> Result<Option<i32>> {
    if !converted || !std::fs::symlink_metadata(SYSTEMD_RUN_PATH).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    systemd_run_memfd().map(Some)
}

/// A sealed memfd with `SYSTEMD_RUN`, inherited by bubblewrap, which reads it into the view (`--ro-bind-data`).
pub fn systemd_run_memfd() -> Result<i32> {
    // SAFETY: plain system calls on a descriptor created here.
    unsafe {
        let fd = libc::memfd_create(c"panpak-systemd-run".as_ptr(), libc::MFD_ALLOW_SEALING);
        ensure!(fd >= 0, "memfd_create: {}", std::io::Error::last_os_error());
        let mut f = std::fs::File::from_raw_fd(fd);
        f.write_all(SYSTEMD_RUN.as_bytes())?;
        std::io::Seek::rewind(&mut f)?;
        let seals =
            libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
        ensure!(
            libc::fcntl(fd, libc::F_ADD_SEALS, seals) == 0,
            "cannot seal systemd-run for the view: {}",
            std::io::Error::last_os_error()
        );
        Ok(std::os::unix::io::IntoRawFd::into_raw_fd(f))
    }
}

/// The inner stub: read the job from `fd`. The descriptor must be a sealed memfd, which only a
/// process of this program (the outer stub) makes, and it is closed before the app starts.
pub fn read_job(fd: i32) -> Result<Job> {
    // SAFETY: the descriptor was inherited from the outer stub; this program owns it from here.
    unsafe {
        let seals = libc::fcntl(fd, libc::F_GET_SEALS);
        let need = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE | libc::F_SEAL_SEAL;
        ensure!(
            seals >= 0 && seals & need == need,
            "the job descriptor is not a sealed memfd"
        );
        let mut f = std::fs::File::from_raw_fd(fd);
        let mut text = String::new();
        f.seek(SeekFrom::Start(0)).context("rewind the job")?;
        f.read_to_string(&mut text).context("read the job")?;
        let job: Job = toml::from_str(&text).context("decode the job")?;
        ensure!(
            job.version == JOB_VERSION,
            "job version {} not supported",
            job.version
        );
        Ok(job)
    }
}

/// A path mounted into the view at its own place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub path: PathBuf,
    pub rw: bool,
}

/// A file or folder mounted into the view at another path, read-only unless `rw`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub src: PathBuf,
    pub dest: PathBuf,
    pub rw: bool,
}

impl Mount {
    pub fn ro(src: PathBuf, dest: PathBuf) -> Mount {
        Mount {
            src,
            dest,
            rw: false,
        }
    }
}

/// Order and thin out the binds: parents before children, no duplicates, and no read-only
/// bind below a bind that already covers it (a read-only child under a writable parent would
/// only get in the way of Landlock, which allows the parent). A writable child under a read-only
/// parent stays: it is mounted on top.
pub fn merge_binds(binds: Vec<Bind>) -> Vec<Bind> {
    let mut sorted = binds;
    sorted.sort_by_key(|b| b.path.components().count());
    let mut out: Vec<Bind> = Vec::new();
    for b in sorted {
        let covered = out
            .iter()
            .any(|o| b.path.starts_with(&o.path) && (o.rw || !b.rw));
        if !covered {
            out.push(b);
        }
    }
    out
}

/// Folders of the host that are mounted read-only at their own place. Landlock lets the app read
/// only `/usr`, `/etc`, `/sys`, `/proc`, `/run` and `/dev` outside its own folders, so nothing else
/// of the host is needed; and a folder that is mounted can hold a socket the app could connect to,
/// which Landlock below ABI V9 does not stop. `/nix/store` and `/gnu/store` are the library
/// stores of those systems (only the store, not the daemon socket beside it).
const SYSTEM_DIRS: &[&str] = &["usr", "etc", "sys", "nix/store", "gnu/store"];

/// Names at the top of `/` that are never put into the view, even as symbolic links.
/// `t` is the link to the tree of the app (`panpak_core::interp::TREE_LINK`) and `panpak` the folder of the mounts of the home (`HOME_MOUNTS`), both made
/// by the view itself.
const HIDDEN_TOP: &[&str] = &[
    "var", "opt", "srv", "mnt", "media", "root", "boot", "snap", "tmp", "run", "dev", "proc",
    "nix", "gnu", "t", "panpak",
];

/// The part of the host that is put into the view: what the app needs of the system, and nothing
/// that is not needed. Everything else of `/` is a new empty tmpfs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RootLayout {
    /// (source, destination), mounted read-only.
    pub binds: Vec<(PathBuf, PathBuf)>,
    /// (target, destination): the symbolic links at the top of `/` (`/bin`, `/lib64`, and `/home`
    /// on systems that keep the homes in `/var/home`).
    pub links: Vec<(PathBuf, PathBuf)>,
}

/// Decide the layout from the host root (`/`; another folder in tests).
pub fn root_layout(host: &Path) -> RootLayout {
    let mut out = RootLayout::default();
    for d in SYSTEM_DIRS {
        let src = host.join(d);
        if src.is_dir() {
            out.binds.push((src, Path::new("/").join(d)));
        }
    }
    let mut links = Vec::new();
    match std::fs::read_dir(host) {
        Err(e) => eprintln!(
            "panpak: WARNING: cannot list {}: {e}; the view has no top-level links",
            host.display()
        ),
        Ok(rd) => {
            for e in rd.flatten() {
                let name = e.file_name();
                let hidden = name
                    .to_str()
                    .is_none_or(|n| HIDDEN_TOP.contains(&n) || SYSTEM_DIRS.contains(&n));
                if hidden || !e.file_type().is_ok_and(|t| t.is_symlink()) {
                    continue;
                }
                match std::fs::read_link(e.path()) {
                    Ok(target) => links.push((target, Path::new("/").join(&name))),
                    Err(err) => eprintln!("panpak: WARNING: cannot read the link {}: {err}; it is missing in the view", e.path().display()),
                }
            }
        }
    }
    links.sort_by(|a, b| a.1.cmp(&b.1));
    out.links = links;
    out
}

/// Whether a host path is visible in the view as the host has it (a read-only mount of a system
/// folder, or `/dev`, `/proc`, `/tmp`): a path elsewhere must be mounted to be seen.
pub fn in_system_view(p: &Path) -> bool {
    [
        "/usr",
        "/etc",
        "/sys",
        "/dev",
        "/proc",
        "/tmp",
        "/run",
        "/nix/store",
        "/gnu/store",
    ]
    .iter()
    .any(|d| p.starts_with(d))
}

/// The folders of the app that are the home in the view: its data (`.config`, `.local/share`, `.local/state`) is the home
/// folder and its cache is `~/.cache`. Both are folders of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateHome {
    pub data: PathBuf,
    pub cache: PathBuf,
}

/// The environment of the user (fonts, themes, icons, GTK and Qt settings) shown, read-only, at the real paths inside the private home.
/// See `panpak_core::EnvLayers` for what is in it and why.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Layers {
    /// Folders of the user, mounted read-only at the same place: `src` is the folder, `dest` the place in the view.
    pub dirs: Vec<Mount>,
    /// Single files of the user, mounted read-only.
    pub files: Vec<Mount>,
    /// Files inside those folders that are shown as empty files.
    pub hidden: Vec<PathBuf>,
}

/// The folder of the view where every mount that the app finds in its home is made: the user's folders of the manifest and the files of `panpak open`,
/// the environment of the user, the tree and the stub, the sockets, at the same path below this folder as below the home. It is in the root of the
/// view, a file system that bubblewrap makes new in the same call, so no app can have put a link on the way to one of these mount points; nothing is
/// mounted inside the private home or the cache of the app. The app reaches each mount through a link at its usual place, which the stub makes
/// (`ViewPlan::home_links`); the stub, bubblewrap and the inner stub never go through those links (THREAT-MODEL.md, "Mount points of the view").
pub const HOME_MOUNTS: &str = "/panpak/home";

/// The cache of the app in the view. `~/.cache` in the private home is a link to it.
pub const CACHE_MOUNT: &str = "/panpak/cache";

/// A link that the stub makes in a private folder of the app, so that the app finds a mount of the view at its usual place in the home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeLink {
    /// In the cache of the app (`true`), or in its private home.
    pub in_cache: bool,
    /// The place of the link below that folder.
    pub rel: PathBuf,
    /// Where the link leads: a mount of the view.
    pub target: PathBuf,
    /// The place of a layer of the environment of the user (fonts, themes, settings). There, as at every place, the layer wins at each start;
    /// what the app wrote there (Qt and KDE save `kdeglobals` by a rename, which replaces the link) is set aside quietly, to one name that keeps
    /// only the last copy, as the writes of the app to a layer never stayed. At any other place, what the app left is moved aside and said.
    pub env: bool,
}

/// The size cap of `/tmp` in the view, in bytes (memory; the measurement is in docs/COMPATIBILITY.md).
pub const TMP_SIZE: u64 = 256 * 1024 * 1024;

/// What the view contains besides `/dev` and `/proc`.
pub struct ViewPlan {
    /// The system folders and top-level links of the host. See `root_layout`.
    pub root: RootLayout,
    /// Folders of the system that the view shows empty and read-only: the providers of Enchant when the app uses the package's
    /// `libenchant-2.so.2` (PANPAK-FORMAT.md §7.7, `abi::hidden_system_dirs`).
    pub hidden: Vec<PathBuf>,
    /// `$XDG_RUNTIME_DIR` of the user: it becomes a new tmpfs with only the allowed sockets in it.
    pub runtime_dir: Option<PathBuf>,
    /// Sockets that exist and are allowed: the manifest's, the implied ones. Each is mounted at its own path.
    pub sockets: Vec<PathBuf>,
    /// Folders in `/run` mounted read-only for name resolution; for an app without network only the file of `/etc/resolv.conf`.
    pub ro_run_dirs: Vec<PathBuf>,
    /// X11 sockets (`/tmp/.X11-unix/X<n>`): present only when the manifest asks for X11.
    pub x11: Vec<PathBuf>,
    /// The home folder (canonical). It becomes the private home of the app (`private_home`), or an empty tmpfs made read-only after the binds.
    /// None: the home folder is left as `/` shows it (no home, or the home is `/`).
    pub home: Option<PathBuf>,
    /// The home folder as the environment names it, when that is not its canonical path (`/home/u` where `/home` is a link to `var/home`): a path
    /// that begins with it is taken as the same path below `home` (`home_alias`). None: the two are the same.
    pub home_alias: Option<PathBuf>,
    /// The private home of the app and its cache: the home is mounted at `home` instead of the empty tmpfs, the cache at `CACHE_MOUNT` (and
    /// `~/.cache` is a link to it). Needs `home`. None: the old shape, an empty home that is sealed read-only.
    pub private_home: Option<PrivateHome>,
    /// The environment of the user inside the private home. Only with `private_home`.
    pub layers: Layers,
    /// What is put back into the home, and what is mounted writable elsewhere. See `merge_binds`.
    pub binds: Vec<Bind>,
    /// Files mounted read-only at a place of their own: the opener channel and the stub as `xdg-open`.
    pub mounts: Vec<Mount>,
    /// Symbolic links made in the view: (target, link).
    pub symlinks: Vec<(PathBuf, PathBuf)>,
    /// When `shared_tmp` is None, `/tmp` is a new tmpfs of the view with this size cap, in bytes: what an app writes there is memory.
    /// Large temporary files go to `TMPDIR`, on disk (`/var/tmp` in the view).
    pub tmp_size: u64,
    /// A folder of the system's `/dev/shm` mounted as `/tmp`, shared by the copies of one app (their single-instance pipes and
    /// sockets meet there). None: a tmpfs of this copy with the cap `tmp_size`.
    pub shared_tmp: Option<PathBuf>,
    /// The folder on disk for large temporary files (`AppDirs::view_tmp`, outside the cache of the app), mounted as `/var/tmp`: a path that is short whatever the home is
    /// (the single-instance socket of Chromium is made in `TMPDIR`, and a Unix socket path holds 107 bytes). None: `/var/tmp` is a tmpfs of this copy.
    pub var_tmp: Option<PathBuf>,
    /// The name of the app to name in the notice when its `/tmp` is full; None: nobody watches.
    pub watch_tmp: Option<String>,
    /// A folder of the host mounted as `/dev/shm`, shared by the copies of one app. None: the `/dev/shm` that bubblewrap makes in its own `/dev`.
    pub shared_shm: Option<PathBuf>,
    /// The manifest asks for X11: the IPC namespace stays shared (MIT-SHM).
    pub x11_access: bool,
    /// The manifest asks for no network at all (`network` false, no TCP port): the view gets a network
    /// namespace of its own with only the loopback interface, which also stops UDP.
    pub no_network: bool,
    /// The tree of the app: the view has the link `/t` to it, a fixed path for every version (PANPAK-FORMAT.md §7.4). None: no link.
    pub tree_link: Option<PathBuf>,
    /// The capture devices of the host asked at this start (category `camera`, PANPAK-FORMAT.md §3.1.5), each mounted at its own path in `/dev`.
    pub cameras: Vec<PathBuf>,
    /// Variables given to `bwrap` itself, and so to the init of the view: the id of the app and the mark of a start without protection, which
    /// `inspect` reads there (PANPAK-FORMAT.md §9.10). The app gets the same values from the job.
    pub env: Vec<(String, String)>,
    /// The app has its own sandbox: the view is built through the sandbox helper when it is usable, otherwise with `bwrap` of the system
    /// (`panpak_core::view_command`).
    pub own_sandbox: bool,
    pub stub: PathBuf,
    pub fd: i32,
    /// A sealed memfd with `SYSTEMD_RUN`, mounted read-only on `/usr/bin/systemd-run` (a converted app, when the host has the program; PANPAK-FORMAT.md
    /// §7.9). `None` for the others.
    pub systemd_run: Option<i32>,
}

/// The place below `HOME_MOUNTS` of `p`, a path strictly below the home `h`: only its plain names are kept, whatever the path held.
pub fn home_place(h: &Path, p: &Path) -> Option<PathBuf> {
    let rel = p.strip_prefix(h).ok()?;
    let out = below(HOME_MOUNTS, rel);
    (out != Path::new(HOME_MOUNTS)).then_some(out)
}

/// `base` followed by the plain names of `rel` only.
fn below(base: &str, rel: &Path) -> PathBuf {
    let mut out = PathBuf::from(base);
    out.extend(rel.components().filter_map(|c| match c {
        std::path::Component::Normal(n) => Some(n),
        _ => None,
    }));
    out
}

/// Where the view of an app shows `p`, a folder or file of the store that it mounts (the tree, the farm, the loader): below `HOME_MOUNTS` when it
/// is in the home, else at its own path. `home` is the canonical home and `alias` the name the environment gives it (`home_alias`); the same place
/// as `ViewPlan::place` gives at a start of the app.
pub fn store_place(home: Option<&Path>, alias: Option<&Path>, p: &Path) -> PathBuf {
    let Some(h) = home else {
        return p.to_path_buf();
    };
    let n = match alias.map(|a| p.strip_prefix(a)) {
        Some(Ok(rest)) if !p.starts_with(h) => h.join(rest),
        _ => p.to_path_buf(),
    };
    home_place(h, &n).unwrap_or(n)
}

/// The home folder as the environment names it (`$HOME`), when it is not the canonical `h`.
pub fn home_alias(h: &Path) -> Option<PathBuf> {
    dirs::home_dir().filter(|a| a != h)
}

/// The places that the view makes of its own (new file systems, and the folders of its mounts). A folder given to the app that is one of them, or
/// holds one, would cover it with the folder of the host: the sockets and links that the view puts there (the bus, Wayland) would be the host's.
const VIEW_PLACES: &[&str] = &[
    "/", "/tmp", "/run", "/var", "/var/tmp", "/dev", "/dev/shm", "/proc", "/panpak", "/t",
];

/// The folders of the view that are folders of the host that the app writes (its temporary files on disk, its shared memory): a mount point
/// strictly below one of them would be made by its path in a folder that a copy of the app can change.
pub const APP_WRITTEN: &[&str] = &["/var/tmp", "/dev/shm"];

/// Why a file given to the app on its own (`panpak open`, and its folder with `--write-rename`), which the view mounts by its path, cannot be
/// mounted: it is in, or holds, the folders that Panpak keeps for the apps (`roots`), it is or holds a place that the view makes of its own, or it
/// is below a folder of the view that the app writes. `bound` is the canonical path that the view mounts.
pub fn open_mount_refusal(
    bound: &Path,
    roots: &[PathBuf],
    runtime_dir: Option<&Path>,
) -> Option<String> {
    if let Some(r) = roots
        .iter()
        .find(|r| bound.starts_with(r) || r.starts_with(bound))
    {
        return Some(format!(
            "{} is in, or holds, the folders that Panpak keeps for the apps ({}); copy the file to another folder first",
            bound.display(),
            r.display()
        ));
    }
    let runtime = runtime_dir
        .into_iter()
        .flat_map(|r| [Some(r.to_path_buf()), fs::canonicalize(r).ok()])
        .flatten();
    if let Some(p) = VIEW_PLACES
        .iter()
        .map(PathBuf::from)
        .chain(runtime)
        .find(|p| p.starts_with(bound))
    {
        return Some(format!(
            "{} would cover {}, which the view makes of its own; copy the file to a folder of its own first",
            bound.display(),
            p.display()
        ));
    }
    APP_WRITTEN
        .iter()
        .find(|w| bound != Path::new(w) && bound.starts_with(w))
        .map(|w| format!("{} is below {w}, which the app writes in its view; copy the file to another folder first", bound.display()))
}

/// The names of `p` in order, `..` kept as a name, `.` and `/` left out.
fn names(p: &Path) -> Vec<std::ffi::OsString> {
    p.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_os_string()),
            std::path::Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect()
}

/// The most entries of a walk of `host_reach`: past it the walk is refused, so that links of the host cannot make the list large (a real path
/// has a few dozen names).
const MAX_WALK: usize = 4096;

/// True when a `..` of `p` goes above `/` (for the kernel it stays at `/`).
fn above_root(p: &Path) -> bool {
    let mut depth = 0usize;
    for n in names(p) {
        if n == ".." {
            if depth == 0 {
                return true;
            }
            depth -= 1;
        } else {
            depth += 1;
        }
    }
    false
}

/// Every folder that the host goes through to reach the absolute path `p`, and every link on the way, walked as the kernel walks it: one name
/// at a time from `/`, a link replaced by its text, read from the folder the link is in (so a `..` after a link goes above its target), at
/// most 40 links. The last entry is where `p` leads; a name that is not there ends the walk, with the rest of the names after it. None, so
/// that the caller refuses: past 40 links, past `MAX_WALK` entries, on any error other than a missing name, and for a `..` after a missing
/// name.
fn host_reach(p: &Path) -> Option<Vec<PathBuf>> {
    if !p.is_absolute() {
        return None;
    }
    let mut todo: std::collections::VecDeque<_> = names(p).into();
    let mut done = PathBuf::from("/");
    let mut seen = Vec::new();
    let mut links = 0;
    while let Some(n) = todo.pop_front() {
        if seen.len() >= MAX_WALK {
            return None;
        }
        if n == ".." {
            done.pop();
            seen.push(done.clone());
            continue;
        }
        let next = done.join(&n);
        match fs::symlink_metadata(&next) {
            Ok(m) if m.file_type().is_symlink() => {
                links += 1;
                if links > 40 {
                    return None;
                }
                // The link itself is on the way too: a link directly in a folder that the app writes in its view is the app's in the view.
                seen.push(next.clone());
                let t = fs::read_link(&next).ok()?;
                if t.is_absolute() {
                    done = PathBuf::from("/");
                }
                for c in names(&t).into_iter().rev() {
                    todo.push_front(c);
                }
            }
            Ok(_) => {
                done = next;
                seen.push(done.clone());
            }
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT) | Some(libc::ENOTDIR)) => {
                let mut end = next;
                for c in todo {
                    if c == ".." {
                        return None;
                    }
                    end.push(c);
                }
                seen.push(end);
                return Some(seen);
            }
            Err(_) => return None,
        }
    }
    seen.push(done);
    Some(seen)
}

/// The runtime folder of the session is in the home (the private home in the view), below a folder that the app writes, or reached through
/// either: the view cannot make it there, and the person is told why and what to do (`PANPAK-E3003`; `panpak doctor` names the case too).
pub(crate) fn runtime_dir_refused(r: &Path) -> anyhow::Error {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    // SAFETY: getuid has no failure and no side effect.
    let uid = unsafe { libc::getuid() };
    let path: String = r
        .display()
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    // The first line is what a notification shows; the second says how to move the folder.
    panpak_core::coded(
        panpak_core::ErrorCode::E3003,
        format!(
            "{}\n{}",
            tr(m::RUNTIME_DIR_NOT_FOR_VIEW),
            fill(
                &tr(m::RUNTIME_DIR_HOW),
                &[("path", path), ("uid", uid.to_string())]
            )
        ),
    )
}

impl ViewPlan {
    /// `p` with the name of the home that the environment gives replaced by the canonical home (`home_alias`).
    fn norm(&self, p: &Path) -> PathBuf {
        if let (Some(a), Some(h)) = (&self.home_alias, &self.home) {
            if !p.starts_with(h) {
                if let Ok(rest) = p.strip_prefix(a) {
                    return h.join(rest);
                }
            }
        }
        p.to_path_buf()
    }

    /// Whether a walk of `host_reach` goes strictly below a folder that the app writes in its view (`APP_WRITTEN`): there, in the view, are the
    /// app's own names and links.
    fn below_app_written(&self, walk: &[PathBuf]) -> bool {
        walk.iter().any(|r| {
            let r = self.norm(r);
            APP_WRITTEN
                .iter()
                .any(|w| r != Path::new(w) && r.starts_with(w))
        })
    }

    /// What the view refuses to make, before bubblewrap runs: the start ends with the reason.
    /// - The home may not be below `/panpak` (the folder of the mounts of the home would be inside it).
    /// - A mount or link that hides what the host has at a place (the bus, the proxy folder, the Wayland socket, the opener) may not be inside a
    ///   folder that the app may write by a grant: there it would be left out, and the app would get the host's object (`inside_writable`).
    /// - A folder given to the app may not be, or hold, a place that the view makes of its own (`VIEW_PLACES`, the runtime folder).
    /// - No place of a mount may reach the home through a link of the host, unless it names the home as the view does (`home`, `home_alias`):
    ///   such a place would not be moved below `HOME_MOUNTS`, and would be made through the private home of the app.
    pub fn check(&self) -> Result<()> {
        if let Some(h) = &self.home {
            ensure!(
                !h.starts_with("/panpak"),
                "the home folder {} is below /panpak, where the view puts the mounts of the home",
                h.display()
            );
        }
        for d in self
            .mounts
            .iter()
            .map(|m| &m.dest)
            .chain(self.symlinks.iter().map(|(_, l)| l))
        {
            ensure!(
                !self.inside_writable(d),
                "{} would be inside a folder that the app may write, where the view cannot put what it puts there",
                d.display()
            );
        }
        // The runtime folder by the name that the environment gives and by its real path: a grant is named by its real path.
        let runtime: Vec<PathBuf> = unique(
            self.runtime_dir
                .iter()
                .flat_map(|r| [Some(r.clone()), fs::canonicalize(r).ok()])
                .flatten()
                .collect(),
        );
        let places = VIEW_PLACES
            .iter()
            .map(PathBuf::from)
            .chain(runtime.iter().cloned());
        for p in places {
            if let Some(b) = self
                .binds
                .iter()
                .find(|b| p.starts_with(self.norm(&b.path)))
            {
                bail!(
                    "{} cannot be given to the app: it would cover {}, which the view makes of its own",
                    b.path.display(),
                    p.display()
                );
            }
        }
        // The places walked on the host below: those outside the home and the runtime folder, when the view has a private home. The
        // runtime folder of the view is a new file system, and the folders mounted in it (GVfs, the document portal) are served by programs of
        // the session that may not answer: nothing below it is looked up on the host (the folder itself is, below).
        let private = self.private_root();
        let walked = |d: &Path| {
            private.is_some_and(|h| !d.starts_with(h) && !runtime.iter().any(|r| d.starts_with(r)))
        };
        for d in self.destinations() {
            let d = self.norm(&d);
            if let Some(w) = APP_WRITTEN
                .iter()
                .find(|w| d != Path::new(w) && d.starts_with(w))
            {
                bail!("{} is below {w}, a folder that the app writes: the view does not make a mount there", d.display());
            }
            // A `..` that goes above `/`: older bubblewrap (before 0.12) resolves the place from its own temporary root, where `..` above the
            // new root leads to the host, not as the kernel walks the host (read in its code, not measured).
            ensure!(
                !above_root(&d),
                "{} goes above `/` with `..`: the view does not make a mount there",
                d.display()
            );
            // A place that is not walked is taken by its names, which a `..` makes wrong: `/run/user/1000/../../var/tmp/x` is not below the
            // runtime folder. Package paths have no `..`; a relative `WAYLAND_DISPLAY` can have one.
            ensure!(
                walked(&d) || !names(&d).iter().any(|n| n == ".."),
                "{} has `..` in a place that the view does not look up on the host: the view does not make a mount there",
                d.display()
            );
        }
        for r in &runtime {
            ensure!(
                !above_root(r),
                "the runtime folder {} goes above `/` with `..`: the view does not make it there",
                r.display()
            );
            // Without a private home the runtime folder is not walked either: it is taken by its names, as the places are.
            ensure!(
                private.is_some() || !names(r).iter().any(|n| n == ".."),
                "the runtime folder {} has `..`: the view does not make it there",
                r.display()
            );
            if private.is_none() && APP_WRITTEN.iter().any(|w| r.starts_with(w)) {
                return Err(runtime_dir_refused(r));
            }
        }
        if let Some(h) = private {
            for d in self.destinations() {
                let d = self.norm(&d);
                if !walked(&d) {
                    continue;
                }
                // How the host leads to the place: the root of the view copies the links at the top of `/`, and the folders of the system are
                // the host's. A walk that goes through the home, even to leave it again, is refused: in the view that is the private home, whose
                // links the app makes. A link that leads nowhere on the host is followed by its text: in the view its target may be there.
                let Some(walk) = host_reach(&d) else {
                    bail!(
                        "{} cannot be followed on this system (too many links, or a folder that cannot be read): the view does not make a mount there",
                        d.display()
                    );
                };
                ensure!(
                    !walk.iter().any(|r| self.norm(r).starts_with(h)),
                    "{} leads into the home folder through a link: the view does not make a mount there",
                    d.display()
                );
                // The same for the folders that the app writes in its view (`/var/tmp`, `/dev/shm`): a link of the host that leads below them.
                ensure!(
                    !self.below_app_written(&walk),
                    "{} leads below a folder that the app writes through a link: the view does not make a mount there",
                    d.display()
                );
            }
            // The runtime folder of the view is made at its path: never in the home, which is the private home in the view, nor below a folder
            // that the app writes.
            for r in &runtime {
                let Some(w) = host_reach(r) else {
                    bail!(
                        "the runtime folder {} cannot be followed on this system (too many links, or a folder that cannot be read): the view does not make it there",
                        r.display()
                    );
                };
                if w.iter().any(|x| self.norm(x).starts_with(h)) || self.below_app_written(&w) {
                    return Err(runtime_dir_refused(r));
                }
            }
        }
        Ok(())
    }

    /// Every place where the view mounts something or makes a link, as the plan names it.
    fn destinations(&self) -> Vec<PathBuf> {
        self.layers
            .dirs
            .iter()
            .chain(&self.layers.files)
            .map(|m| m.dest.clone())
            .chain(self.layers.hidden.iter().cloned())
            .chain(self.sockets.iter().cloned())
            .chain(self.x11.iter().cloned())
            .chain(self.binds.iter().map(|b| b.path.clone()))
            .chain(self.mounts.iter().map(|m| m.dest.clone()))
            .chain(self.symlinks.iter().map(|(_, l)| l.clone()))
            .chain(std::iter::once(self.stub.clone()))
            .chain(self.tree_link.clone())
            .collect()
    }

    /// Whether the view mounts what the plan puts at `d`: not when it would be strictly inside a folder that the app may write by a grant.
    pub fn mounted(&self, d: &Path) -> bool {
        !self.inside_writable(d)
    }

    /// The home folder, when the view mounts the private home of the app at it.
    fn private_root(&self) -> Option<&Path> {
        match (&self.home, &self.private_home) {
            (Some(h), Some(_)) => Some(h.as_path()),
            _ => None,
        }
    }

    /// A place strictly inside a folder that the app may write by a grant (an `rw` bind, at its own path): what is there is shown by that bind, and a
    /// mount point there would be a name that the app can change. Such a mount is left out.
    fn inside_writable(&self, dest: &Path) -> bool {
        let dest = self.norm(dest);
        self.binds.iter().filter(|b| b.rw).any(|b| {
            let b = self.norm(&b.path);
            b != dest && dest.starts_with(&b)
        })
    }

    /// The places of the mounts that belong in the private home: every mount whose place is strictly below the home, except the cache and what a
    /// writable grant already shows. Each is made below `HOME_MOUNTS`. The second value says whether it is part of the environment of the user.
    fn home_items(&self) -> Vec<(PathBuf, bool)> {
        let Some(h) = self.private_root() else {
            return Vec::new();
        };
        let env = self
            .layers
            .dirs
            .iter()
            .chain(&self.layers.files)
            .map(|m| (m.dest.clone(), true));
        let other = self
            .layers
            .hidden
            .iter()
            .chain(&self.sockets)
            .chain(&self.x11)
            .chain(self.binds.iter().map(|b| &b.path))
            .chain(self.mounts.iter().map(|m| &m.dest))
            .chain(self.symlinks.iter().map(|(_, l)| l))
            .map(|d| (d.clone(), false));
        env.chain(other)
            .map(|(d, e)| (self.norm(&d), e))
            .filter(|(d, _)| d != h && d.starts_with(h) && d != &h.join(".cache"))
            .filter(|(d, _)| !self.inside_writable(d))
            .collect()
    }

    /// Where the view makes the mount whose place is `p`, and where the stub and the inner stub find it: below `HOME_MOUNTS` for a mount of the
    /// home, `CACHE_MOUNT` for the cache and what is in it. Any other path is its own place.
    pub fn place(&self, p: &Path) -> PathBuf {
        let Some(h) = self.private_root() else {
            return p.to_path_buf();
        };
        let n = self.norm(p);
        let Ok(rel) = n.strip_prefix(h) else {
            return p.to_path_buf();
        };
        if rel.as_os_str().is_empty() {
            n
        } else if self.home_items().iter().any(|(d, _)| n.starts_with(d)) {
            home_place(h, &n).unwrap_or(n)
        } else if let Ok(r) = rel.strip_prefix(".cache") {
            below(CACHE_MOUNT, r)
        } else {
            n
        }
    }

    /// Where the stub and the inner stub find `p` in the view (the paths of the job: the Landlock rules, the program, the opened file), or None when `p`
    /// is inside a private folder of the app (below the root of the home or of the cache) and is not a mount: such a path is made of names that the app
    /// can change, and the stub never goes through it. The roots themselves are rules of their own.
    pub fn seen(&self, p: &Path) -> Option<PathBuf> {
        let Some(h) = self.private_root() else {
            return Some(p.to_path_buf());
        };
        let n = self.norm(p);
        if !n.starts_with(h) || n == h {
            return Some(n);
        }
        if n == h.join(".cache") {
            return Some(PathBuf::from(CACHE_MOUNT));
        }
        self.home_items()
            .iter()
            .any(|(d, _)| n.starts_with(d))
            .then(|| self.place(&n))
    }

    /// The links that put the mounts of the home at their usual places: one for the cache, one for each mount that is not inside another one.
    pub fn home_links(&self) -> Vec<HomeLink> {
        let Some(h) = self.private_root() else {
            return Vec::new();
        };
        let items = self.home_items();
        let mut out = vec![HomeLink {
            in_cache: false,
            rel: PathBuf::from(".cache"),
            target: PathBuf::from(CACHE_MOUNT),
            env: false,
        }];
        for (d, env) in &items {
            if items.iter().any(|(o, _)| o != d && d.starts_with(o)) {
                continue;
            }
            let Ok(rel) = d.strip_prefix(h) else { continue };
            let (in_cache, rel) = match rel.strip_prefix(".cache") {
                Ok(r) => (true, r.to_path_buf()),
                Err(_) => (false, rel.to_path_buf()),
            };
            let target = self.place(d);
            match out
                .iter_mut()
                .find(|l| l.in_cache == in_cache && l.rel == rel)
            {
                Some(l) => l.env &= env,
                None => out.push(HomeLink {
                    in_cache,
                    rel,
                    target,
                    env: *env,
                }),
            }
        }
        out
    }
}

fn os(s: &str) -> OsString {
    OsString::from(s)
}

/// The folder of the local X11 sockets, and the size of the tmpfs a copy gets there when `/tmp` is shared (room for the mount points only).
pub const X11_DIR: &str = "/tmp/.X11-unix";
const X11_DIR_SIZE: u64 = 64 * 1024;

/// Whether bubblewrap would make a mount point or a link below `/tmp` for this plan, other than the X11 sockets in `/tmp/.X11-unix`.
/// With a shared `/tmp` such a point would be made in a folder that the running copies of the app can change, and bubblewrap
/// follows a link there: then `/tmp` must not be shared. A path with `..` counts as below `/tmp`, and so does a place that the host reaches
/// through a link that leads into `/tmp` (`reaches_tmp`).
pub fn makes_points_in_tmp(plan: &ViewPlan) -> bool {
    let under = |p: &Path| {
        p.starts_with("/tmp")
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
    };
    let x11_ok = |p: &Path| {
        p.parent() == Some(Path::new(X11_DIR))
            && !p
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
    };
    plan.sockets.iter().any(|p| under(p))
        || plan.x11.iter().any(|p| !x11_ok(p))
        || plan.binds.iter().any(|b| under(&b.path))
        || plan.mounts.iter().any(|m| under(&m.dest))
        || plan.symlinks.iter().any(|(_, l)| under(l))
        || plan.ro_run_dirs.iter().any(|p| under(p))
        || plan.hidden.iter().any(|p| under(p))
        || plan
            .layers
            .dirs
            .iter()
            .chain(&plan.layers.files)
            .any(|m| under(&m.dest))
        || plan.layers.hidden.iter().any(|p| under(p))
        || plan.cameras.iter().any(|p| under(p))
        || plan.home.as_deref().is_some_and(under)
        || plan.runtime_dir.as_deref().is_some_and(under)
        || plan.tree_link.as_deref().is_some_and(under)
        || reaches_tmp(plan, &x11_ok)
}

/// Whether a place of the view that is not below `/tmp` by its names is reached on the host through a link that leads into `/tmp`: bubblewrap
/// follows the link and would make the point in the shared `/tmp`. The places below the private home and below the runtime folder are made in
/// mounts of the view (the folder of the mounts of the home, the runtime folder) and are not walked; the home and the runtime folder themselves
/// are. A place that cannot be followed counts as reaching `/tmp`. The same walk as `ViewPlan::check` (`host_reach`), done again only when
/// `/tmp` would be shared.
fn reaches_tmp(plan: &ViewPlan, x11_ok: &dyn Fn(&Path) -> bool) -> bool {
    let runtime: Vec<PathBuf> = plan
        .runtime_dir
        .iter()
        .flat_map(|r| [Some(r.clone()), fs::canonicalize(r).ok()])
        .flatten()
        .collect();
    let home = plan.private_root().map(Path::to_path_buf);
    let inside = |d: &Path, top: &Path| d != top && d.starts_with(top);
    plan.destinations()
        .into_iter()
        .chain(plan.home.clone())
        .chain(plan.runtime_dir.clone())
        .map(|d| plan.norm(&d))
        .filter(|d| !x11_ok(d))
        .filter(|d| {
            !home.as_deref().is_some_and(|h| inside(d, h)) && !runtime.iter().any(|r| inside(d, r))
        })
        .any(|d| host_reach(&d).is_none_or(|w| w.iter().any(|r| plan.norm(r).starts_with("/tmp"))))
}

/// The arguments of `bwrap`. Pure: the same plan gives the same arguments.
pub fn bwrap_args(plan: &ViewPlan) -> Vec<OsString> {
    let mut a = view_args(plan);
    a.push(os("--"));
    // The stub as the view shows it (below `HOME_MOUNTS` when the store is in the home): never a path through the private home of the app.
    a.push(plan.place(&plan.stub).into_os_string());
    a.push(os("--panpak-inner"));
    a.push(plan.fd.to_string().into());
    a
}

/// The arguments of `bwrap` that build the view, without the command that runs in it.
fn view_args(plan: &ViewPlan) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    // The process group of the app ends with the stub, and the app has no terminal to inject keys into.
    a.extend(
        [
            "--die-with-parent",
            "--new-session",
            "--unshare-user",
            "--unshare-pid",
        ]
        .map(os),
    );
    // SysV and POSIX IPC objects are separate, except with X11 (MIT-SHM needs the shared ones).
    if !plan.x11_access {
        a.push(os("--unshare-ipc"));
    }
    // Landlock filters TCP only. A new network namespace is what keeps UDP (DNS included) and every other
    // protocol away from the network; the loopback interface is all the app has left.
    if plan.no_network {
        a.push(os("--unshare-net"));
    }
    // The root is a new tmpfs: only the system folders come in. `/var` is an empty tmpfs with the
    // two links that name the runtime folder, so that old paths like /var/run/... still lead there.
    for (src, dest) in &plan.root.binds {
        a.extend([
            os("--ro-bind"),
            src.as_os_str().into(),
            dest.as_os_str().into(),
        ]);
    }
    // A folder of the system that the app must not read: an empty tmpfs over it, read-only.
    for d in &plan.hidden {
        a.extend([
            os("--tmpfs"),
            d.as_os_str().into(),
            os("--remount-ro"),
            d.as_os_str().into(),
        ]);
    }
    for (target, dest) in &plan.root.links {
        a.extend([
            os("--symlink"),
            target.as_os_str().into(),
            dest.as_os_str().into(),
        ]);
    }
    // The tree at a fixed path, the same for every version and every start (PANPAK-FORMAT.md §7.4): a link in the new root, so the tree is still
    // read through its real path, and its own relative links (the farm) lead where they do there. `root_layout` never copies a host link of that name.
    if let Some(t) = &plan.tree_link {
        a.extend([
            os("--symlink"),
            plan.place(t).into_os_string(),
            os(panpak_core::interp::TREE_LINK),
        ]);
    }
    a.extend(
        [
            "--tmpfs",
            "/var",
            "--symlink",
            "../run",
            "/var/run",
            "--symlink",
            "../run/lock",
            "/var/lock",
        ]
        .map(os),
    );
    match &plan.var_tmp {
        Some(t) => a.extend([os("--bind"), t.as_os_str().into(), os("/var/tmp")]),
        // No folder that the preparation made or checked: a tmpfs of this copy, with the cap of a private `/tmp`.
        None => a.extend([
            os("--size"),
            plan.tmp_size.to_string().into(),
            os("--tmpfs"),
            os("/var/tmp"),
        ]),
    }
    // `/dev` is bubblewrap's own minimal one (null, zero, full, random, urandom, tty, shm, and a devpts of its own with
    // `ptmx`), not the host's: a terminal emulator or an IDE opens a pty, and it must get one that belongs to the view, never
    // the host's devpts, where it would see the terminals of the user. The GPU nodes are put back by name.
    a.extend(
        [
            "--dev",
            "/dev",
            "--dev-bind-try",
            "/dev/dri",
            "/dev/dri",
            "--proc",
            "/proc",
        ]
        .map(os),
    );
    // `/proc/sys` is read-only by mount, for every app: a process that is the administrator of a network namespace of its own
    // cannot write the sysctl files of that namespace (an unprivileged bubblewrap does not cover it by itself), and it cannot remount.
    a.extend(["--ro-bind", "/proc/sys", "/proc/sys"].map(os));
    // The capture devices of the category `camera`, by name: never the rest of the host's `/dev`. Bubblewrap runs its arguments in order, and
    // its own `/dev` is made by then. `-try`: a camera unplugged since the stub asked it is left out, and the app starts without it.
    for node in &plan.cameras {
        a.extend([
            os("--dev-bind-try"),
            node.as_os_str().into(),
            node.as_os_str().into(),
        ]);
    }
    match &plan.shared_tmp {
        // The running copies can change the shared folder, and bubblewrap follows links when it makes a mount point: no point is made
        // in it. The X11 sockets go in a small tmpfs of this copy at `/tmp/.X11-unix`, made at every start, so that in the view of each
        // copy that name is a mount point, which the app can neither rename nor remove (`makes_points_in_tmp`).
        Some(dir) => a.extend([
            os("--bind"),
            dir.as_os_str().into(),
            os("/tmp"),
            os("--size"),
            X11_DIR_SIZE.to_string().into(),
            os("--tmpfs"),
            os(X11_DIR),
        ]),
        None => a.extend([
            os("--size"),
            plan.tmp_size.to_string().into(),
            os("--tmpfs"),
            os("/tmp"),
        ]),
    }
    a.extend(["--tmpfs", "/run"].map(os));
    if let Some(shm) = &plan.shared_shm {
        a.extend([os("--bind"), shm.as_os_str().into(), os("/dev/shm")]);
    }
    // The home folder is empty; the binds below put back only what the app needs. It comes after
    // /tmp and /run so that a home below them is not hidden again.
    // A mount that would be strictly inside a folder the app may write by a grant is left out: the grant shows that place already.
    let shown = |d: &Path| !plan.inside_writable(d);
    match (&plan.home, &plan.private_home) {
        // The home is the private folder of the app, and nothing else is mounted inside it: the cache, the environment of the user and every other
        // mount of the home are made below `/panpak` (`place`), and the links that lead there are made by the stub (`home_links`).
        (Some(h), Some(p)) => {
            a.extend([
                os("--bind"),
                p.data.as_os_str().into(),
                h.as_os_str().into(),
            ]);
            a.extend([os("--bind"), p.cache.as_os_str().into(), os(CACHE_MOUNT)]);
            for m in plan.layers.dirs.iter().filter(|m| shown(&m.dest)) {
                a.extend([
                    os("--ro-bind"),
                    m.src.as_os_str().into(),
                    plan.place(&m.dest).into_os_string(),
                ]);
            }
            for f in plan.layers.files.iter().filter(|m| shown(&m.dest)) {
                a.extend([
                    os("--ro-bind"),
                    f.src.as_os_str().into(),
                    plan.place(&f.dest).into_os_string(),
                ]);
            }
            for f in plan.layers.hidden.iter().filter(|d| shown(d)) {
                a.extend([
                    os("--ro-bind"),
                    os("/dev/null"),
                    plan.place(f).into_os_string(),
                ]);
            }
        }
        (Some(h), None) => a.extend([
            os("--perms"),
            os("0700"),
            os("--tmpfs"),
            h.as_os_str().into(),
        ]),
        _ => {}
    }
    for d in &plan.ro_run_dirs {
        a.extend([os("--ro-bind"), d.as_os_str().into(), d.as_os_str().into()]);
    }
    if let Some(rt) = &plan.runtime_dir {
        a.extend([
            os("--perms"),
            os("0700"),
            os("--tmpfs"),
            rt.as_os_str().into(),
        ]);
    }
    for s in plan.sockets.iter().chain(&plan.x11).filter(|s| shown(s)) {
        a.extend([
            os("--bind"),
            s.as_os_str().into(),
            plan.place(s).into_os_string(),
        ]);
    }
    for b in plan.binds.iter().filter(|b| shown(&b.path)) {
        a.extend([
            os(if b.rw { "--bind" } else { "--ro-bind" }),
            b.path.as_os_str().into(),
            plan.place(&b.path).into_os_string(),
        ]);
    }
    for m in plan.mounts.iter().filter(|m| shown(&m.dest)) {
        a.extend([
            os(if m.rw { "--bind" } else { "--ro-bind" }),
            m.src.as_os_str().into(),
            plan.place(&m.dest).into_os_string(),
        ]);
    }
    for (target, link) in plan.symlinks.iter().filter(|(_, l)| shown(l)) {
        a.extend([
            os("--symlink"),
            target.as_os_str().into(),
            plan.place(link).into_os_string(),
        ]);
    }
    // `systemd-run` of a converted app: the app is in its own unit already, and the view has no user manager to start another one; the command
    // runs in place (PANPAK-FORMAT.md §7.9). bwrap reads the memfd into a file of its own and mounts that read-only.
    if let Some(fd) = plan.systemd_run {
        a.extend([
            os("--perms"),
            os("0755"),
            os("--ro-bind-data"),
            OsString::from(fd.to_string()),
            os(SYSTEMD_RUN_PATH),
        ]);
    }
    // Nothing can be created in an empty home folder any more, outside the binds. The private home stays writable.
    if let (Some(h), None) = (&plan.home, &plan.private_home) {
        a.extend([os("--remount-ro"), h.as_os_str().into()]);
    }
    a.extend(["--remount-ro", "/var", "--remount-ro", "/"].map(os));
    a
}

/// The local X11 socket of `$DISPLAY` (`:N` or `:N.M`), if there is one.
pub fn x11_socket(display: Option<&str>) -> Option<PathBuf> {
    let d = display?.strip_prefix(':')?;
    let n: String = d.chars().take_while(char::is_ascii_digit).collect();
    if n.is_empty() {
        return None;
    }
    let p = PathBuf::from(format!("/tmp/.X11-unix/X{n}"));
    p.exists().then_some(p)
}

/// Replace this process with `bwrap`, which runs the inner stub. Returns only on error.
pub fn exec_bwrap(plan: &ViewPlan) -> Result<std::convert::Infallible> {
    let args = bwrap_args(plan);
    ensure!(
        args.iter().all(|a| !a.as_bytes().contains(&0)),
        "NUL in a bubblewrap argument"
    );
    let mut cmd = panpak_core::view_command(plan.own_sandbox)?;
    let program = cmd.get_program().to_string_lossy().into_owned();
    let err = cmd
        .args(&args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .exec();
    bail!("cannot run {program}: {err}")
}

static CHILD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// A termination signal was passed on to the app: its end by that signal is a normal end.
static FORWARDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn forward_signal(sig: libc::c_int) {
    let pid = CHILD.load(std::sync::atomic::Ordering::Relaxed);
    if pid > 0 {
        FORWARDED.store(true, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: kill is async-signal-safe.
        unsafe { libc::kill(pid, sig) };
    }
}

/// Run `cmd` outside any view and wait for it: its exit status as a shell gives it, and how it ended. A request to end this process goes to the app; Ctrl-C and Ctrl-\ reach the
/// app from its terminal, and this process ignores them.
pub fn run_as_child(cmd: &mut Command) -> std::io::Result<(i32, EndInfo)> {
    use std::os::unix::process::ExitStatusExt;
    let began = std::time::Instant::now();
    let mut child = cmd.spawn()?;
    CHILD.store(child.id() as i32, std::sync::atomic::Ordering::Relaxed);
    let forward = forward_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for (sig, how) in [
        (libc::SIGTERM, forward),
        (libc::SIGHUP, forward),
        (libc::SIGINT, libc::SIG_IGN),
        (libc::SIGQUIT, libc::SIG_IGN),
    ] {
        // SAFETY: the handler only calls kill; the app was started before, with the actions of this process.
        unsafe { libc::signal(sig, how) };
    }
    let status = child.wait()?;
    let info = EndInfo {
        code: status.code(),
        signal: status.signal(),
        forwarded: FORWARDED.load(std::sync::atomic::Ordering::Relaxed),
        secs: began.elapsed().as_secs_f64(),
    };
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    Ok((code, info))
}

/// How the app ended: its status, whether a stop signal was passed on by this process, and how long it ran.
#[derive(Debug, Clone, Copy)]
pub struct EndInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub forwarded: bool,
    pub secs: f64,
}

/// Run `bwrap` as a child and stay until it ends, so that `keep` (the opener server) lives as long
/// as the app. Termination signals go on to `bwrap`; its exit status becomes ours. `ended` is called with
/// `keep`, whether the end was normal (exit status 0, or a signal that this process passed on) and how it ended, before
/// `keep` is dropped. Returns only on error.
pub fn run_bwrap<K>(
    plan: &ViewPlan,
    keep: K,
    capture: bool,
    ended: impl FnOnce(&K, bool, EndInfo, &[u8]),
    own: Option<OwnSandbox>,
    channel: Option<crate::window::Channel>,
) -> Result<std::convert::Infallible> {
    use std::os::unix::process::ExitStatusExt;
    let args = bwrap_args(plan);
    ensure!(
        args.iter().all(|a| !a.as_bytes().contains(&0)),
        "NUL in a bubblewrap argument"
    );
    let began = std::time::Instant::now();
    // The standard error of the app goes through a pipe to this process only when `capture` is asked and it is not a terminal (an app that writes to a terminal keeps its
    // real terminal: isatty, colours): every byte is copied to our own standard error at once (the journal gets what it got) and the last `TAIL_MAX` are kept.
    let capturing = capture && !stderr_is_terminal();
    let mut cmd = panpak_core::view_command(plan.own_sandbox)?;
    let program = cmd.get_program().to_string_lossy().into_owned();
    cmd.args(&args).envs(plan.env.iter().map(|(k, v)| (k, v)));
    if capturing {
        cmd.stderr(std::process::Stdio::piped());
    }
    if let Some(c) = &channel {
        c.give(&mut cmd);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("cannot run {program}"))?;
    drop(channel);
    let tail = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    if let Some(pipe) = child.stderr.take() {
        let tail = tail.clone();
        std::thread::spawn(move || {
            copy_and_keep(pipe, std::io::stderr(), &tail);
            let _ = done_tx.send(());
        });
    }
    CHILD.store(child.id() as i32, std::sync::atomic::Ordering::Relaxed);
    let ended_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let verifier = own.as_ref().map(|o| {
        let (profile, ask_when_off, pid, ended_flag, closed) = (
            o.profile,
            o.ask_when_off,
            child.id() as i32,
            ended_flag.clone(),
            closed.clone(),
        );
        // Taken before the wait, so it names this child and no later process with the same number.
        let target = Target::of(pid);
        std::thread::spawn(move || {
            verify_own_sandbox(
                profile,
                ask_when_off,
                &target,
                OWN_SANDBOX_LIMIT,
                &ended_flag,
                &closed,
            )
        })
    });
    if let Some(app) = &plan.watch_tmp {
        watch_tmp(child.id() as i32, app.clone(), plan.shared_tmp.is_some());
    }
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: the handler only calls kill.
        unsafe {
            libc::signal(
                sig,
                forward_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
            )
        };
    }
    let status = child.wait()?;
    ended_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    // The verification ends at its next look (at most 100 ms and one read of `/proc`): it may have sent its signal and not yet written why.
    if let Some(v) = verifier {
        let _ = v.join();
    }
    // Closed by the verification: a decision of Panpak, not a failed start (it does not count towards going back to an earlier version). Only
    // a view that its signal ended: one that ended by itself just before has its own end.
    let closed = closed
        .lock()
        .map(|c| c.clone())
        .unwrap_or(None)
        .filter(|_| status.signal() == Some(libc::SIGKILL));
    let forwarded = FORWARDED.load(std::sync::atomic::Ordering::Relaxed) || closed.is_some();
    let info = EndInfo {
        code: status.code(),
        signal: status.signal(),
        forwarded,
        secs: began.elapsed().as_secs_f64(),
    };
    // The view ends with its first process (`--unshare-pid`), so the pipe is closed soon; a bound all the same, so that nothing can hold the end of the app.
    if capturing {
        let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
    }
    let kept = tail.lock().map(|t| t.clone()).unwrap_or_default();
    ended(
        &keep,
        status.code() == Some(0) || (forwarded && status.signal().is_some()),
        info,
        &kept,
    );
    drop(keep);
    // What was made for this view does not go on to the start that the person may ask for after it ("Start without protection").
    for fd in std::iter::once(plan.fd).chain(plan.systemd_run) {
        // SAFETY: fcntl with integers on descriptors of this process.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    if let (Some(why), Some(o)) = (closed, own) {
        (o.not_on)(&why);
    }
    std::process::exit(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
    )
}

/// An app with its own sandbox (PANPAK-FORMAT.md §9.10): the profile that the verification follows, and what to do after the view was closed because the
/// protection was not on (the window, and maybe a start without protection).
pub struct OwnSandbox {
    pub profile: &'static panpak_core::inner_sandbox::Profile,
    /// A converted browser (`inner_sandbox::Else::Ask`): it is closed also when the app turned its own sandbox off.
    pub ask_when_off: bool,
    pub not_on: Box<dyn FnOnce(&str)>,
}

/// How long a process that cannot be placed must stay so before the verification takes it as "not on" (§9.10).
pub const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

/// The time the sandbox of the app has to come on (§9.10; owner decision of 2026-12-14).
pub const OWN_SANDBOX_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The child that the verification may end: its number, for `/proc`, and a pidfd taken before the wait, so that the signal never reaches a
/// later process with the same number.
pub(crate) struct Target {
    pid: i32,
    pidfd: Option<std::os::fd::OwnedFd>,
}

impl Target {
    pub(crate) fn of(pid: i32) -> Self {
        use std::os::fd::FromRawFd;
        // SAFETY: pidfd_open (Linux 5.3) takes plain integers; a descriptor it returns is ours alone.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        let pidfd = (fd >= 0).then(|| unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) });
        Target { pid, pidfd }
    }

    /// SIGKILL to the child; true when it was sent (the child had not been waited for yet).
    fn kill(&self, ended: &std::sync::atomic::AtomicBool) -> bool {
        use std::os::fd::AsRawFd;
        match &self.pidfd {
            // SAFETY: pidfd_send_signal on a descriptor that this process owns, with no siginfo.
            Some(fd) => unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fd.as_raw_fd(),
                    libc::SIGKILL,
                    0usize,
                    0u32,
                ) == 0
            },
            // Without a pidfd (it could not be taken): by number, only while the child was not waited for (`ended` is set right after the wait).
            None => {
                !ended.load(std::sync::atomic::Ordering::SeqCst)
                    // SAFETY: kill with plain integers.
                    && unsafe { libc::kill(self.pid, libc::SIGKILL) } == 0
            }
        }
    }
}

/// The verification, on a thread next to `bwrap` (`target`): the processes of the view are read every 100 ms until the protection is on, the app
/// turned its own sandbox off, the view ended, or `limit` runs out. When it is not on (fail closed: a state that cannot be read, a process that
/// cannot be placed, no page in time), the view is ended with SIGKILL to `bwrap` (`--die-with-parent` takes the app with it) and the reason goes
/// into `closed`; a view that had already ended by itself is left as it is, with no reason, so no window follows.
pub(crate) fn verify_own_sandbox(
    profile: &'static panpak_core::inner_sandbox::Profile,
    ask_when_off: bool,
    target: &Target,
    limit: std::time::Duration,
    ended: &std::sync::atomic::AtomicBool,
    closed: &std::sync::Mutex<Option<String>>,
) {
    use panpak_core::inner_sandbox::{judge, main_of, read_tree, Verdict};
    let began = std::time::Instant::now();
    // A process that cannot be placed may be passing through a state that the check cannot tell apart (a child between its clone and its
    // exec still has the arguments of its parent): such a "not on" is final only when it stays for `SETTLE`, or when the time runs out.
    let mut since: Option<std::time::Instant> = None;
    let verdict = loop {
        if ended.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let v = match read_tree(target.pid) {
            Err(e) => {
                break Verdict::NotOn(format!(
                    "the state of the processes of the app cannot be read: {e}"
                ))
            }
            Ok(t) => match main_of(&t) {
                Ok(None) => Verdict::Wait, // the inner stub has not become the app yet
                Ok(Some(main)) => off_is_not_on(judge(profile, main, &t), ask_when_off),
                Err(n) => Verdict::NotOn(format!(
                    "{n} processes of the view could be the main process of the app"
                )),
            },
        };
        let out_of_time = began.elapsed() >= limit;
        match v {
            Verdict::NotOn(why) => {
                let first = *since.get_or_insert_with(std::time::Instant::now);
                if first.elapsed() >= SETTLE || out_of_time {
                    break Verdict::NotOn(why);
                }
            }
            Verdict::Wait if out_of_time => {
                break Verdict::NotOn(format!("no page process came in {} ms", limit.as_millis()))
            }
            Verdict::Wait => since = None,
            v => break v,
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    if panpak_core::debug_enabled() {
        eprintln!(
            "panpak: debug: own sandbox: {verdict:?} after {:.0} ms",
            began.elapsed().as_secs_f64() * 1000.0
        );
    }
    if let Verdict::NotOn(why) = verdict {
        if target.kill(ended) {
            if let Ok(mut c) = closed.lock() {
                *c = Some(why);
            }
        }
    }
}

/// A converted browser (`inner_sandbox::Else::Ask`) that turned its own sandbox off is not left open.
fn off_is_not_on(
    v: panpak_core::inner_sandbox::Verdict,
    ask_when_off: bool,
) -> panpak_core::inner_sandbox::Verdict {
    use panpak_core::inner_sandbox::Verdict;
    match v {
        Verdict::OffByApp if ask_when_off => {
            Verdict::NotOn("the app turned its own sandbox off".into())
        }
        v => v,
    }
}

/// The most bytes of the standard error of an app that are kept (the last ones).
pub const TAIL_MAX: usize = 16 * 1024;

fn stderr_is_terminal() -> bool {
    // SAFETY: isatty only looks at the descriptor.
    unsafe { libc::isatty(2) == 1 }
}

/// Copy `from` to `to` until the end, at once (a write that fails is ignored: the app must never be held back), and keep the last `TAIL_MAX` bytes in `tail`.
pub fn copy_and_keep(
    mut from: impl std::io::Read,
    mut to: impl std::io::Write,
    tail: &std::sync::Mutex<Vec<u8>>,
) {
    let mut buf = [0u8; 8192];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        let _ = to.write_all(&buf[..n]);
        let _ = to.flush();
        if let Ok(mut t) = tail.lock() {
            t.extend_from_slice(&buf[..n]);
            if t.len() > TAIL_MAX {
                let cut = t.len() - TAIL_MAX;
                t.drain(..cut);
            }
        }
    }
}

/// Is the file system with `blocks` blocks of which `free` are free nearly full? Under 2 percent free counts.
pub fn tmp_is_full(blocks: u64, free: u64) -> bool {
    blocks > 0 && free.saturating_mul(50) < blocks
}

/// What the user is told when the `/tmp` of an app is full: a tmpfs of its own with a cap, or the memory of the system's
/// `/dev/shm`, which other programs use too.
pub fn tmp_full_message(app: &str, size: u64, shared: bool) -> String {
    use panpak_core::{
        i18n::{fill, tr},
        messages as m,
    };
    let id = if shared {
        m::TMP_FULL_SHARED
    } else {
        m::TMP_FULL_OWN
    };
    fill(
        &tr(id),
        &[
            ("app", app.to_string()),
            ("mib", (size / (1024 * 1024)).to_string()),
        ],
    )
}

/// One process inside the view that started as `child` (bubblewrap's first child): its root is not the host's.
fn process_in_view(child: i32) -> Option<i32> {
    use std::os::unix::fs::MetadataExt;
    let host = fs::metadata("/").ok()?;
    let mut todo = vec![child];
    while let Some(pid) = todo.pop() {
        let Ok(root) = fs::metadata(format!("/proc/{pid}/root/")) else {
            continue;
        };
        if (root.dev(), root.ino()) != (host.dev(), host.ino()) {
            return Some(pid);
        }
        if let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) {
            for t in tasks.flatten() {
                if let Ok(kids) = fs::read_to_string(t.path().join("children")) {
                    todo.extend(
                        kids.split_whitespace()
                            .filter_map(|k| k.parse::<i32>().ok()),
                    );
                }
            }
        }
    }
    None
}

/// While the app runs: when its `/tmp` is full, say it once, in the log and in a notification. A failed write
/// to a full `/tmp` is otherwise only the app's own error, if it shows one.
fn watch_tmp(child: i32, app: String, shared: bool) {
    std::thread::spawn(move || {
        let mut told = false;
        let mut watched = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if unsafe { libc::kill(child, 0) } != 0 {
                return;
            }
            let pid = match watched {
                Some(p) => p,
                None => match process_in_view(child) {
                    Some(p) => *watched.insert(p),
                    None => continue,
                },
            };
            let Ok(path) = std::ffi::CString::new(format!("/proc/{pid}/root/tmp")) else {
                return;
            };
            let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
                watched = None;
                continue;
            }
            let full = tmp_is_full(st.f_blocks as u64, st.f_bavail as u64);
            if full && !told {
                let size = (st.f_blocks as u64).saturating_mul(st.f_frsize as u64);
                let msg = tmp_full_message(&app, size, shared);
                eprintln!("panpak: {msg}");
                panpak_core::chooserhost::notify("Panpak", &msg);
            }
            told = full;
        }
    });
}

/// Drop duplicates, keep the order.
pub fn unique(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

/// The parent of `p` that exists, for a rename grant.
pub fn existing_parent(p: &Path) -> Option<PathBuf> {
    p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::{verify_own_sandbox, Target};
    use panpak_core::inner_sandbox::CHROMIUM;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::{atomic::AtomicBool, Mutex};
    use std::time::Duration;

    #[test]
    fn a_browser_that_turned_its_sandbox_off_is_not_on_and_another_app_is_left_open() {
        use super::off_is_not_on;
        use panpak_core::inner_sandbox::Verdict;
        assert!(matches!(
            off_is_not_on(Verdict::OffByApp, true),
            Verdict::NotOn(_)
        ));
        assert_eq!(off_is_not_on(Verdict::OffByApp, false), Verdict::OffByApp);
        for v in [Verdict::On, Verdict::Wait] {
            assert_eq!(off_is_not_on(v.clone(), true), v);
        }
    }

    #[test]
    fn a_job_without_the_sandbox_of_the_app_has_no_profile_and_the_start_of_the_author() {
        let mut job: super::Job = toml::from_str(
            "version = 1\ntree = \"/t\"\nrw = []\nro = []\nsockets = []\nallow_unfiltered = false\nprogram = \"/t/a\"\nargs = [\"x\", \"https://a\"]\nenv_set = [[\"A\", \"1\"]]\nenv_remove = [\"Q\", \"B\"]\n[manifest.app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n[manifest.permissions]\ninner_sandbox = \"chromium\"\ninner_sandbox_else = \"no-sandbox\"\n",
        )
        .unwrap();
        assert!(!job.go_on_without_own_sandbox(|_| panic!("not an app that goes on")));
        let e = super::OwnElse {
            at: 1,
            arg: Some("--no-sandbox".into()),
            env: Some(("Q".into(), "1".into())),
        };
        job.own_else = Some(e.clone());
        assert!(job.go_on_without_own_sandbox(|_| true));
        assert!(panpak_core::inner_sandbox::of(&job.manifest).is_some());
        assert_eq!(job.args, ["x", "https://a"]);
        job.own_else = Some(e);
        assert!(job.go_on_without_own_sandbox(|_| false));
        assert!(panpak_core::inner_sandbox::of(&job.manifest).is_none());
        assert_eq!(job.args, ["x", "--no-sandbox", "https://a"]);
        assert_eq!(job.env_remove, ["B"]);
        assert!(job.env_set.contains(&("Q".into(), "1".into())));
    }

    /// The closing of the view: a child whose app never makes a page is ended when the time runs out, with the reason; a view that ended by
    /// itself is left alone and gets no reason (so no window); a child already waited for is never signalled.
    #[test]
    fn a_view_whose_sandbox_does_not_come_on_is_ended() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let (ended, closed) = (AtomicBool::new(false), Mutex::new(None));
        let target = Target::of(child.id() as i32);
        assert!(target.pidfd.is_some());
        let t0 = std::time::Instant::now();
        verify_own_sandbox(
            &CHROMIUM,
            false,
            &target,
            Duration::from_millis(300),
            &ended,
            &closed,
        );
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "the view is ended");
        assert!(t0.elapsed() < Duration::from_secs(5));
        let why = closed.lock().unwrap().clone().expect("the reason");
        assert!(why.contains("no page process"), "{why}");

        // Ended by itself first: nothing is done.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let (ended, closed) = (AtomicBool::new(true), Mutex::new(None));
        verify_own_sandbox(
            &CHROMIUM,
            false,
            &Target::of(child.id() as i32),
            Duration::from_millis(300),
            &ended,
            &closed,
        );
        assert!(closed.lock().unwrap().is_none());
        assert_eq!(child.try_wait().unwrap(), None, "still running");
        let _ = child.kill();
        let _ = child.wait();

        // Waited for already: the pidfd names that process, which is gone, so no signal and no reason.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let target = Target::of(child.id() as i32);
        child.wait().unwrap();
        let (ended, closed) = (AtomicBool::new(false), Mutex::new(None));
        verify_own_sandbox(
            &CHROMIUM,
            false,
            &target,
            Duration::from_millis(100),
            &ended,
            &closed,
        );
        assert!(closed.lock().unwrap().is_none());
    }

    #[test]
    fn the_standard_error_is_copied_at_once_and_only_the_last_bytes_are_kept() {
        struct Bad;
        impl std::io::Write for Bad {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "closed",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        // everything is copied, and the tail is the last TAIL_MAX bytes
        let data: Vec<u8> = (0..(TAIL_MAX * 2 + 123)).map(|i| (i % 251) as u8).collect();
        let (tail, mut out) = (std::sync::Mutex::new(Vec::new()), Vec::new());
        copy_and_keep(&data[..], &mut out, &tail);
        assert_eq!(out, data);
        let t = tail.lock().unwrap();
        assert_eq!(t.len(), TAIL_MAX);
        assert_eq!(&t[..], &data[data.len() - TAIL_MAX..]);
        drop(t);
        // a short input is kept whole; an output that fails does not stop the reading (the app is never held back)
        let tail = std::sync::Mutex::new(Vec::new());
        copy_and_keep(&b"boom\nsecond line\n"[..], Bad, &tail);
        assert_eq!(&tail.lock().unwrap()[..], b"boom\nsecond line\n");
        // nothing read, nothing kept
        let tail = std::sync::Mutex::new(Vec::new());
        copy_and_keep(&b""[..], Vec::new(), &tail);
        assert!(tail.lock().unwrap().is_empty());
    }

    use super::*;

    fn plan() -> ViewPlan {
        ViewPlan {
            root: root_layout(Path::new("/")),
            hidden: Vec::new(),
            runtime_dir: Some("/run/user/1000".into()),
            sockets: vec![
                "/run/user/1000/wayland-0".into(),
                "/run/systemd/journal/socket".into(),
            ],
            ro_run_dirs: vec!["/run/systemd/resolve".into()],
            x11: vec![],
            home: Some("/home/u".into()),
            home_alias: None,
            private_home: Some(PrivateHome {
                data: "/home/u/.local/share/panpak/userdata/org.example.app".into(),
                cache: "/home/u/.cache/panpak/org.example.app".into(),
            }),
            layers: Layers {
                dirs: vec![
                    Mount::ro(
                        "/home/u/.config/gtk-3.0".into(),
                        "/home/u/.config/gtk-3.0".into(),
                    ),
                    Mount::ro(
                        "/home/u/.local/share/icons/Adwaita".into(),
                        "/home/u/.local/share/icons/Adwaita".into(),
                    ),
                ],
                files: vec![Mount::ro(
                    "/home/u/.config/kdeglobals".into(),
                    "/home/u/.config/kdeglobals".into(),
                )],
                hidden: vec!["/home/u/.config/gtk-3.0/bookmarks".into()],
            },
            binds: merge_binds(vec![
                Bind {
                    path: "/home/u/.local/share/panpak/trees/abc".into(),
                    rw: false,
                },
                Bind {
                    path: "/home/u/Documents".into(),
                    rw: true,
                },
                Bind {
                    path: "/home/u/.local/share/panpak/runtimes/1/panpak-stub".into(),
                    rw: false,
                },
            ]),
            mounts: vec![],
            symlinks: vec![],
            tmp_size: TMP_SIZE,
            shared_tmp: None,
            watch_tmp: None,
            var_tmp: None,
            shared_shm: None,
            x11_access: false,
            no_network: false,
            tree_link: Some("/home/u/.local/share/panpak/trees/abc".into()),
            cameras: Vec::new(),
            env: Vec::new(),
            own_sandbox: false,
            stub: "/home/u/.local/share/panpak/runtimes/1/panpak-stub".into(),
            fd: 7,
            systemd_run: None,
        }
    }

    fn strings(plan: &ViewPlan) -> Vec<String> {
        bwrap_args(plan)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn pos(a: &[String], seq: &[&str]) -> Option<usize> {
        a.windows(seq.len())
            .position(|w| w.iter().zip(seq).all(|(x, y)| x == y))
    }

    /// The places where bubblewrap makes a mount point or a link, in the order of the arguments.
    fn mount_points(a: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < a.len() && a[i] != "--" {
            match a[i].as_str() {
                "--bind" | "--ro-bind" | "--dev-bind" | "--dev-bind-try" | "--bind-try"
                | "--ro-bind-try" | "--symlink" => {
                    out.push(a[i + 2].clone());
                    i += 3;
                }
                "--tmpfs" | "--dev" | "--proc" | "--mqueue" => {
                    out.push(a[i + 1].clone());
                    i += 2;
                }
                "--ro-bind-data" => {
                    out.push(a[i + 2].clone());
                    i += 3;
                }
                "--remount-ro" | "--size" | "--perms" | "--chdir" => i += 2,
                _ => i += 1,
            }
        }
        out
    }

    #[test]
    fn nothing_is_mounted_inside_the_private_home_or_the_cache() {
        // THREAT-MODEL.md, "Mount points of the view": bubblewrap makes no mount point below the home (the private home of the app is mounted
        // there) nor in the cache, and never goes through them to start the inner stub or to link the tree.
        let mut p = plan();
        p.sockets.push("/home/u/.local/share/app/socket".into());
        p.mounts.push(Mount::ro(
            "/home/u/.Xauthority".into(),
            "/home/u/.Xauthority".into(),
        ));
        p.symlinks.push((
            "/run/user/1000/bus".into(),
            "/home/u/.local/share/app/bus".into(),
        ));
        p.binds.push(Bind {
            path: "/home/u/.cache/thumbnails".into(),
            rw: false,
        });
        p.binds.push(Bind {
            path: "/home/u/Documents/sub/file.txt".into(),
            rw: false,
        });
        let a = strings(&p);
        let points = mount_points(&a);
        assert!(points.contains(&"/home/u".to_string()), "{points:?}");
        for d in &points {
            assert!(
                !d.starts_with("/home/u/"),
                "a mount point inside the private home: {d}\n{a:?}"
            );
        }
        assert!(points.contains(&CACHE_MOUNT.to_string()));
        assert!(points.contains(&"/panpak/home/.config/gtk-3.0".to_string()));
        assert!(points.contains(&"/panpak/home/.cache/thumbnails".to_string()));
        assert!(
            !points.contains(&"/panpak/home/Documents/sub/file.txt".to_string()),
            "a file inside a writable grant is shown by the grant, not mounted again"
        );
        let cmd = &a[a.iter().position(|x| x == "--").unwrap() + 1];
        assert_eq!(
            cmd,
            "/panpak/home/.local/share/panpak/runtimes/1/panpak-stub"
        );
        assert!(
            pos(
                &a,
                &[
                    "--symlink",
                    "/panpak/home/.local/share/panpak/trees/abc",
                    "/t"
                ]
            )
            .is_some(),
            "{a:?}"
        );
        // The sources: only the two private folders themselves come from the folders of the app.
        let data = "/home/u/.local/share/panpak/userdata/org.example.app";
        let cache = "/home/u/.cache/panpak/org.example.app";
        assert_eq!(a.iter().filter(|x| x.starts_with(data)).count(), 1);
        assert_eq!(a.iter().filter(|x| x.starts_with(cache)).count(), 1);
    }

    #[test]
    fn a_home_named_through_a_link_is_placed_as_the_canonical_one() {
        // `/home` a link to `var/home`: the plan names the home by its canonical path, the paths of the user come with the name that `HOME`
        // gives. No mount point is made below either name but the home itself.
        let mut p = plan();
        p.home = Some("/var/home/u".into());
        p.home_alias = Some("/home/u".into());
        p.private_home = Some(PrivateHome {
            data: "/var/home/u/.local/share/panpak/userdata/org.example.app".into(),
            cache: "/var/home/u/.cache/panpak/org.example.app".into(),
        });
        p.mounts.push(Mount::ro(
            "/home/u/.Xauthority".into(),
            "/home/u/.Xauthority".into(),
        ));
        assert!(p.check().is_ok(), "{:?}", p.check());
        let a = strings(&p);
        let points = mount_points(&a);
        assert!(points.contains(&"/var/home/u".to_string()), "{points:?}");
        for d in &points {
            assert!(
                !d.starts_with("/home/u/") && !d.starts_with("/var/home/u/"),
                "a mount point inside the private home: {d}\n{a:?}"
            );
        }
        assert!(points.contains(&"/panpak/home/.config/gtk-3.0".to_string()));
        assert!(points.contains(&"/panpak/home/.Xauthority".to_string()));
        assert_eq!(
            p.place(Path::new("/home/u/.local/share/panpak/trees/abc")),
            Path::new("/panpak/home/.local/share/panpak/trees/abc")
        );
        assert_eq!(
            p.seen(Path::new("/home/u/.cache")),
            Some(PathBuf::from(CACHE_MOUNT))
        );
        // A mount of the proxy inside the writable grant, named by either name: refused.
        p.mounts
            .push(Mount::ro("/run/x".into(), "/home/u/Documents/bus".into()));
        assert!(p.check().is_err());
    }

    #[test]
    fn the_plan_refuses_what_the_view_cannot_make_safely() {
        assert!(plan().check().is_ok(), "{:?}", plan().check());
        // The home below the folder of the mounts of the home.
        let mut p = plan();
        p.home = Some("/panpak/u".into());
        p.private_home = None;
        assert!(p.check().is_err());
        // A mount or link that hides what the host has, inside a folder the app may write: left out it would give the host's object.
        let mut p = plan();
        p.symlinks
            .push(("/run/user/1000/bus".into(), "/home/u/Documents/bus".into()));
        assert!(p.check().is_err());
        let mut p = plan();
        p.mounts.push(Mount::ro(
            "/run/x/proxy".into(),
            "/home/u/Documents/proxy".into(),
        ));
        assert!(p.check().is_err());
        // A grant that is or holds a place that the view makes itself.
        for g in [
            "/",
            "/tmp",
            "/run",
            "/run/user",
            "/run/user/1000",
            "/var",
            "/proc",
            "/panpak",
        ] {
            let mut p = plan();
            p.binds.push(Bind {
                path: g.into(),
                rw: false,
            });
            assert!(p.check().is_err(), "{g}");
        }
        // A file below such a place is not one of them.
        let mut p = plan();
        p.binds.push(Bind {
            path: "/tmp/notes.txt".into(),
            rw: true,
        });
        assert!(p.check().is_ok(), "{:?}", p.check());
    }

    #[test]
    fn a_file_given_on_its_own_is_never_mounted_from_a_private_folder_or_below_what_the_app_writes()
    {
        let roots = [
            PathBuf::from("/home/u/.local/share/panpak/userdata"),
            PathBuf::from("/home/u/.cache/panpak"),
            PathBuf::from("/dev/shm/panpak-1000"),
        ];
        let rt = Some(Path::new("/run/user/1000"));
        let refused = |p: &str| open_mount_refusal(Path::new(p), &roots, rt).is_some();
        assert!(refused(
            "/home/u/.local/share/panpak/userdata/org.example.app/a.txt"
        ));
        assert!(refused("/home/u/.cache/panpak/.tmp/org.example.app/b"));
        assert!(refused("/dev/shm/panpak-1000/org.example.app/c"));
        assert!(
            refused("/var/tmp/notes.txt"),
            "below the temporary files of the app"
        );
        assert!(refused("/dev/shm/x"));
        assert!(refused("/dev/shm"), "the shared memory of the view itself");
        assert!(
            refused("/home/u/.cache"),
            "a folder for renaming that holds the caches of the apps"
        );
        assert!(
            refused("/home/u/.local/share/panpak"),
            "a folder for renaming that holds the homes of the apps"
        );
        assert!(
            refused("/tmp"),
            "a folder for renaming that is a place of the view"
        );
        assert!(refused("/run/user"), "holds the runtime folder");
        assert!(!refused("/home/u/Documents/a.txt"));
        assert!(
            !refused("/tmp/notes.txt"),
            "the view makes /tmp new: a file there is mounted in that new tree"
        );
        assert!(!refused("/home/u/.local/share/panpak-notes.txt"));
        // The plan refuses the same places, whoever puts them there.
        for b in ["/var/tmp/notes.txt", "/dev/shm/x"] {
            let mut p = plan();
            p.binds.push(Bind {
                path: b.into(),
                rw: false,
            });
            assert!(p.check().is_err(), "{b}");
        }
    }

    #[test]
    fn the_place_of_a_store_file_is_the_one_the_app_sees() {
        let h = Some(Path::new("/var/home/u"));
        let a = Some(Path::new("/home/u"));
        let t = "/panpak/home/.local/share/panpak/trees/abc";
        assert_eq!(
            store_place(h, a, Path::new("/var/home/u/.local/share/panpak/trees/abc")),
            Path::new(t)
        );
        assert_eq!(
            store_place(h, a, Path::new("/home/u/.local/share/panpak/trees/abc")),
            Path::new(t)
        );
        assert_eq!(
            store_place(h, a, Path::new("/opt/panpak/trees/abc")),
            Path::new("/opt/panpak/trees/abc")
        );
        assert_eq!(
            store_place(None, None, Path::new("/home/u/x")),
            Path::new("/home/u/x")
        );
    }

    #[test]
    fn a_walk_longer_than_the_bound_is_refused() {
        // Four links, each with 800 steps `x/..` before the next: 6400 entries with 4 links, refused by the bound and not by the cap of 40
        // links; one link alone (1600 entries) is walked.
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target")
            .join(format!("view-walk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("x")).unwrap();
        let d = fs::canonicalize(&d).unwrap();
        let steps = "x/../".repeat(800);
        for (from, to) in [("a", "b"), ("b", "c"), ("c", "e"), ("e", "end")] {
            std::os::unix::fs::symlink(format!("{steps}{to}"), d.join(from)).unwrap();
        }
        let long = host_reach(&d.join("a"));
        let short = host_reach(&d.join("e"));
        let _ = fs::remove_dir_all(&d);
        assert!(long.is_none(), "more than MAX_WALK entries are refused");
        let short = short.expect("one link is walked");
        assert!(short.len() < MAX_WALK && short.last() == Some(&d.join("end")));
    }

    #[test]
    fn without_a_private_home_the_names_are_checked() {
        // Nothing is walked on the host then: a place or the runtime folder with a `..`, or below a folder that the app writes, is refused by
        // its names. The sockets of the plan are left out, as their places move with the runtime folder.
        let base = || {
            let mut p = plan();
            p.private_home = None;
            p.sockets.clear();
            p
        };
        assert!(base().check().is_ok(), "{:?}", base().check());
        let refusal = |p: ViewPlan| format!("{:#}", p.check().unwrap_err());
        for (place, reason) in [
            ("/opt/a/../b", "has `..` in a place"),
            ("/home/u/Documents/../x", "has `..` in a place"),
            ("/opt/../../etc", "goes above `/`"),
        ] {
            let mut p = base();
            p.binds[0].path = place.into();
            let r = refusal(p);
            assert!(r.contains(reason), "{place}: {r}");
        }
        for (runtime, reason) in [
            ("/run/user/1000/../1000", "has `..`"),
            ("/../run/user/1000", "goes above `/`"),
        ] {
            let mut p = base();
            p.runtime_dir = Some(runtime.into());
            let r = refusal(p);
            assert!(r.contains(reason), "{runtime}: {r}");
        }
        // Below a folder that the app writes: the refusal that says why and what to do.
        let mut p = base();
        p.runtime_dir = Some("/var/tmp/rt".into());
        let e = p.check().unwrap_err();
        assert_eq!(
            panpak_core::code_of(&e, panpak_core::ErrorCode::E2000),
            panpak_core::ErrorCode::E3003,
            "{e:#}"
        );
        assert!(format!("{e:#}").contains("/var/tmp/rt"), "{e:#}");
    }

    #[test]
    fn a_place_that_reaches_the_home_through_a_link_of_the_host_is_refused() {
        // In a folder of the test: `alias` is a link to `home`, which the plan names by its real path only; `dangling` leads to a name of the home
        // that is not there, `elsewhere` to a name outside it.
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target")
            .join(format!("view-alias-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("home/Documents")).unwrap();
        // By its real path: the folder of the test must have no `..` of its own, which would make every place below it refused for that.
        let d = fs::canonicalize(&d).unwrap();
        std::os::unix::fs::symlink(d.join("home"), d.join("alias")).unwrap();
        let home = fs::canonicalize(d.join("home")).unwrap();
        let mut p = plan();
        p.home = Some(home.clone());
        p.private_home = Some(PrivateHome {
            data: home.join(".local/share/panpak/userdata/org.example.app"),
            cache: home.join(".cache/panpak/org.example.app"),
        });
        p.layers = Layers::default();
        p.binds = vec![Bind {
            path: d.join("alias/Documents"),
            rw: true,
        }];
        p.tree_link = None;
        p.stub = "/usr/libexec/panpak-stub".into();
        let refused = p.check();
        // The same folder named as the plan names the home is made below the folder of the mounts.
        p.binds[0].path = home.join("Documents");
        let named = p.check();
        std::os::unix::fs::symlink(home.join("missing"), d.join("dangling")).unwrap();
        p.binds[0].path = d.join("dangling/Documents");
        let dangling = p.check();
        // A chain of two links that lead nowhere, the second by a relative name with `..`, into the home.
        fs::create_dir_all(d.join("x")).unwrap();
        std::os::unix::fs::symlink("../home/missing2", d.join("x/second")).unwrap();
        std::os::unix::fs::symlink(d.join("x/second/deeper"), d.join("first")).unwrap();
        p.binds[0].path = d.join("first/Documents");
        let chain = p.check();
        std::os::unix::fs::symlink(d.join("nowhere"), d.join("elsewhere")).unwrap();
        p.binds[0].path = d.join("elsewhere/Documents");
        let elsewhere = p.check();
        // A link of the host that leads into the home, and from there a link that leads out again, to a folder that exists: the walk
        // went through the private home of the view.
        fs::create_dir_all(d.join("outside/Documents")).unwrap();
        std::os::unix::fs::symlink(d.join("outside"), home.join("out")).unwrap();
        std::os::unix::fs::symlink(home.join("out"), d.join("in")).unwrap();
        p.binds[0].path = d.join("in/Documents");
        let in_and_out = p.check();
        // `..` after a link goes above its target, not above the link: `up` leads to `x/y`, so `up/back`, whose text is
        // `../../home/missing3`, is read from `x/y` and leads to `<d>/home/missing3`, in the home; by the names alone it would be
        // `<d>/up/../../home/missing3`, outside it.
        fs::create_dir_all(d.join("x/y")).unwrap();
        std::os::unix::fs::symlink(d.join("x/y"), d.join("up")).unwrap();
        std::os::unix::fs::symlink("../../home/missing3", d.join("x/y/back")).unwrap();
        p.binds[0].path = d.join("up/back/Documents");
        let dotdot = p.check();
        // More than 40 links: refused, never taken for a place outside the home.
        for i in 0..41 {
            std::os::unix::fs::symlink(d.join(format!("l{}", i + 1)), d.join(format!("l{i}")))
                .unwrap();
        }
        p.binds[0].path = d.join("l0/Documents");
        let too_many = p.check();
        // A folder that cannot be read: refused, not taken for a missing one.
        fs::create_dir_all(d.join("locked/inner")).unwrap();
        fs::set_permissions(
            d.join("locked"),
            std::os::unix::fs::PermissionsExt::from_mode(0o000),
        )
        .unwrap();
        p.binds[0].path = d.join("locked/inner/Documents");
        let locked = p.check();
        fs::set_permissions(
            d.join("locked"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        // A `..` that goes above `/`; one that stays below it is the kernel's to walk.
        p.binds[0].path = Path::new("/..")
            .join(d.strip_prefix("/").unwrap())
            .join("outside/Documents");
        let dots = p.check();
        p.binds[0].path = d.join("outside/../outside/Documents");
        let dots_below = p.check();
        // A link of the host that leads below a folder that the app writes in its view (`/var/tmp`), to a name that is not there.
        std::os::unix::fs::symlink(
            format!("/var/tmp/panpak-walk-test-{}/x", std::process::id()),
            d.join("tovar"),
        )
        .unwrap();
        p.binds[0].path = d.join("tovar/Documents");
        let to_var_tmp = p.check();
        // A link of the host directly in `/var/tmp`, on the way to a folder outside it: the link is the app's in the view.
        let in_var = PathBuf::from(format!("/var/tmp/panpak-walk-link-{}", std::process::id()));
        let _ = fs::remove_file(&in_var);
        std::os::unix::fs::symlink(d.join("outside"), &in_var).unwrap();
        std::os::unix::fs::symlink(&in_var, d.join("viavar")).unwrap();
        p.binds[0].path = d.join("viavar/Documents");
        let via_var_tmp = p.check();
        fs::remove_file(&in_var).unwrap();
        // A place below the runtime folder with a `..` that goes above `/` (a relative `WAYLAND_DISPLAY` is joined to it as it is), and one
        // whose `..` leaves the runtime folder without going above `/`. The sockets of the plan are left out here: with the runtime folder
        // moved, `/run/user/1000/wayland-0` would be walked on the host, where it may belong to another user.
        p.sockets.clear();
        p.runtime_dir = Some(d.join("rt"));
        p.binds[0].path = d.join("rt/x");
        let below_runtime = p.check();
        p.binds[0].path = d.join("rt/../../var/tmp/x");
        let leaves_runtime = p.check();
        p.binds[0].path = d
            .join("rt")
            .join("../".repeat(d.components().count() + 1))
            .join("x");
        let dots_in_runtime = p.check();
        p.runtime_dir = None;
        // A runtime folder in the home: its tmpfs would be made inside the private home.
        p.binds.clear();
        p.runtime_dir = Some(home.join("rt"));
        let runtime_in_home = p.check();
        // A runtime folder with a `..` above `/`, and one that a link leads below `/var/tmp`.
        p.runtime_dir = Some(
            Path::new("/..")
                .join(d.strip_prefix("/").unwrap())
                .join("rt"),
        );
        let runtime_dots = p.check();
        std::os::unix::fs::symlink(
            format!("/var/tmp/panpak-walk-test-{}/rt", std::process::id()),
            d.join("rtvar"),
        )
        .unwrap();
        p.runtime_dir = Some(d.join("rtvar"));
        let runtime_var_tmp = p.check();
        let _ = fs::remove_dir_all(&d);
        assert!(in_and_out.is_err(), "a walk through the home is refused");
        assert!(dotdot.is_err(), "`..` after a link is read from its target");
        let dots = format!("{:#}", dots.unwrap_err());
        assert!(dots.contains("goes above `/`"), "{dots}");
        assert!(dots_below.is_ok(), "{dots_below:?}");
        let via_var_tmp = format!("{:#}", via_var_tmp.unwrap_err());
        assert!(
            via_var_tmp.contains("below a folder that the app writes"),
            "{via_var_tmp}"
        );
        assert!(below_runtime.is_ok(), "{below_runtime:?}");
        let leaves_runtime = format!("{:#}", leaves_runtime.unwrap_err());
        assert!(
            leaves_runtime.contains("has `..` in a place"),
            "{leaves_runtime}"
        );
        let dots_in_runtime = format!("{:#}", dots_in_runtime.unwrap_err());
        assert!(
            dots_in_runtime.contains("goes above `/`"),
            "{dots_in_runtime}"
        );
        let runtime_dots = format!("{:#}", runtime_dots.unwrap_err());
        assert!(runtime_dots.contains("goes above `/`"), "{runtime_dots}");
        let runtime_var_tmp = runtime_var_tmp.unwrap_err();
        assert_eq!(
            panpak_core::code_of(&runtime_var_tmp, panpak_core::ErrorCode::E2000),
            panpak_core::ErrorCode::E3003,
            "{runtime_var_tmp:#}"
        );
        let to_var_tmp = format!("{:#}", to_var_tmp.unwrap_err());
        assert!(
            to_var_tmp.contains("below a folder that the app writes"),
            "{to_var_tmp}"
        );
        let too_many = format!("{:#}", too_many.unwrap_err());
        assert!(too_many.contains("cannot be followed"), "{too_many}");
        // As root the folder can be read anyway.
        if unsafe { libc::geteuid() } != 0 {
            let locked = format!("{:#}", locked.unwrap_err());
            assert!(locked.contains("cannot be followed"), "{locked}");
        }
        assert!(
            chain.is_err(),
            "a chain of links that lead nowhere, through `..`, into the home is refused"
        );
        let runtime_in_home = runtime_in_home.unwrap_err();
        assert_eq!(
            panpak_core::code_of(&runtime_in_home, panpak_core::ErrorCode::E2000),
            panpak_core::ErrorCode::E3003,
            "{runtime_in_home:#}"
        );
        assert!(refused.is_err());
        assert!(named.is_ok(), "{named:?}");
        assert!(
            dangling.is_err(),
            "a link that leads nowhere on the host but into the home is refused"
        );
        assert!(elsewhere.is_ok(), "{elsewhere:?}");
    }

    #[test]
    fn the_links_of_the_home_lead_to_the_mounts() {
        let mut p = plan();
        p.binds.push(Bind {
            path: "/home/u/.cache/thumbnails".into(),
            rw: false,
        });
        p.sockets.push("/home/u/Documents/sock".into());
        let links = p.home_links();
        let find = |cache: bool, rel: &str| {
            links
                .iter()
                .find(|l| l.in_cache == cache && l.rel == Path::new(rel))
        };
        let l = find(false, ".cache").unwrap();
        assert_eq!((l.target.as_path(), l.env), (Path::new(CACHE_MOUNT), false));
        let l = find(false, ".config/gtk-3.0").unwrap();
        assert_eq!(
            (l.target.as_path(), l.env),
            (Path::new("/panpak/home/.config/gtk-3.0"), true)
        );
        assert!(find(false, ".config/kdeglobals").unwrap().env);
        let l = find(false, "Documents").unwrap();
        assert_eq!(
            (l.target.as_path(), l.env),
            (Path::new("/panpak/home/Documents"), false)
        );
        assert!(find(false, ".local/share/panpak/trees/abc").is_some());
        let l = find(true, "thumbnails").unwrap();
        assert_eq!(l.target, Path::new("/panpak/home/.cache/thumbnails"));
        // Inside another mount, or inside a writable grant: no link of its own.
        assert!(find(false, ".config/gtk-3.0/bookmarks").is_none());
        assert!(find(false, "Documents/sock").is_none());
        // Where the stub and the inner stub find things: the mounts, never the links of the home.
        assert_eq!(
            p.place(Path::new("/home/u/Documents/a.txt")),
            Path::new("/panpak/home/Documents/a.txt")
        );
        assert_eq!(
            p.place(Path::new("/home/u/.cache/x")),
            Path::new("/panpak/cache/x")
        );
        assert_eq!(
            p.place(Path::new("/home/u/.cache/thumbnails/t.png")),
            Path::new("/panpak/home/.cache/thumbnails/t.png")
        );
        assert_eq!(
            p.place(Path::new("/home/u/.config/app.conf")),
            Path::new("/home/u/.config/app.conf")
        );
        assert_eq!(p.place(Path::new("/home/u")), Path::new("/home/u"));
        assert_eq!(p.place(Path::new("/usr/bin/x")), Path::new("/usr/bin/x"));
        // Without a private home (the old shape, an empty home of the view) nothing moves.
        p.private_home = None;
        assert!(p.home_links().is_empty());
        assert_eq!(
            p.place(Path::new("/home/u/Documents")),
            Path::new("/home/u/Documents")
        );
    }

    #[test]
    fn a_full_tmp_is_noticed_and_said_in_plain_words() {
        assert!(!tmp_is_full(65536, 40000), "a tmp that is far from full");
        assert!(!tmp_is_full(65536, 2000), "3 percent free is still room");
        assert!(tmp_is_full(65536, 1000), "under 2 percent free is full");
        assert!(tmp_is_full(65536, 0));
        assert!(!tmp_is_full(0, 0), "no size known: nothing to say");
        // In the language of the session: the name and the size are filled in, the folder the app is told of is named.
        let m = tmp_full_message("Audacity", TMP_SIZE, false);
        assert!(
            m.contains("Audacity")
                && m.contains("256 MiB")
                && m.contains("TMPDIR")
                && !m.contains('{'),
            "{m}"
        );
        assert!(!m.contains("ENOSPC"), "plain words: {m}");
        let m = tmp_full_message("Audacity", 8 * 1024 * 1024 * 1024, true);
        assert!(
            m.contains("8192 MiB") && m.contains("/dev/shm") && !m.contains('{'),
            "{m}"
        );
        // The shared /tmp has no cap of its own: its text is not the one of the cap.
        assert!(!panpak_core::messages::TMP_FULL_SHARED.contains("the most one app"));
    }

    #[test]
    fn a_hidden_folder_is_an_empty_read_only_tmpfs_over_the_system_folders() {
        let mut p = plan();
        assert!(!strings(&p).iter().any(|x| x.contains("enchant")));
        p.hidden = vec!["/usr/lib/x86_64-linux-gnu/enchant-2".into()];
        let a = strings(&p);
        let h = pos(
            &a,
            &[
                "--tmpfs",
                "/usr/lib/x86_64-linux-gnu/enchant-2",
                "--remount-ro",
                "/usr/lib/x86_64-linux-gnu/enchant-2",
            ],
        )
        .unwrap();
        // After every bind of the system folders, or a bind would show the folder again.
        assert!(!p.root.binds.is_empty());
        for (src, dest) in &p.root.binds {
            let b = pos(
                &a,
                &["--ro-bind", &src.to_string_lossy(), &dest.to_string_lossy()],
            )
            .unwrap();
            assert!(b < h, "{a:?}");
        }
    }

    #[test]
    fn var_tmp_is_the_folder_on_disk_and_comes_after_var() {
        let mut p = plan();
        p.var_tmp = Some("/home/u/.cache/panpak/org.example.app/tmp".into());
        let a = strings(&p);
        let var = pos(&a, &["--tmpfs", "/var"]).unwrap();
        let t = pos(
            &a,
            &[
                "--bind",
                "/home/u/.cache/panpak/org.example.app/tmp",
                "/var/tmp",
            ],
        )
        .unwrap();
        assert!(
            var < t,
            "the mount comes after the tmpfs of /var that it is in"
        );
        assert!(pos(
            &strings(&plan()),
            &[
                "--bind",
                "/home/u/.cache/panpak/org.example.app/tmp",
                "/var/tmp"
            ]
        )
        .is_none());
        // Without a prepared folder `/var/tmp` is a tmpfs of the copy (Landlock and `TMPDIR` name it), after the tmpfs of `/var`.
        let a = strings(&plan());
        let t = pos(
            &a,
            &["--size", &TMP_SIZE.to_string(), "--tmpfs", "/var/tmp"],
        )
        .unwrap();
        assert!(pos(&a, &["--tmpfs", "/var"]).unwrap() < t);
    }

    #[test]
    fn arguments_for_a_typical_app() {
        let a = strings(&plan());
        assert_eq!(
            &a[..5],
            [
                "--die-with-parent",
                "--new-session",
                "--unshare-user",
                "--unshare-pid",
                "--unshare-ipc"
            ]
        );
        assert!(
            pos(&a, &["--ro-bind", "/usr", "/usr"]).unwrap()
                < pos(&a, &["--tmpfs", "/tmp"]).unwrap()
        );
        assert!(pos(
            &a,
            &[
                "--dev",
                "/dev",
                "--dev-bind-try",
                "/dev/dri",
                "/dev/dri",
                "--proc",
                "/proc"
            ]
        )
        .is_some());
        assert!(
            pos(
                &a,
                &["--proc", "/proc", "--ro-bind", "/proc/sys", "/proc/sys"]
            )
            .is_some(),
            "/proc/sys is read-only by mount, right after /proc is mounted"
        );
        assert!(
            pos(&a, &["--dev-bind", "/dev", "/dev"]).is_none(),
            "the host /dev is never mounted whole"
        );
        assert!(
            a.iter().all(|x| !x.starts_with("/dev/video")),
            "no camera without the category"
        );
        // With the category: each capture node that was asked, by its name, after the view's own /dev.
        let mut p = plan();
        p.cameras = vec!["/dev/video0".into(), "/dev/video2".into()];
        let c = strings(&p);
        let dev = pos(&c, &["--dev", "/dev"]).unwrap();
        for n in ["/dev/video0", "/dev/video2"] {
            let at = pos(&c, &["--dev-bind-try", n, n]).unwrap_or_else(|| panic!("{n}: {c:?}"));
            assert!(at > dev, "{n} after /dev is made");
        }
        assert!(pos(&c, &["--dev-bind-try", "/dev/video1", "/dev/video1"]).is_none());
        assert!(pos(&c, &["--dev-bind", "/dev", "/dev"]).is_none());
        assert!(pos(&c, &["--dev-bind-try", "/dev", "/dev"]).is_none());
        // The host root is never mounted whole, and /var is a new tmpfs with the two links.
        assert!(
            pos(&a, &["--ro-bind", "/", "/"]).is_none() && pos(&a, &["--bind", "/", "/"]).is_none()
        );
        let var = pos(
            &a,
            &[
                "--tmpfs",
                "/var",
                "--symlink",
                "../run",
                "/var/run",
                "--symlink",
                "../run/lock",
                "/var/lock",
            ],
        )
        .unwrap();
        assert!(var < pos(&a, &["--tmpfs", "/run"]).unwrap());
        assert_eq!(
            &a[a.len() - 8..a.len() - 4],
            ["--remount-ro", "/var", "--remount-ro", "/"]
        );
        // /run is replaced first, then the runtime folder and the allowed sockets are put back.
        let run = pos(&a, &["--tmpfs", "/run"]).unwrap();
        assert!(
            run < pos(
                &a,
                &["--ro-bind", "/run/systemd/resolve", "/run/systemd/resolve"]
            )
            .unwrap()
        );
        let rt = pos(&a, &["--perms", "0700", "--tmpfs", "/run/user/1000"]).unwrap();
        assert!(run < rt);
        assert!(
            rt < pos(
                &a,
                &[
                    "--bind",
                    "/run/user/1000/wayland-0",
                    "/run/user/1000/wayland-0"
                ]
            )
            .unwrap()
        );
        assert!(pos(
            &a,
            &[
                "--bind",
                "/run/systemd/journal/socket",
                "/run/systemd/journal/socket"
            ]
        )
        .is_some());
        // The private home of the app is mounted at the path of the real home, after /tmp and /run, and the cache is its
        // `.cache`. The home is not emptied and not sealed: the app writes there.
        let home = pos(
            &a,
            &[
                "--bind",
                "/home/u/.local/share/panpak/userdata/org.example.app",
                "/home/u",
            ],
        )
        .unwrap();
        assert!(pos(&a, &["--tmpfs", "/run"]).unwrap() < home);
        assert!(
            pos(&a, &["--tmpfs", "/home/u"]).is_none()
                && pos(&a, &["--remount-ro", "/home/u"]).is_none()
        );
        let cache = pos(
            &a,
            &[
                "--bind",
                "/home/u/.cache/panpak/org.example.app",
                CACHE_MOUNT,
            ],
        )
        .unwrap();
        assert!(home < cache);
        // The environment of the user: each folder read-only, below the folder of the mounts of the home at its own path there, then the
        // private files hidden, with whatever bubblewrap there is (no overlay option is ever used).
        let gtk = pos(
            &a,
            &[
                "--ro-bind",
                "/home/u/.config/gtk-3.0",
                "/panpak/home/.config/gtk-3.0",
            ],
        )
        .unwrap();
        let icons = pos(
            &a,
            &[
                "--ro-bind",
                "/home/u/.local/share/icons/Adwaita",
                "/panpak/home/.local/share/icons/Adwaita",
            ],
        )
        .unwrap();
        assert!(cache < gtk && gtk < icons);
        let hidden = pos(
            &a,
            &[
                "--ro-bind",
                "/dev/null",
                "/panpak/home/.config/gtk-3.0/bookmarks",
            ],
        )
        .unwrap();
        assert!(gtk < hidden);
        assert!(
            pos(
                &a,
                &[
                    "--ro-bind",
                    "/home/u/.config/kdeglobals",
                    "/panpak/home/.config/kdeglobals"
                ]
            )
            .unwrap()
                > cache
        );
        assert!(
            !a.iter().any(|s| s.contains("overlay")),
            "no overlay option reaches a bubblewrap that does not know it"
        );
        // The tree comes back read-only and a granted folder writable, both after the private home.
        let tree = pos(
            &a,
            &[
                "--ro-bind",
                "/home/u/.local/share/panpak/trees/abc",
                "/panpak/home/.local/share/panpak/trees/abc",
            ],
        )
        .unwrap();
        let docs = pos(
            &a,
            &["--bind", "/home/u/Documents", "/panpak/home/Documents"],
        )
        .unwrap();
        assert!(home < tree && home < docs);
        assert_eq!(
            &a[a.len() - 4..],
            [
                "--",
                "/panpak/home/.local/share/panpak/runtimes/1/panpak-stub",
                "--panpak-inner",
                "7"
            ]
        );
        // Nothing of the session is in the plan.
        assert!(!a.iter().any(|s| s.ends_with("/bus")
            || s.contains("gnupg")
            || s.contains("systemd/private")
            || s.contains("pulse")
            || s.contains("pipewire")));
    }

    /// Whether the tests that run a real view can run (no bubblewrap, no user namespaces or no python3: they are skipped, and fail in the CI).
    fn view_usable_or_skip() -> bool {
        panpak_core::view_status().usable() && Path::new("/usr/bin/python3").exists()
            || crate::skip::here("bubblewrap or python3 is not usable here")
    }

    /// A fake host root with the folders of a typical system, a Silverblue-like `/home` link and
    /// folders that the view must leave out.
    fn fake_host(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("panpak-root-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in [
            "usr/bin",
            "etc",
            "sys",
            "var/lib/lxd",
            "opt/x",
            "srv",
            "mnt",
            "media",
            "root",
            "boot",
            "snap",
            "nix/store",
            "nix/var/nix/daemon-socket",
            "home",
        ] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        std::fs::remove_dir(d.join("home")).unwrap();
        for (target, name) in [
            ("usr/bin", "bin"),
            ("usr/lib", "lib"),
            ("usr/lib64", "lib64"),
            ("var/home", "home"),
            ("var/opt", "opt2"),
            ("run/media", "media2"),
            ("srv", "t"),
        ] {
            std::os::unix::fs::symlink(target, d.join(name)).unwrap();
        }
        d
    }

    #[test]
    fn the_layout_has_the_system_folders_and_the_top_links_only() {
        let host = fake_host("layout");
        let l = root_layout(&host);
        let dests: Vec<&str> = l.binds.iter().map(|(_, d)| d.to_str().unwrap()).collect();
        assert_eq!(dests, ["/usr", "/etc", "/sys", "/nix/store"]);
        assert!(l
            .binds
            .iter()
            .all(|(s, d)| *s == host.join(d.strip_prefix("/").unwrap())));
        let links: Vec<(&str, &str)> = l
            .links
            .iter()
            .map(|(t, d)| (t.to_str().unwrap(), d.to_str().unwrap()))
            .collect();
        assert_eq!(
            links,
            [
                ("usr/bin", "/bin"),
                ("var/home", "/home"),
                ("usr/lib", "/lib"),
                ("usr/lib64", "/lib64"),
                ("run/media", "/media2"),
                ("var/opt", "/opt2")
            ]
        );
        // The hidden names are not mounted whatever they are on the host.
        let mut p = plan();
        p.root = l;
        let a = strings(&p);
        for hidden in [
            "/opt", "/srv", "/mnt", "/media", "/root", "/boot", "/snap", "/nix", "/gnu",
        ] {
            assert!(!a.iter().any(|s| s == hidden), "{hidden} is in the view");
        }
        assert!(!a
            .iter()
            .any(|s| s.contains("daemon-socket") || s.contains("lxd")));
        let _ = std::fs::remove_dir_all(&host);
    }

    #[test]
    fn the_tree_is_at_t_in_every_view_and_a_host_link_of_that_name_is_not_copied() {
        let a = strings(&plan());
        let t = pos(
            &a,
            &[
                "--symlink",
                "/panpak/home/.local/share/panpak/trees/abc",
                "/t",
            ],
        )
        .expect("the link to the tree");
        assert_eq!(a.iter().filter(|s| *s == "/t").count(), 1, "one /t only");
        // After the root binds (in the new tmpfs root), before the root is made read-only.
        assert!(
            pos(&a, &["--ro-bind", "/usr", "/usr"]).unwrap() < t
                && t < pos(&a, &["--remount-ro", "/"]).unwrap()
        );
        let mut p = plan();
        p.tree_link = None;
        assert!(!strings(&p).iter().any(|s| s == "/t"));
        // A host with its own `/t` link: the view keeps the one to the tree only.
        let host = fake_host("tlink");
        let l = root_layout(&host);
        assert!(
            !l.links.iter().any(|(_, d)| d == Path::new("/t")),
            "{:?}",
            l.links
        );
        let _ = std::fs::remove_dir_all(&host);
    }

    #[test]
    fn a_path_is_in_the_system_view_only_below_the_system_folders() {
        for p in [
            "/usr/lib/x",
            "/etc/passwd",
            "/sys/class",
            "/dev/null",
            "/tmp/a",
            "/nix/store/abc",
        ] {
            assert!(in_system_view(Path::new(p)), "{p}");
        }
        for p in [
            "/var/lib/x",
            "/opt/app",
            "/srv/data",
            "/mnt/disk",
            "/media/u/usb",
            "/nix/var/nix/daemon-socket",
            "/home/u",
            "/usrx",
        ] {
            assert!(!in_system_view(Path::new(p)), "{p}");
        }
    }

    /// Every socket file in a view, one per line, found only where the host can be: the scan reads the mounts of the view and looks (`find -xdev -type s`,
    /// which reads the type of each entry from the folder and does not `stat` it) at each mount that comes from the host, that is, whose device number is one of
    /// the host's. The mounts that bubblewrap makes new (the tmpfs of the root, `/tmp`, `/run`, `/var`, `/dev`) have numbers of their own, and `proc`, `sysfs`,
    /// `devpts` and the like hold no file a host service listens on. The script gets the device numbers of the host as its first argument and, after that,
    /// the folders to look in (default: all). Python 3 and `find` from the host's /usr.
    const SCAN: &str = "import subprocess, sys\n\
        host = set(sys.argv[1].split(','))\n\
        once = set(sys.argv[2].split(','))\n\
        roots = sys.argv[3:]\n\
        skip = {'proc', 'sysfs', 'devpts', 'mqueue', 'cgroup', 'cgroup2', 'securityfs', 'debugfs', 'tracefs', 'configfs', 'fusectl', 'pstore', 'bpf', 'autofs', 'binfmt_misc', 'hugetlbfs'}\n\
        points = []\n\
        for line in open('/proc/self/mountinfo'):\n\
        \tleft, right = line.rstrip('\\n').split(' - ', 1)\n\
        \tf = left.split(' ')\n\
        \tdev, mp, fstype = f[2], f[4].replace('\\\\040', ' '), right.split(' ')[0]\n\
        \tinside = not roots or any(mp == r or mp.startswith(r.rstrip('/') + '/') for r in roots)\n\
        \tif dev in host and fstype not in skip and inside and mp not in once: points.append(mp)\n\
        for mp in points:\n\
        \tout = subprocess.run(['/usr/bin/find', mp, '-xdev', '-type', 's'], capture_output=True, text=True).stdout\n\
        \tprint(out, end='')\n";

    /// The mounts that the scan in the view leaves out: `/usr` is bound read-only from the host's own folder and is by far the largest tree (765,000 entries on a CI
    /// runner, 131 s to read cold, measured). It holds what packages install, and a package cannot carry a socket (a deb or an rpm has no such file type), so the
    /// sockets of the services of the host are not there. It is looked at from the host, once for the whole run, to a depth of 3 (`/usr/lib/<x>/<y>`), which costs
    /// a few milliseconds.
    const SCANNED_ON_THE_HOST: &[&str] = &["/usr"];

    /// The sockets in the first levels of the folders of `SCANNED_ON_THE_HOST` of the host, found once for the whole test run.
    fn host_sockets() -> &'static Vec<String> {
        static FOUND: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        FOUND.get_or_init(|| {
            let mut v = Vec::new();
            for d in SCANNED_ON_THE_HOST {
                let out = Command::new("/usr/bin/find")
                    .args([d, "-xdev", "-maxdepth", "3", "-type", "s"])
                    .output()
                    .unwrap();
                v.extend(
                    String::from_utf8(out.stdout)
                        .unwrap()
                        .lines()
                        .map(str::to_string),
                );
            }
            v
        })
    }

    /// The device numbers (`major:minor`) of the mounts of this process, which is the host for the view that a test makes.
    fn host_devices() -> String {
        let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        let mut devs: Vec<&str> = text.lines().filter_map(|l| l.split(' ').nth(2)).collect();
        devs.sort();
        devs.dedup();
        devs.join(",")
    }

    fn sockets_in(bwrap_args: Vec<OsString>, roots: &[&str]) -> Vec<String> {
        let out = panpak_core::bwrap_command()
            .unwrap()
            .args(bwrap_args)
            .args([
                "--",
                "/usr/bin/python3",
                "-I",
                "-c",
                SCAN,
                &host_devices(),
                &SCANNED_ON_THE_HOST.join(","),
            ])
            .args(roots)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut v: Vec<String> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        // The folders looked at on the host are the ones the view binds from there; a scan of the whole view adds what was found in them.
        if roots.is_empty() {
            v.extend(host_sockets().iter().cloned());
        }
        v.sort();
        v.dedup();
        v
    }

    /// The counter-proof of the scan: a folder of the host with a socket in it, bound into the view, is found. Without this the empty result
    /// of the test below would mean nothing (a scan that looks nowhere finds nothing).
    #[test]
    fn the_scan_finds_a_socket_in_a_folder_of_the_host_that_is_bound_into_the_view() {
        if !view_usable_or_skip() {
            return;
        }
        let host = fake_host("scan-bind");
        for d in ["usr", "etc", "sys"] {
            let _ = std::fs::remove_dir_all(host.join(d));
            std::os::unix::fs::symlink(Path::new("/").join(d), host.join(d)).unwrap();
        }
        let shared = host.join("shared-by-mistake");
        std::fs::create_dir_all(&shared).unwrap();
        let _l = std::os::unix::net::UnixListener::bind(shared.join("daemon.sock")).unwrap();
        let mut p = plan();
        p.root = root_layout(&host);
        p.home = None;
        p.runtime_dir = None;
        p.sockets = vec![];
        p.ro_run_dirs = vec![];
        p.binds = vec![Bind {
            path: shared.clone(),
            rw: false,
        }];
        let after = sockets_in(view_args(&p), &[]);
        assert!(
            after.iter().any(|s| s.ends_with("daemon.sock")),
            "the scan does not see a socket in a folder of the host: {after:?}"
        );
        // The same view without that bind shows nothing, and a socket in a new tmpfs of the view is not looked for either.
        p.binds = vec![];
        assert!(sockets_in(view_args(&p), &[]).is_empty());
        let _ = std::fs::remove_dir_all(&host);
    }

    /// The scan of the whole visible tree finds the sockets that the old view (the host root,
    /// read-only) showed, and finds none of them in the new view. The host is a fake root with
    /// sockets in the places of real services (LXD, a daemon in /opt, a service in /srv, Nix).
    #[test]
    fn no_socket_of_the_host_is_reachable_in_the_view() {
        if !view_usable_or_skip() {
            return;
        }
        let host = fake_host("scan");
        // The system folders of the fake host are the real ones.
        for d in ["usr", "etc", "sys"] {
            let _ = std::fs::remove_dir_all(host.join(d));
            std::os::unix::fs::symlink(Path::new("/").join(d), host.join(d)).unwrap();
        }
        let planted: Vec<PathBuf> = [
            "var/lib/lxd/unix.socket",
            "opt/x/daemon.sock",
            "srv/service.sock",
            "mnt/disk.sock",
            "media/usb.sock",
            "nix/var/nix/daemon-socket/socket",
            "root/agent.sock",
            "boot/b.sock",
            "snap/s.sock",
        ]
        .iter()
        .map(|r| host.join(r))
        .collect();
        let _listeners: Vec<std::os::unix::net::UnixListener> = planted
            .iter()
            .map(|p| {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::os::unix::net::UnixListener::bind(p).unwrap()
            })
            .collect();
        // Control: the old shape (the real root, read-only) with those folders of the fake host on top. A folder
        // that is a link on this system (/opt on Bluefin) cannot be covered, so it is left out.
        let mut old: Vec<OsString> = [
            "--unshare-user",
            "--ro-bind",
            "/",
            "/",
            "--dev-bind",
            "/dev",
            "/dev",
            "--proc",
            "/proc",
        ]
        .map(os)
        .into();
        let on_top: Vec<&str> = ["var", "opt", "srv", "mnt", "media", "root", "boot", "snap"]
            .into_iter()
            .filter(|d| {
                Path::new("/")
                    .join(d)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir())
            })
            .collect();
        for d in &on_top {
            old.extend([
                os("--ro-bind"),
                host.join(d).into(),
                Path::new("/").join(d).into(),
            ]);
        }
        let before = sockets_in(
            old,
            &on_top
                .iter()
                .map(|d| format!("/{d}"))
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        for p in planted
            .iter()
            .filter(|p| on_top.iter().any(|d| p.starts_with(host.join(d))))
        {
            let want = p.strip_prefix(&host).unwrap();
            assert!(
                before
                    .iter()
                    .any(|s| Path::new(s) == Path::new("/").join(want)),
                "the scan does not find {} in the old view: {before:?}",
                want.display()
            );
        }
        // The new view, built from the fake host. Landlock is not applied here: the scan lists folders.
        let mut p = plan();
        p.root = root_layout(&host);
        p.home = None;
        p.runtime_dir = None;
        p.sockets = vec![];
        p.ro_run_dirs = vec![];
        p.binds = vec![];
        let after = sockets_in(view_args(&p), &[]);
        assert!(
            after.is_empty(),
            "sockets reachable in the new view: {after:?}"
        );
        let _ = std::fs::remove_dir_all(&host);
    }

    /// The layered home in a real view: the app writes in its home and its cache; the environment of the user is there at the
    /// real paths, read-only, a change the user makes while the app runs is seen at once, the private files are empty, and
    /// nothing reaches the folders of the host.
    #[test]
    fn the_layered_home_in_a_real_view() {
        if !view_usable_or_skip() {
            return;
        }
        let base = std::env::temp_dir().join(format!("panpak-layered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (data, cache, env) = (base.join("data"), base.join("cache"), base.join("env"));
        for d in [
            data.clone(),
            cache.clone(),
            env.join("gtk-3.0"),
            env.join("icons/hicolor"),
            env.join("icons/Adwaita"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(env.join("gtk-3.0/settings.ini"), "[Settings]\n").unwrap();
        std::fs::write(env.join("gtk-3.0/bookmarks"), "file:///private\n").unwrap();
        std::fs::write(env.join("kdeglobals"), "old\n").unwrap();
        std::fs::write(env.join("icons/hicolor/menu"), "menu").unwrap();
        std::fs::write(env.join("icons/Adwaita/theme"), "adwaita").unwrap();
        let mut p = plan();
        p.root = root_layout(Path::new("/"));
        p.runtime_dir = None;
        p.sockets = vec![];
        p.ro_run_dirs = vec![];
        p.binds = vec![];
        p.home = Some("/home/lh".into());
        p.private_home = Some(PrivateHome {
            data: data.clone(),
            cache: cache.clone(),
        });
        p.layers = Layers {
            dirs: vec![
                Mount::ro(env.join("gtk-3.0"), "/home/lh/.config/gtk-3.0".into()),
                Mount::ro(
                    env.join("icons/Adwaita"),
                    "/home/lh/.local/share/icons/Adwaita".into(),
                ),
            ],
            files: vec![Mount::ro(
                env.join("kdeglobals"),
                "/home/lh/.config/kdeglobals".into(),
            )],
            hidden: vec!["/home/lh/.config/gtk-3.0/bookmarks".into()],
        };
        // A file mounted at a place of Panpak in the home, as the stub is when the store is in the home.
        p.mounts = vec![Mount::ro(
            env.join("kdeglobals"),
            "/home/lh/.local/share/panpak/runtimes/1/panpak-stub".into(),
        )];
        // THREAT-MODEL.md, "Mount points of the view": a link left at that place, leading to a folder of the test inside the private home, is never
        // followed. An older view made its mount point through the link (an empty file in that folder), or failed to start with a bubblewrap that
        // refuses a link there.
        let plant = data.join("plant");
        std::fs::create_dir_all(&plant).unwrap();
        std::fs::create_dir_all(data.join(".local/share/panpak/runtimes/1")).unwrap();
        std::os::unix::fs::symlink(
            "../../../../../plant/stub",
            data.join(".local/share/panpak/runtimes/1/panpak-stub"),
        )
        .unwrap();
        for l in p.home_links() {
            let base = if l.in_cache { &cache } else { &data };
            crate::homelinks::make(base, &l).unwrap();
        }
        // The last check waits for the user to change a theme setting on the host: the running app must see it.
        let script = "set -e\n\
            cd /home/lh\n\
            echo conf > .config/app.conf; echo c > .cache/c; mkdir newdir; echo n > newdir/f\n\
            test \"$(cat .config/gtk-3.0/settings.ini)\" = '[Settings]'\n\
            if ( echo x >> .config/gtk-3.0/settings.ini ) 2>/dev/null; then exit 3; fi\n\
            if ( echo x > .config/gtk-3.0/extra.ini ) 2>/dev/null; then exit 3; fi\n\
            test ! -s .config/gtk-3.0/bookmarks\n\
            test \"$(cat .local/share/icons/Adwaita/theme)\" = adwaita\n\
            test ! -e .local/share/icons/hicolor\n\
            test \"$(ls .local/share/icons)\" = Adwaita\n\
            test \"$(cat .local/share/panpak/runtimes/1/panpak-stub)\" = old\n\
            echo ready\n\
            for i in $(seq 100); do if grep -q 'gtk-theme-name=Dark' .config/gtk-3.0/settings.ini && test -f .config/gtk-3.0/new.ini; then test \"$(cat .config/kdeglobals)\" = old; echo seen; exit 0; fi; sleep 0.1; done\n\
            exit 4\n";
        let mut child = panpak_core::bwrap_command()
            .unwrap()
            .args(view_args(&p))
            .args(["--", "/usr/bin/sh", "-c", script])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Wait for "ready", then change the theme on the host: edit the file, and make a new one (an editor that replaces a file).
        let mut out = child.stdout.take().unwrap();
        let mut seen = String::new();
        let mut buf = [0u8; 64];
        while !seen.contains("ready") {
            let n = std::io::Read::read(&mut out, &mut buf).unwrap();
            assert!(n > 0, "the app ended before it was ready: {seen}");
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        std::fs::write(
            env.join("gtk-3.0/settings.ini.new"),
            "[Settings]\ngtk-theme-name=Dark\n",
        )
        .unwrap();
        std::fs::rename(
            env.join("gtk-3.0/settings.ini.new"),
            env.join("gtk-3.0/settings.ini"),
        )
        .unwrap();
        std::fs::write(env.join("gtk-3.0/new.ini"), "x").unwrap();
        // A single file that is replaced by a rename stays the old one in the view (the documented limit): the check is in the script.
        std::fs::write(env.join("kdeglobals.new"), "new\n").unwrap();
        std::fs::rename(env.join("kdeglobals.new"), env.join("kdeglobals")).unwrap();
        let status = child.wait().unwrap();
        let mut err = String::new();
        std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut err).unwrap();
        assert!(status.success(), "{seen}\n{err}");
        // The app's own files are in the private folders of the host.
        assert_eq!(
            std::fs::read_to_string(data.join(".config/app.conf")).unwrap(),
            "conf\n"
        );
        assert_eq!(
            std::fs::read_to_string(data.join("newdir/f")).unwrap(),
            "n\n"
        );
        assert_eq!(std::fs::read_to_string(cache.join("c")).unwrap(), "c\n");
        // The folders of the user are as the user left them, and nothing of them was copied into the private home.
        assert_eq!(
            std::fs::read_to_string(env.join("gtk-3.0/bookmarks")).unwrap(),
            "file:///private\n"
        );
        assert_eq!(
            std::fs::read_to_string(env.join("icons/hicolor/menu")).unwrap(),
            "menu"
        );
        // In the private home the mounts are links to the folder of the mounts, and nothing was made through the link that was left there.
        assert_eq!(
            std::fs::read_link(data.join(".config/gtk-3.0")).unwrap(),
            Path::new("/panpak/home/.config/gtk-3.0")
        );
        assert_eq!(
            std::fs::read_link(data.join(".local/share/panpak/runtimes/1/panpak-stub")).unwrap(),
            Path::new("/panpak/home/.local/share/panpak/runtimes/1/panpak-stub")
        );
        assert_eq!(
            std::fs::read_dir(&plant).unwrap().count(),
            0,
            "bubblewrap made a mount point through a link of the private home"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn no_network_gives_the_view_a_network_namespace_of_its_own() {
        let mut p = plan();
        p.no_network = true;
        let a = strings(&p);
        assert!(a.contains(&"--unshare-net".to_string()));
        p.no_network = false;
        assert!(!strings(&p).contains(&"--unshare-net".to_string()));
    }

    #[test]
    fn x11_keeps_the_ipc_namespace_and_adds_the_socket() {
        let mut p = plan();
        p.x11_access = true;
        p.x11 = vec!["/tmp/.X11-unix/X0".into()];
        let a = strings(&p);
        assert!(!a.contains(&"--unshare-ipc".to_string()));
        let tmp = pos(&a, &["--tmpfs", "/tmp"]).unwrap();
        assert!(tmp < pos(&a, &["--bind", "/tmp/.X11-unix/X0", "/tmp/.X11-unix/X0"]).unwrap());
    }

    #[test]
    fn tmp_is_a_tmpfs_with_a_size_cap_and_shm_is_shared() {
        let mut p = plan();
        p.tmp_size = 100 * 1024 * 1024;
        p.shared_shm = Some("/run/user/1000/panpak/org.example.app/shm".into());
        let a = strings(&p);
        let dev = pos(&a, &["--dev", "/dev"]).unwrap();
        let tmp = pos(&a, &["--size", "104857600", "--tmpfs", "/tmp"]).unwrap();
        let shm = pos(
            &a,
            &[
                "--bind",
                "/run/user/1000/panpak/org.example.app/shm",
                "/dev/shm",
            ],
        )
        .unwrap();
        assert!(
            dev < tmp && dev < shm,
            "the mounts come after the device tree they cover"
        );
        // Without a shared folder no folder of the host is /tmp: the copy keeps a tmpfs of its own.
        assert!(!a.windows(3).any(|w| w[0] == "--bind" && w[2] == "/tmp"));
    }

    #[test]
    fn tmp_is_the_shared_folder_of_the_app_when_there_is_one() {
        let mut p = plan();
        p.x11 = vec!["/tmp/.X11-unix/X0".into()];
        p.shared_tmp = Some("/dev/shm/panpak-1000-tmp/org.example.app".into());
        let a = strings(&p);
        let dev = pos(&a, &["--dev", "/dev"]).unwrap();
        let tmp = pos(
            &a,
            &["--bind", "/dev/shm/panpak-1000-tmp/org.example.app", "/tmp"],
        )
        .unwrap();
        assert!(
            !a.windows(2).any(|w| w[0] == "--tmpfs" && w[1] == "/tmp"),
            "no tmpfs over the shared folder"
        );
        assert!(dev < tmp, "after the device tree");
        // No mount point in the shared folder: the socket of X11 goes in a tmpfs of this copy, mounted right after it.
        let x11_dir = pos(&a, &["--size", "65536", "--tmpfs", "/tmp/.X11-unix"]).unwrap();
        assert_eq!(
            x11_dir,
            tmp + 3,
            "the tmpfs of the X11 sockets comes right after /tmp"
        );
        assert!(
            x11_dir < pos(&a, &["--bind", "/tmp/.X11-unix/X0", "/tmp/.X11-unix/X0"]).unwrap(),
            "the socket of X11 is mounted in it, not under it"
        );
        // Also without X11: the name stays a mount point in the view, for the copies that have it.
        p.x11.clear();
        assert!(pos(&strings(&p), &["--tmpfs", "/tmp/.X11-unix"]).is_some());
    }

    #[test]
    fn only_the_x11_sockets_may_be_put_below_a_shared_tmp() {
        let base = || {
            let mut p = plan();
            p.x11 = vec!["/tmp/.X11-unix/X0".into(), "/tmp/.X11-unix/X12".into()];
            p
        };
        assert!(!makes_points_in_tmp(&plan()));
        assert!(
            !makes_points_in_tmp(&base()),
            "the X11 sockets go in their own tmpfs"
        );
        for bad in ["/tmp/.X11-unix/../x", "/tmp/other/X0", "/run/X0"] {
            let mut q = base();
            q.x11 = vec![bad.into()];
            assert!(makes_points_in_tmp(&q), "{bad}");
        }
        let mut q = base();
        q.sockets = vec!["/tmp/.ICE-unix/12".into()];
        assert!(makes_points_in_tmp(&q), "a socket of sockets_allow in /tmp");
        let mut q = base();
        q.sockets = vec!["/run/user/1000/../../tmp/s".into()];
        assert!(
            makes_points_in_tmp(&q),
            "a path with .. counts as below /tmp"
        );
        let mut q = base();
        q.binds = vec![Bind {
            path: "/tmp/work".into(),
            rw: true,
        }];
        assert!(makes_points_in_tmp(&q), "a granted folder in /tmp");
        let mut q = base();
        q.symlinks = vec![("/x".into(), "/tmp/l".into())];
        assert!(makes_points_in_tmp(&q), "a link made in /tmp");
        let mut q = base();
        q.home = Some("/tmp/home".into());
        assert!(makes_points_in_tmp(&q), "a home in /tmp");
        let mut q = base();
        q.runtime_dir = Some("/tmp/run".into());
        assert!(makes_points_in_tmp(&q), "a runtime folder in /tmp");
    }

    #[test]
    fn a_place_that_the_host_reaches_through_a_link_into_tmp_keeps_tmp_private() {
        // A socket rule outside /tmp by its names, below a link of the host that leads into /tmp: bubblewrap would make its mount point in
        // the shared /tmp. A link that leads elsewhere does not count.
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target")
            .join(format!("view-tmp-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("elsewhere")).unwrap();
        let d = fs::canonicalize(&d).unwrap();
        assert!(
            !d.starts_with("/tmp"),
            "the test needs a folder outside /tmp"
        );
        std::os::unix::fs::symlink(
            format!("/tmp/panpak-view-tmp-link-{}", std::process::id()),
            d.join("to-tmp"),
        )
        .unwrap();
        std::os::unix::fs::symlink(d.join("elsewhere"), d.join("to-elsewhere")).unwrap();
        let mut q = plan();
        q.sockets = vec![d.join("to-elsewhere/s")];
        assert!(!makes_points_in_tmp(&q), "a link that leads outside /tmp");
        q.sockets = vec![d.join("to-tmp/s")];
        assert!(makes_points_in_tmp(&q), "a link that leads into /tmp");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn mounts_come_after_the_runtime_folder_and_before_the_root_is_sealed() {
        let mut p = plan();
        p.mounts = vec![
            Mount::ro(
                "/h/open.5.sock".into(),
                "/run/user/1000/panpak/open.sock".into(),
            ),
            Mount::ro("/h/panpak-stub".into(), "/usr/bin/xdg-open".into()),
        ];
        let a = strings(&p);
        let rt = pos(&a, &["--tmpfs", "/run/user/1000"]).unwrap();
        let sock = pos(
            &a,
            &[
                "--ro-bind",
                "/h/open.5.sock",
                "/run/user/1000/panpak/open.sock",
            ],
        )
        .unwrap();
        let exe = pos(&a, &["--ro-bind", "/h/panpak-stub", "/usr/bin/xdg-open"]).unwrap();
        assert!(rt < sock && sock < exe);
        assert!(exe < pos(&a, &["--remount-ro", "/var"]).unwrap());
        assert!(pos(&a, &["--ro-bind", "/usr", "/usr"]).unwrap() < exe);
    }

    #[test]
    fn x11_socket_comes_from_display() {
        assert_eq!(x11_socket(None), None);
        assert_eq!(x11_socket(Some("host:0")), None);
        assert_eq!(x11_socket(Some(":")), None);
        assert_eq!(x11_socket(Some(":999999")), None);
    }

    #[test]
    fn the_systemd_run_of_a_converted_app_is_a_sealed_file_mounted_read_only_and_runs_the_command_in_place(
    ) {
        // A built package never gets it, whatever the host has.
        assert_eq!(systemd_run_for(false).unwrap(), None);
        // bwrap: the file is read from the descriptor and mounted read-only on /usr/bin/systemd-run, outside every tree that the app writes.
        let mut p = plan();
        assert!(!view_args(&p).iter().any(|a| a == "--ro-bind-data"));
        p.systemd_run = Some(9);
        let a: Vec<String> = view_args(&p)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let i = a.iter().position(|x| x == "--ro-bind-data").unwrap();
        assert_eq!(
            &a[i - 2..i + 3],
            ["--perms", "0755", "--ro-bind-data", "9", SYSTEMD_RUN_PATH]
        );
        // The memfd holds the script and is sealed against any change.
        let fd = systemd_run_memfd().unwrap();
        // SAFETY: the descriptor was just made and is owned here.
        let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut text = String::new();
        std::io::Read::read_to_string(&mut f, &mut text).unwrap();
        assert_eq!(text, SYSTEMD_RUN);
        assert!(std::io::Write::write_all(&mut f, b"x").is_err());
        // SAFETY: fcntl on a descriptor owned here.
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        assert_eq!(seals & libc::F_SEAL_SEAL, libc::F_SEAL_SEAL);
        // The script: the options of systemd-run are dropped, --setenv/-E are exported, --working-directory is the folder of the command.
        let dir = std::env::temp_dir().join(format!("panpak-systemd-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("w")).unwrap();
        let script = dir.join("systemd-run");
        std::fs::write(&script, SYSTEMD_RUN).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("/bin/sh")
                .arg(&script)
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        };
        // KeePassXC 2.8: `systemd-run --user --scope --quiet --unit=... -- program args`.
        let (code, out, _) = run(&[
            "--user",
            "--scope",
            "--quiet",
            "--unit=app-x.scope",
            "-p",
            "MemoryMax=1G",
            "--",
            "/bin/sh",
            "-c",
            "echo \"$0 $1|$PWD|${A-unset}|${B-unset}\"",
            "one",
            "two",
        ]);
        assert_eq!(code, Some(0));
        assert_eq!(out.trim(), format!("one two|{}|unset|unset", dir.display()));
        let w = dir.join("w");
        let wd = format!("--working-directory={}", w.display());
        let (code, out, _) = run(&[
            "--user",
            "-E",
            "A=1",
            "--setenv=B=2 3",
            &wd,
            "/bin/sh",
            "-c",
            "echo \"$PWD|$A|$B\"",
        ]);
        assert_eq!(code, Some(0));
        assert_eq!(out.trim(), format!("{}|1|2 3", w.display()));
        // Without a command: an error, nothing runs.
        let (code, _, err) = run(&["--user", "--scope"]);
        assert_eq!(code, Some(1));
        assert!(err.contains("no command"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_job_survives_the_trip_and_only_a_sealed_memfd_is_read() {
        let man: panpak_core::Manifest = toml::from_str(
            "[app]\nid=\"org.example.app\"\nname=\"App\"\nversion=\"1\"\nentry=\"bin/app\"\n[permissions]\nx11=true\naudio=true\n[update]\nkey=\"ed25519:00\"\n",
        )
        .unwrap();
        let mut cmd = Command::new("/t/bin/app");
        cmd.args(["--a", "b c"])
            .env("TMPDIR", "/tmp")
            .env_remove("SSH_AUTH_SOCK");
        let parts = Job::command_of(&cmd).unwrap();
        let job = Job {
            version: JOB_VERSION,
            tree: "/t".into(),
            manifest: man,
            rw: vec!["/a".into()],
            ro: vec!["/b".into()],
            sockets: vec!["/s".into()],
            allow_unfiltered: true,
            home_list: None,
            cameras: Vec::new(),
            x11_path: None,
            exec: vec![],
            sound_dir: None,
            own_else: None,
            stay: false,
            open: Some(JobOpen {
                path: "/f".into(),
                write: true,
                rename: false,
            }),
            program: parts.program,
            args: parts.args,
            env_set: parts.env_set,
            env_remove: parts.env_remove,
            dbus_wait: None,
        };
        let fd = job_memfd(&job).unwrap();
        // Inherited by a child, so it must not be close-on-exec.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_GETFD) } & libc::FD_CLOEXEC,
            0
        );
        let back = read_job(fd).unwrap();
        assert_eq!(back.tree, PathBuf::from("/t"));
        assert_eq!(
            back.manifest.permissions.as_ref().and_then(|p| p.audio),
            Some(true)
        );
        assert!(back.open.as_ref().is_some_and(|o| o.write && !o.rename));
        let c = back.to_command();
        assert_eq!(c.get_program(), "/t/bin/app");
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["--a", "b c"]);
        let envs: Vec<_> = c
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_str().unwrap().to_string(),
                    v.map(|v| v.to_str().unwrap().to_string()),
                )
            })
            .collect();
        assert!(envs.contains(&("TMPDIR".to_string(), Some("/tmp".to_string()))));
        assert!(envs.contains(&("SSH_AUTH_SOCK".to_string(), None)));
        assert_eq!(
            back.env_set,
            vec![("TMPDIR".to_string(), "/tmp".to_string())]
        );
        assert_eq!(back.env_remove, vec!["SSH_AUTH_SOCK".to_string()]);
        // An ordinary file is refused: it carries no seals.
        let path = std::env::temp_dir().join(format!("panpak-job-{}", std::process::id()));
        std::fs::write(&path, "x").unwrap();
        let f = std::fs::File::open(&path).unwrap();
        let raw = std::os::unix::io::IntoRawFd::into_raw_fd(f);
        assert!(read_job(raw).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn binds_are_ordered_and_thinned() {
        let b = |p: &str, rw: bool| Bind { path: p.into(), rw };
        let m = merge_binds(vec![
            b("/h/.config/gtk-3.0", false),
            b("/h/app/data", true),
            b("/h", false),
            b("/h", false),
            b("/h/app", true),
            b("/h/app/x", false),
            b("/h/ro/sub", true),
            b("/h/ro", false),
        ]);
        let got: Vec<(&str, bool)> = m.iter().map(|b| (b.path.to_str().unwrap(), b.rw)).collect();
        // /h read-only covers the read-only children; /h/app (rw) covers /h/app/data and /h/app/x;
        // the rw child of a read-only parent stays and comes after it.
        assert_eq!(
            got,
            vec![("/h", false), ("/h/app", true), ("/h/ro/sub", true)]
        );
        assert!(merge_binds(vec![]).is_empty());
    }

    #[test]
    fn duplicates_are_dropped() {
        let u = unique(vec!["/a".into(), "/b".into(), "/a".into()]);
        assert_eq!(u, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
    }

    #[test]
    fn waiting_for_the_bus_layer() {
        let dir = std::env::temp_dir().join(format!("panpak-dbuswait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let w = DbusWait {
            socket: dir.join("bus"),
            failed: dir.join("failed"),
            link: dir.join("link"),
            on_failure_set: vec![("DBUS_SESSION_BUS_ADDRESS".into(), "disabled:".into())],
            on_failure_remove: vec!["GTK_USE_PORTAL".into()],
            a11y: None,
        };
        // The socket comes up a little later: the wait ends as soon as it answers, the environment is untouched.
        let sock = dir.join("bus");
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(l);
        });
        let (mut set, mut rm) = (
            vec![
                (
                    "DBUS_SESSION_BUS_ADDRESS".to_string(),
                    "unix:path=/x".to_string(),
                ),
                ("A".to_string(), "b".to_string()),
            ],
            vec![],
        );
        let t0 = std::time::Instant::now();
        assert!(w.wait(&mut set, &mut rm));
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(set[0].1, "unix:path=/x");
        t.join().unwrap();
        // The outer stub reports a failure: no bus, and the variables the layer set are taken away.
        let _ = std::fs::remove_file(dir.join("bus"));
        std::fs::write(dir.join("failed"), "no systemd").unwrap();
        let (mut set, mut rm) = (
            vec![
                (
                    "DBUS_SESSION_BUS_ADDRESS".to_string(),
                    "unix:path=/x".to_string(),
                ),
                ("A".to_string(), "b".to_string()),
            ],
            vec![],
        );
        assert!(!w.wait(&mut set, &mut rm));
        assert!(
            set.contains(&(
                "DBUS_SESSION_BUS_ADDRESS".to_string(),
                "disabled:".to_string()
            )) && set.contains(&("A".to_string(), "b".to_string()))
        );
        assert!(!set.iter().any(|(_, v)| v == "unix:path=/x"));
        assert_eq!(rm, ["GTK_USE_PORTAL"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
