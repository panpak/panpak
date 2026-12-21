// SPDX-License-Identifier: Apache-2.0 OR MIT
//! The rule of the destination of a drag or a paste (PANPAK-FORMAT.md 9.5, THREAT-MODEL.md KL-7, docs/FILE-CHOOSER.md 11): which files and
//! folders the actor gives to an app that does not reach them yet. It is decided on the real path of the object that was opened (a path with no
//! link in it: the actor opens the path that the portal gave with no link followed). The places and the order of the checks follow the table
//! that the maintainer approved on 2026-12-21.

use crate::{i18n, messages as m};
use std::path::{Path, PathBuf};

/// The main folders of one home folder (desktop, documents, downloads, music, pictures, videos), as they are on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mains {
    /// From `user-dirs.dirs`, or the default names.
    Listed(Vec<PathBuf>),
    /// `user-dirs.dirs` is there but could not be read whole: every folder directly in the home folder counts.
    Unknown,
}

/// A home folder and its main folders.
#[derive(Debug, Clone)]
pub struct Home {
    pub path: PathBuf,
    pub mains: Mains,
}

/// The kind of a FUSE tree of shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareKind {
    /// GVfs (`$XDG_RUNTIME_DIR/gvfs`, or `~/.gvfs`): one folder per mount, such as `sftp:host=example.org`.
    Gvfs,
    /// kio-fuse of KDE (`$XDG_RUNTIME_DIR/kio-fuse-XXXXXX`): `<protocol>/<host>/...`.
    KioFuse,
}

/// A FUSE tree of network shares, phones and other mounts, which file managers show as ordinary folders.
#[derive(Debug, Clone)]
pub struct Shares {
    pub root: PathBuf,
    pub kind: ShareKind,
}

/// Everything the rule needs, read once for a drag.
#[derive(Debug, Clone)]
pub struct Rules {
    /// `$HOME` first, then the home folder of the password database when it is another one.
    pub homes: Vec<Home>,
    /// `$XDG_RUNTIME_DIR`, resolved.
    pub runtime: PathBuf,
    /// `/run/user/<uid>`, also when `$XDG_RUNTIME_DIR` is elsewhere.
    pub run_user: PathBuf,
    /// The name of the user, for `/media/<user>` and `/run/media/<user>`.
    pub user: String,
    /// The FUSE trees of shares that are mounted (checked to be FUSE).
    pub shares: Vec<Shares>,
    /// Where programs keep their settings and data: the XDG base folders, GnuPG, the password store, `~/.var/app`, wherever they are.
    pub program_data: Vec<PathBuf>,
    /// The folders of the home on the user's `PATH`, with `~/bin` and `~/.local/bin`.
    pub path_dirs: Vec<PathBuf>,
    /// The names of this machine, for a share of it (`sftp://localhost`).
    pub local_hosts: Vec<String>,
    /// The cache folder, where File Roller may make its work folders.
    pub cache: Option<PathBuf>,
}

/// Top folders that are refused as a whole: they hold far more than one task needs (files and subfolders pass). Not every top folder: a disk
/// mounted at `/data` is the user's.
const WIDE: [&str; 13] = [
    "/tmp",
    "/var/tmp",
    "/media",
    "/mnt",
    "/run/media",
    "/etc",
    "/usr",
    "/opt",
    "/snap",
    "/boot",
    "/srv",
    "/var",
    "/nix",
];
const WIDE_MORE: [&str; 3] = ["/nix/store", "/sysroot", "/ostree"];

fn hidden_name(c: std::path::Component<'_>) -> bool {
    matches!(c, std::path::Component::Normal(n) if n.as_encoded_bytes().first() == Some(&b'.'))
}

/// A name below `base` starts with a dot (`base` itself is not looked at).
fn hidden_below(real: &Path, base: &Path) -> bool {
    real.strip_prefix(base)
        .is_ok_and(|rel| rel.components().any(hidden_name))
}

impl Rules {
    /// Why `real` (a file or folder that the app does not reach yet, with no link in its path) is not given, in words for the user; `None` when
    /// it is given.
    pub fn problem(&self, name: &str, real: &Path, is_dir: bool) -> Option<String> {
        let place = shown(real, self.homes.first().map(|h| h.path.as_path()));
        self.judge(name, real, is_dir, &place, true)
    }

    fn judge(
        &self,
        name: &str,
        real: &Path,
        is_dir: bool,
        place: &str,
        map_shares: bool,
    ) -> Option<String> {
        let say = |text: &'static str| {
            Some(i18n::fill(
                &i18n::tr(text),
                &[("name", clean_text(name)), ("place", place.to_string())],
            ))
        };
        // The work folders of File Roller (`.fr-XXXXXX` in the cache folder, the home folder or /tmp): files taken out of an archive to be dragged.
        // Only hidden names inside them count.
        if let Some(work) = self.work_folder(real) {
            return hidden_below(real, &work)
                .then(|| say(m::DROP_HIDDEN))
                .flatten();
        }
        // A tree of shares: the tree itself is part of the system, a share as a whole holds a whole machine or a whole service, hidden names are
        // refused at any depth, and a share of this machine is judged as the real path it shows.
        for s in &self.shares {
            let Ok(rel) = real.strip_prefix(&s.root) else {
                continue;
            };
            let depth = rel.components().count();
            if depth == 0 {
                return say(m::DROP_SYSTEM);
            }
            let root_depth = match s.kind {
                ShareKind::Gvfs => 1,
                ShareKind::KioFuse => 2,
            };
            if depth <= root_depth {
                return say(m::DROP_WIDE);
            }
            if hidden_below(real, &s.root) {
                return say(m::DROP_HIDDEN);
            }
            if map_shares {
                if let Some(local) = self.local_path(s, rel) {
                    return self.judge(name, &local, is_dir, place, false);
                }
            }
            return None;
        }
        // Places of the system: the kernel, the devices, the runtime folder of the user and the rest of /run, apart from the removable drives.
        if ["/proc", "/sys", "/dev"]
            .iter()
            .any(|p| real.starts_with(p))
            || real.starts_with(&self.runtime)
            || real.starts_with(&self.run_user)
            || (real.starts_with("/run") && !real.starts_with("/run/media"))
        {
            return say(m::DROP_SYSTEM);
        }
        if self.homes.iter().any(|h| h.path.starts_with(real)) {
            return say(m::DROP_HOME);
        }
        if self.program_data.iter().any(|p| real.starts_with(p)) {
            return say(m::DROP_PROGRAM_DATA);
        }
        if self.path_dirs.iter().any(|p| real.starts_with(p)) {
            return say(m::DROP_PATH);
        }
        if real.components().any(hidden_name) {
            return say(m::DROP_HIDDEN);
        }
        for h in &self.homes {
            let main = match &h.mains {
                Mains::Listed(list) => list.iter().any(|f| f == real),
                Mains::Unknown => is_dir && real.parent() == Some(h.path.as_path()),
            };
            if main {
                let folder = real
                    .file_name()
                    .map_or_else(String::new, |n| clean_text(&n.to_string_lossy()));
                return Some(i18n::fill(
                    &i18n::tr(m::DROP_MAIN),
                    &[("name", clean_text(name)), ("folder", folder)],
                ));
            }
        }
        let wide = WIDE.iter().chain(&WIDE_MORE).any(|w| real == Path::new(w))
            || (!self.user.is_empty()
                && (real == Path::new("/media").join(&self.user)
                    || real == Path::new("/run/media").join(&self.user)));
        if wide {
            return say(m::DROP_WIDE);
        }
        None
    }

    /// The File Roller work folder that holds `real`, if any: a folder named `.fr-` and six characters, directly in the cache folder, in a home
    /// folder or in /tmp (file-roller src/file-utils.c).
    fn work_folder(&self, real: &Path) -> Option<PathBuf> {
        let bases = self
            .cache
            .iter()
            .map(PathBuf::as_path)
            .chain(self.homes.iter().map(|h| h.path.as_path()))
            .chain([Path::new("/tmp")]);
        for base in bases {
            let Ok(rel) = real.strip_prefix(base) else {
                continue;
            };
            if let Some(std::path::Component::Normal(first)) = rel.components().next() {
                let b = first.as_encoded_bytes();
                if b.len() == 10 && b.starts_with(b".fr-") {
                    return Some(base.join(first));
                }
            }
        }
        None
    }

    /// For a GVfs sftp share of this machine (`sftp:host=localhost`, its other names or a loopback address), the real path that a path inside
    /// it shows: the part after the share is the path on this machine.
    fn local_path(&self, s: &Shares, rel: &Path) -> Option<PathBuf> {
        if s.kind != ShareKind::Gvfs {
            return None;
        }
        let mut parts = rel.components();
        let std::path::Component::Normal(mount) = parts.next()? else {
            return None;
        };
        let mount = mount.to_str()?;
        let fields = mount.strip_prefix("sftp:")?;
        let host = fields
            .split(',')
            .find_map(|f| f.strip_prefix("host="))?
            .to_ascii_lowercase();
        let local = host.starts_with("127.") || self.local_hosts.contains(&host);
        local.then(|| Path::new("/").join(parts.as_path()))
    }
}

/// A text for a notification: a control character, or one that turns the direction of the text, becomes `?`; the three characters of markup are
/// written as entities, since notification services may read markup in the body; at most 200 characters.
pub fn clean_text(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                '?'
            } else {
                c
            }
        })
        .collect();
    let s = if s.chars().count() > 200 {
        format!("{}...", s.chars().take(200).collect::<String>())
    } else {
        s
    };
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A path for a message: below the home folder as `~/...`, cleaned for a notification.
pub fn shown(real: &Path, home: Option<&Path>) -> String {
    clean_text(&match home.and_then(|h| real.strip_prefix(h).ok()) {
        Some(rel) if !rel.as_os_str().is_empty() => format!("~/{}", rel.display()),
        _ => real.display().to_string(),
    })
}

/// The text of a drag that gave nothing for a reason that is not the destination (no home folder, too many files, an old portal...).
pub fn not_received(name: &str, reason: &'static str) -> String {
    i18n::fill(
        &i18n::tr(m::DROP_NOT_RECEIVED),
        &[
            ("name", clean_text(name)),
            ("reason", i18n::tr(reason).into_owned()),
        ],
    )
}

// ---- Reading the session ------------------------------------------------------------------------------------------------------------------

const FUSE_SUPER_MAGIC: i64 = 0x6573_5546;

/// `path` is the root of a FUSE file system.
fn is_fuse(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a struct valid for writing.
    let ok = unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0;
    // The type of f_type differs between the C libraries (signed with glibc, unsigned with musl).
    #[allow(clippy::unnecessary_cast)]
    let kind = st.f_type as i64;
    ok && kind == FUSE_SUPER_MAGIC
}

/// The home folder and the name of the user in the password database.
fn passwd_entry() -> Option<(PathBuf, String)> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0u8; 16 << 10];
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes into pw and buf, of the sizes given, and sets out to &pw on success.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut out,
        )
    };
    if rc != 0 || out.is_null() || pw.pw_dir.is_null() || pw.pw_name.is_null() {
        return None;
    }
    // SAFETY: on success both point into buf, NUL-terminated.
    let dir = unsafe { CStr::from_ptr(pw.pw_dir) };
    let name = unsafe { CStr::from_ptr(pw.pw_name) };
    Some((
        PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes())),
        name.to_string_lossy().into_owned(),
    ))
}

fn host_name() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: buf is valid for writing its length.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0)?;
    std::str::from_utf8(&buf[..end])
        .ok()
        .map(str::to_ascii_lowercase)
}

/// An absolute folder from an environment variable, or `default`.
fn env_dir(var: &str, default: PathBuf) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(default)
}

fn resolved(p: PathBuf) -> PathBuf {
    std::fs::canonicalize(&p).unwrap_or(p)
}

impl Rules {
    /// Read what the rule needs from the session of the actor. Without a home folder or the runtime folder nothing of a drag is given: the error is
    /// the reason, one of the texts of messages.rs.
    pub fn for_session(runtime_dir: &Path) -> Result<Rules, &'static str> {
        let passwd = passwd_entry();
        let mut homes: Vec<PathBuf> = Vec::new();
        for h in [dirs::home_dir(), passwd.as_ref().map(|p| p.0.clone())]
            .into_iter()
            .flatten()
        {
            if let Ok(h) = std::fs::canonicalize(&h) {
                if !homes.contains(&h) {
                    homes.push(h);
                }
            }
        }
        if homes.is_empty() {
            return Err(m::DROP_WHY_HOME);
        }
        let runtime = std::fs::canonicalize(runtime_dir).map_err(|_| m::DROP_WHY_SESSION)?;
        let first = homes[0].clone();
        let config = env_dir("XDG_CONFIG_HOME", first.join(".config"));
        let cache = resolved(env_dir("XDG_CACHE_HOME", first.join(".cache")));
        let homes: Vec<Home> = homes
            .into_iter()
            .enumerate()
            .map(|(i, path)| {
                let file = if i == 0 {
                    config.join("user-dirs.dirs")
                } else {
                    path.join(".config/user-dirs.dirs")
                };
                let mains = main_folders(&file, &path);
                Home { path, mains }
            })
            .collect();
        let mut program_data = vec![
            resolved(env_dir("XDG_DATA_HOME", first.join(".local/share"))),
            resolved(config),
            resolved(env_dir("XDG_STATE_HOME", first.join(".local/state"))),
            cache.clone(),
            resolved(env_dir("GNUPGHOME", first.join(".gnupg"))),
            resolved(env_dir("PASSWORD_STORE_DIR", first.join(".password-store"))),
        ];
        let mut path_dirs = Vec::new();
        for h in &homes {
            program_data.push(resolved(h.path.join(".var/app")));
            path_dirs.push(resolved(h.path.join("bin")));
            path_dirs.push(resolved(h.path.join(".local/bin")));
            // Where AppImageLauncher and Gear Lever keep the AppImages that the desktop starts.
            path_dirs.push(resolved(h.path.join("Applications")));
        }
        for d in std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .unwrap_or_default()
        {
            if d.is_absolute() {
                let d = resolved(d);
                if homes.iter().any(|h| d.starts_with(&h.path)) && !path_dirs.contains(&d) {
                    path_dirs.push(d);
                }
            }
        }
        // The trees of shares that are really mounted: a plain folder with that name is not one.
        let mut candidates = vec![(runtime.join("gvfs"), ShareKind::Gvfs)];
        for h in &homes {
            candidates.push((h.path.join(".gvfs"), ShareKind::Gvfs));
        }
        if let Ok(rd) = std::fs::read_dir(&runtime) {
            for e in rd.flatten().take(4096) {
                if e.file_name().as_encoded_bytes().starts_with(b"kio-fuse-") {
                    candidates.push((e.path(), ShareKind::KioFuse));
                }
            }
        }
        let shares = candidates
            .into_iter()
            .filter(|(p, _)| is_fuse(p))
            .map(|(root, kind)| Shares { root, kind })
            .collect();
        let mut local_hosts: Vec<String> = ["localhost", "localhost.localdomain", "::1", "[::1]"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if let Some(h) = host_name() {
            local_hosts.push(format!("{h}.local"));
            local_hosts.push(h);
        }
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        Ok(Rules {
            homes,
            runtime,
            run_user: PathBuf::from(format!("/run/user/{uid}")),
            user: passwd
                .map(|p| p.1)
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_default(),
            shares,
            program_data,
            path_dirs,
            local_hosts,
            cache: Some(cache),
        })
    }

    /// A folder of the user in /tmp or /var/tmp that holds a socket (`ssh-XXXX`, `tmux-<uid>`): a folder of another program's sockets, part of
    /// the session; with write, the app could plant links in it. Reads the folder (at most 4096 entries).
    pub fn socket_folder(&self, name: &str, real: &Path, is_dir: bool) -> Option<String> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        if !is_dir || !(real.starts_with("/tmp") || real.starts_with("/var/tmp")) {
            return None;
        }
        // SAFETY: getuid cannot fail.
        if std::fs::symlink_metadata(real).map_or(true, |md| md.uid() != unsafe { libc::getuid() })
        {
            return None;
        }
        let holds = std::fs::read_dir(real).is_ok_and(|rd| {
            rd.flatten()
                .take(4096)
                .any(|e| e.file_type().is_ok_and(|t| t.is_socket()))
        });
        holds.then(|| {
            i18n::fill(
                &i18n::tr(m::DROP_SYSTEM),
                &[
                    ("name", clean_text(name)),
                    (
                        "place",
                        shown(real, self.homes.first().map(|h| h.path.as_path())),
                    ),
                ],
            )
        })
    }
}

/// The main folders that `file` (a `user-dirs.dirs`) names for `home`, resolved; `Unknown` when the file is there but cannot be read whole.
fn main_folders(file: &Path, home: &Path) -> Mains {
    use std::io::Read;
    const MAX: u64 = 64 << 10;
    let text = match std::fs::File::open(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Mains::Unknown,
        Ok(f) => {
            let mut s = String::new();
            match f.take(MAX + 1).read_to_string(&mut s) {
                Ok(n) if (n as u64) <= MAX => Some(s),
                _ => return Mains::Unknown,
            }
        }
    };
    Mains::Listed(
        main_folders_from(text.as_deref(), home)
            .into_iter()
            .map(resolved)
            .collect(),
    )
}

/// The main folders that the text of `user-dirs.dirs` names, or the default name of each one it does not name. This reading only refuses, so it
/// is wider than the one that grants folders (`userdirs`): a folder outside the home folder counts too, and a line it does not understand is
/// skipped. A folder pointed at the home folder itself is left out (the rule of the home covers it).
pub fn main_folders_from(text: Option<&str>, home: &Path) -> Vec<PathBuf> {
    const KEYS: [(&str, &str); 6] = [
        ("DESKTOP", "Desktop"),
        ("DOCUMENTS", "Documents"),
        ("DOWNLOAD", "Downloads"),
        ("MUSIC", "Music"),
        ("PICTURES", "Pictures"),
        ("VIDEOS", "Videos"),
    ];
    let named = |key: &str| -> Option<Option<PathBuf>> {
        let mut found = None;
        for line in text?.lines() {
            // As GLib reads it: spaces and tabs around `=`, and the value between the first and the last quote.
            let Some((k, v)) = line.trim().split_once('=') else {
                continue;
            };
            if k.trim_end_matches([' ', '\t']) != format!("XDG_{key}_DIR") {
                continue;
            }
            let v = v.trim_start_matches([' ', '\t']);
            let Some(value) = v
                .strip_prefix('"')
                .and_then(|r| r.rfind('"').map(|e| &r[..e]))
            else {
                continue;
            };
            let path = if let Some(rest) = value.strip_prefix("$HOME") {
                let rest = rest.trim_start_matches('/');
                (!rest.is_empty()).then(|| home.join(rest))
            } else if value.starts_with('/') {
                Some(PathBuf::from(value))
            } else {
                continue;
            };
            // The last line wins, as in xdg-user-dirs.
            found = Some(path.filter(|p| p.as_path() != home));
        }
        found
    };
    KEYS.iter()
        .filter_map(|(key, default)| match named(key) {
            Some(p) => p,
            None => Some(home.join(default)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session as the table of 2026-12-21 describes it: home /home/u (with Pictures under a localized name), runtime folder /run/user/1000, a GVfs
    /// tree and a kio-fuse tree, the XDG folders moved to /home/u/conf, ~/scripts on PATH, this machine named "box".
    fn rules() -> Rules {
        let home = PathBuf::from("/home/u");
        Rules {
            homes: vec![
                Home {
                    path: home.clone(),
                    mains: Mains::Listed(vec![
                        home.join("Immagini"),
                        home.join("Documents"),
                        PathBuf::from("/mnt/data/Music"),
                    ]),
                },
                Home {
                    path: PathBuf::from("/var/home/u"),
                    mains: Mains::Listed(vec![PathBuf::from("/var/home/u/Documents")]),
                },
            ],
            runtime: PathBuf::from("/run/user/1000"),
            run_user: PathBuf::from("/run/user/1000"),
            user: "u".into(),
            shares: vec![
                Shares {
                    root: PathBuf::from("/run/user/1000/gvfs"),
                    kind: ShareKind::Gvfs,
                },
                Shares {
                    root: PathBuf::from("/home/u/.gvfs"),
                    kind: ShareKind::Gvfs,
                },
                Shares {
                    root: PathBuf::from("/run/user/1000/kio-fuse-AbCdEf"),
                    kind: ShareKind::KioFuse,
                },
            ],
            program_data: vec![
                home.join("conf"),
                home.join(".local/share"),
                home.join(".cache"),
                home.join(".var/app"),
                home.join(".gnupg"),
            ],
            path_dirs: vec![
                home.join("bin"),
                home.join(".local/bin"),
                home.join("Applications"),
                home.join("scripts"),
            ],
            local_hosts: vec![
                "localhost".into(),
                "::1".into(),
                "[::1]".into(),
                "box".into(),
            ],
            cache: Some(home.join(".cache")),
        }
    }

    /// The text for `p` (a folder when it ends with `/`), in English.
    fn why(p: &str) -> Option<String> {
        let r = rules();
        let dir = p.ends_with('/');
        let p = p.trim_end_matches('/');
        crate::i18n::in_english(|| {
            r.problem(
                "Example",
                Path::new(if p.is_empty() { "/" } else { p }),
                dir,
            )
        })
    }

    fn says(p: &str, part: &str) {
        let w = why(p);
        assert!(
            w.as_deref().is_some_and(|w| w.contains(part)),
            "{p}: {w:?}, expected {part:?}"
        );
    }

    fn given(p: &str) {
        assert_eq!(why(p), None, "{p} should be given");
    }

    #[test]
    fn rows_of_the_main_folders_and_the_home() {
        // Rows 1-4: files and subfolders of main folders and other visible folders pass; a main folder as a whole does not, also on another disk.
        given("/home/u/Immagini/2026/");
        given("/home/u/Documents/a.pdf");
        given("/home/u/src/x/");
        given("/mnt/data/Music/song.ogg");
        assert!(why("/home/u/Immagini/")
            .unwrap()
            .contains("your whole Immagini folder. Drag or paste only"));
        says("/mnt/data/Music/", "your whole Music folder");
        // Row 6 and P3: the home as a whole, a folder that holds it, for both homes.
        for p in [
            "/home/u/",
            "/home/",
            "/",
            "/var/home/u/",
            "/var/home/",
            "/var/",
        ] {
            says(p, "your whole home folder, or a folder that contains it");
        }
        says("/var/home/u/Documents/", "your whole Documents folder");
        given("/var/home/u/Documents/a.pdf");
    }

    #[test]
    fn rows_of_hidden_names_and_program_data() {
        // Rows 7, 8, 21, 34, P4: a hidden name at any depth, anywhere.
        for p in [
            "/home/u/.ssh/id_ed25519",
            "/home/u/.bashrc",
            "/home/u/src/x/.git/",
            "/home/u/Documents/.env",
            "/home/u/snap/firefox/common/.mozilla/",
            "/run/media/u/USB/.Trash-1000/files/a",
            "/home/other/.ssh/id_rsa",
            "/tmp/.X11-unix/",
            "/usr/share/.hidden",
        ] {
            says(p, "it is hidden or inside a hidden folder");
        }
        // Row 10: the visible parts of ~/snap pass.
        given("/home/u/snap/firefox/common/Downloads/a.pdf");
        // P2, rows 9 and 11: where programs keep settings and data, wherever it is (here the XDG folders moved to the visible ~/conf).
        for p in [
            "/home/u/conf/app/token",
            "/home/u/conf/",
            "/home/u/.var/app/org.x.Y/Documents/a.odt",
            "/home/u/.local/share/panpak/",
        ] {
            says(p, "programs keep their settings and data there");
        }
        // Row 33: folders of programs on PATH, files inside them too.
        for p in [
            "/home/u/bin/",
            "/home/u/bin/tool",
            "/home/u/scripts/run.sh",
            "/home/u/.local/bin/x",
            "/home/u/Applications/x.AppImage",
        ] {
            says(p, "it is in a folder of programs that your system runs");
        }
        // Row 16: the work folders of File Roller pass, also in the cache folder, but not hidden names inside them.
        given("/tmp/.fr-AbC123/photo.jpg");
        given("/home/u/.cache/.fr-xYz789/doc/");
        given("/home/u/.fr-q1w2e3/");
        says("/home/u/.cache/.fr-xYz789/.secret", "hidden");
        says("/home/u/.cache/.fr-toolong1/a", "programs keep");
    }

    #[test]
    fn rows_of_the_system_and_of_wide_folders() {
        // Rows 23, 28-31: the runtime folder and the rest of /run (not the drives), /proc, /sys, /dev.
        for p in [
            "/run/user/1000/",
            "/run/user/1000/keyring/control",
            "/run/user/1000/doc/4f2a/secret.txt",
            "/run/lock/",
            "/run/secrets/key",
            "/run/",
            "/proc/version",
            "/sys/kernel/",
            "/dev/shm/x",
        ] {
            says(p, "it is part of the system");
        }
        // Rows 17, 22, 32: folders that hold far more than a task needs, as a whole; their files pass.
        for p in [
            "/tmp/",
            "/var/tmp/",
            "/media/",
            "/media/u/",
            "/run/media/",
            "/run/media/u/",
            "/mnt/",
            "/etc/",
            "/usr/",
            "/opt/",
            "/nix/store/",
        ] {
            says(p, "it holds far more than one task needs");
        }
        for p in [
            "/tmp/report.pdf",
            "/tmp/unpacked/",
            "/var/tmp/x.iso",
            "/media/u/USB/",
            "/run/media/u/USB/a.txt",
            "/mnt/disk/",
            "/data/",
            "/etc/os-release",
            "/usr/share/backgrounds/a.png",
            "/var/log/syslog",
        ] {
            given(p);
        }
    }

    #[test]
    fn rows_of_shares() {
        // Rows 24-26 and P8: in a tree of shares, the tree is part of the system, a share root is too wide, files and folders below pass, hidden
        // names do not.
        says("/run/user/1000/gvfs/", "part of the system");
        says(
            "/run/user/1000/gvfs/smb-share:server=nas,share=photos/",
            "far more than one task needs",
        );
        given("/run/user/1000/gvfs/smb-share:server=nas,share=photos/2026/");
        given("/run/user/1000/gvfs/mtp:host=Phone/Internal/DCIM/a.jpg");
        says("/run/user/1000/gvfs/sftp:host=nas/home/x/.ssh/", "hidden");
        given("/home/u/.gvfs/sftp:host=nas/srv/a.txt");
        says("/home/u/.gvfs/sftp:host=nas/", "far more");
        says("/run/user/1000/kio-fuse-AbCdEf/smb/nas/", "far more");
        given("/run/user/1000/kio-fuse-AbCdEf/smb/nas/share/a.txt");
        says("/run/user/1000/kio-fuse-AbCdEf/", "part of the system");
        // A share of this machine is judged as the real path it shows (sftp to localhost, a loopback address, the name of the machine).
        says(
            "/run/user/1000/gvfs/sftp:host=localhost/home/u/",
            "your whole home folder",
        );
        says(
            "/run/user/1000/gvfs/sftp:host=127.0.0.1,port=22/home/u/Documents/",
            "your whole Documents folder",
        );
        says(
            "/run/user/1000/gvfs/sftp:host=box,user=u/home/u/bin/tool",
            "folder of programs",
        );
        says(
            "/run/user/1000/gvfs/sftp:host=[::1]/proc/version",
            "part of the system",
        );
        given("/run/user/1000/gvfs/sftp:host=localhost/home/u/Documents/a.pdf");
        // Another machine is not mapped: its /home/u is not this one.
        given("/run/user/1000/gvfs/sftp:host=nas/home/u/");
    }

    #[test]
    fn a_plain_folder_named_gvfs_is_not_a_tree_of_shares() {
        let mut r = rules();
        r.shares.clear();
        let p = Path::new("/run/user/1000/gvfs/sftp:host=nas/a.txt");
        assert!(crate::i18n::in_english(|| r.problem("Example", p, false))
            .unwrap()
            .contains("part of the system"));
    }

    #[test]
    fn an_unreadable_user_dirs_counts_every_folder_directly_in_the_home() {
        let mut r = rules();
        r.homes[0].mains = Mains::Unknown;
        let w = crate::i18n::in_english(|| r.problem("Example", Path::new("/home/u/Bilder"), true));
        assert!(w.unwrap().contains("your whole Bilder folder"));
        assert_eq!(
            r.problem("Example", Path::new("/home/u/Bilder/a.png"), false),
            None
        );
        assert_eq!(
            r.problem("Example", Path::new("/home/u/notes.txt"), false),
            None
        );
    }

    #[test]
    fn the_main_folders_come_from_user_dirs_or_the_default_names() {
        let home = Path::new("/home/u");
        let names = |text: Option<&str>| -> Vec<String> {
            main_folders_from(text, home)
                .iter()
                .map(|p| p.display().to_string())
                .collect()
        };
        assert_eq!(
            names(None),
            [
                "Desktop",
                "Documents",
                "Downloads",
                "Music",
                "Pictures",
                "Videos"
            ]
            .map(|n| format!("/home/u/{n}"))
        );
        let text = "XDG_PICTURES_DIR=\"$HOME/Immagini\"\nXDG_MUSIC_DIR=\"/data/Music\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n";
        let got = names(Some(text));
        assert!(
            got.contains(&"/home/u/Immagini".to_string())
                && got.contains(&"/data/Music".to_string())
        );
        assert!(
            !got.contains(&"/home/u".to_string()) && !got.contains(&"/home/u/Desktop".to_string())
        );
        assert!(names(Some("XDG_PICTURES_DIR = \"$HOME/Bilder\"\n"))
            .contains(&"/home/u/Bilder".to_string()));
        assert!(names(Some(
            "XDG_VIDEOS_DIR=\"$HOME/V1\"\nXDG_VIDEOS_DIR=\"$HOME/V2\"\n"
        ))
        .contains(&"/home/u/V2".to_string()));
    }

    #[test]
    fn a_path_in_a_notification_has_no_markup_and_no_turn_of_direction() {
        let s = shown(
            Path::new("/home/u/<b>x</b>\u{202e}gpj.exe"),
            Some(Path::new("/home/u")),
        );
        assert_eq!(s, "~/&lt;b&gt;x&lt;/b&gt;?gpj.exe");
        assert_eq!(
            shown(Path::new("/home/u"), Some(Path::new("/home/u"))),
            "/home/u"
        );
        assert!(clean_text(&"x".repeat(300)).ends_with("..."));
    }

    #[test]
    fn the_session_is_read_from_this_process() {
        let dir = std::env::temp_dir();
        let r = Rules::for_session(&dir).expect("a home and a runtime folder");
        assert!(!r.homes.is_empty() && r.runtime.is_absolute());
        assert!(
            r.path_dirs.iter().any(|p| p.ends_with("bin"))
                && r.path_dirs.iter().any(|p| p.ends_with("Applications"))
        );
        assert!(r.local_hosts.iter().any(|h| h == "localhost"));
        assert_eq!(
            Rules::for_session(Path::new("/no/such/runtime/folder")).err(),
            Some(m::DROP_WHY_SESSION)
        );
    }
}
