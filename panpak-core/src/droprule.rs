// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rule of the destination of a drag or a paste (PANPAK-FORMAT.md 9.5, THREAT-MODEL.md KL-7, docs/FILE-CHOOSER.md 11): which files and
//! folders the actor gives to an app that does not reach them yet. It is decided on the real path of the object that was opened (a path with no
//! link in it: the actor opens the path that the portal gave with no link followed). The places and the order of the checks follow the table
//! that the maintainer approved on 2026-12-21 (with its part H).

use crate::{i18n, messages as m};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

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
    /// The desktop folder (`XDG_DESKTOP_DIR`, also when it is the home folder itself), where `.desktop` files are launchers; `None` when
    /// `user-dirs.dirs` is there but could not be read whole.
    pub desktop: Option<PathBuf>,
}

/// The kind of a FUSE tree of shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareKind {
    /// GVfs (`$XDG_RUNTIME_DIR/gvfs`, or `~/.gvfs`): one folder per mount, such as `sftp:host=example.org`, its values escaped as in a URI.
    Gvfs,
    /// kio-fuse of KDE (`$XDG_RUNTIME_DIR/kio-fuse-XXXXXX`): `<protocol>/<[user@]host[:port]>/...` (kio-fuse `mapUrlToVfs`).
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
    /// The FUSE trees of shares that the user mounted (checked in the table of mounts).
    pub shares: Vec<Shares>,
    /// The tree of documents of the portal (`$XDG_RUNTIME_DIR/doc`, a FUSE mount of type `fuse.portal` of the user) and its device.
    pub documents: Option<(PathBuf, u64)>,
    /// Where programs keep their settings and data: the XDG base folders, GnuPG, the password store, `~/.var/app`, wherever they are.
    pub program_data: Vec<PathBuf>,
    /// The folders of the home on the user's `PATH`, with `~/bin`, `~/.local/bin` and `~/Applications`.
    pub path_dirs: Vec<PathBuf>,
    /// Folders refused as a whole: the list below, each also as it is resolved (on atomic systems `/mnt` is `/var/mnt`).
    pub wide: Vec<PathBuf>,
    /// The names of this machine (lower case, no final dot), for a share of it.
    pub local_names: Vec<String>,
    /// The addresses of this machine's interfaces.
    pub local_addrs: Vec<IpAddr>,
    /// The cache folder, where File Roller may make its work folders.
    pub cache: Option<PathBuf>,
}

/// Top folders that are refused as a whole: they hold far more than one task needs (files and subfolders pass). Not every top folder: a disk
/// mounted at `/data` is the user's.
pub const WIDE: [&str; 16] = [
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
    "/nix/store",
    "/sysroot",
    "/ostree",
];

fn hidden_name(c: Component<'_>) -> bool {
    matches!(c, Component::Normal(n) if n.as_encoded_bytes().first() == Some(&b'.'))
}

/// A name below `base` starts with a dot (`base` itself is not looked at).
fn hidden_below(real: &Path, base: &Path) -> bool {
    real.strip_prefix(base)
        .is_ok_and(|rel| rel.components().any(hidden_name))
}

/// `%XX` escapes decoded, as GVfs writes the values of a mount name (`g_mount_spec_to_string`); `None` when the result is not text.
fn unescape_uri(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// An IPv4 address in the forms that inet_aton(3) reads, which getaddrinfo(3) takes too: one to four numbers, decimal, octal (`0177`) or
/// hexadecimal (`0x7f`), the last one filling the bytes that are left (`127.1`, `2130706433`).
fn short_ipv4(s: &str) -> Option<std::net::Ipv4Addr> {
    let parts = s
        .split('.')
        .map(|p| {
            let (digits, radix) = match p.strip_prefix("0x") {
                Some(h) => (h, 16),
                None if p.len() > 1 && p.starts_with('0') => (&p[1..], 8),
                None => (p, 10),
            };
            if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(digits, radix).ok()
        })
        .collect::<Option<Vec<u32>>>()?;
    let (last, head) = parts.split_last()?;
    if head.len() > 3 || head.iter().any(|n| *n > 255) {
        return None;
    }
    let room = 32 - 8 * head.len() as u32;
    if room < 32 && *last >= 1 << room {
        return None;
    }
    let high = head
        .iter()
        .enumerate()
        .fold(0u32, |a, (i, n)| a | n << (24 - 8 * i));
    Some(std::net::Ipv4Addr::from(high | last))
}

impl Rules {
    /// Why `real` (a file or folder that the app does not reach yet, with no link in its path) is not given, in words for the user; `None` when
    /// it is given.
    pub fn problem(&self, name: &str, real: &Path, is_dir: bool) -> Option<String> {
        let place = shown(real, self.homes.first().map(|h| h.path.as_path()));
        let say = |text: &'static str| {
            Some(i18n::fill(
                &i18n::tr(text),
                &[("name", clean_text(name)), ("place", place.clone())],
            ))
        };
        // The work folders of File Roller (`.fr-XXXXXX` in the cache folder, the home folder or /tmp): files taken out of an archive to be dragged.
        // Only hidden names inside them count.
        if let Some(work) = self.work_folder(real) {
            return hidden_below(real, &work)
                .then(|| say(m::DROP_HIDDEN))
                .flatten();
        }
        // A tree of shares: the tree itself is part of the system; a share of this machine is refused with all it holds (GVfs follows links on the
        // other side without showing them, so its paths say nothing of where they lead; the same files can be dragged from their own folder); of
        // another machine, the share as a whole is too wide and hidden names are refused at any depth.
        for s in &self.shares {
            let Ok(rel) = real.strip_prefix(&s.root) else {
                continue;
            };
            if rel.as_os_str().is_empty() {
                return say(m::DROP_SYSTEM);
            }
            if let Some(text) = self.share_of_here(s.kind, rel) {
                return say(text);
            }
            let root_depth = match s.kind {
                ShareKind::Gvfs => 1,
                // `smb/<host>/<share>`; the other protocols have their root at `<protocol>/<host>`.
                ShareKind::KioFuse
                    if rel.components().next() == Some(Component::Normal("smb".as_ref())) =>
                {
                    3
                }
                ShareKind::KioFuse => 2,
            };
            if rel.components().count() <= root_depth {
                return say(m::DROP_WIDE);
            }
            if hidden_below(real, &s.root) {
                return say(m::DROP_HIDDEN);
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
        // Folders of programs the system runs, and the launchers on the desktop.
        let launcher = !is_dir
            && real.as_os_str().as_encoded_bytes().ends_with(b".desktop")
            && self
                .homes
                .iter()
                .any(|h| match (&h.desktop, real.parent()) {
                    (Some(d), Some(p)) => p == d,
                    // The desktop folder is not known (`user-dirs.dirs` could not be read): the home folder and every folder directly in it count.
                    (None, Some(p)) => p == h.path || p.parent() == Some(h.path.as_path()),
                    (_, None) => false,
                });
        if launcher || self.path_dirs.iter().any(|p| real.starts_with(p)) {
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
        if self.wide.iter().any(|w| w == real) {
            return say(m::DROP_WIDE);
        }
        // A folder that holds a protected place below its top: a main folder, a folder of programs, a folder of program data.
        if is_dir {
            let inner = self
                .homes
                .iter()
                .flat_map(|h| match &h.mains {
                    Mains::Listed(list) => list.as_slice(),
                    Mains::Unknown => &[],
                })
                .chain(&self.path_dirs)
                .chain(&self.program_data)
                .find(|p| p.as_path() != real && p.starts_with(real));
            if let Some(inner) = inner {
                return Some(i18n::fill(
                    &i18n::tr(m::DROP_HOLDS),
                    &[
                        ("name", clean_text(name)),
                        ("place", place.to_string()),
                        (
                            "inner",
                            shown(inner, self.homes.first().map(|h| h.path.as_path())),
                        ),
                    ],
                ));
            }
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
            if let Some(Component::Normal(first)) = rel.components().next() {
                let b = first.as_encoded_bytes();
                if b.len() == 10 && b.starts_with(b".fr-") {
                    return Some(base.join(first));
                }
            }
        }
        None
    }

    /// A host name or address of a share is this machine: a loopback or unspecified address, an address of its interfaces (IPv4 also as
    /// `::ffff:a.b.c.d` and in the short forms of inet_aton), a name below `.localhost`, or one of its names, compared whole: `www.other.org`
    /// is another machine than `www.example.org`.
    fn is_here(&self, host: &str) -> bool {
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let host = host.split('%').next().unwrap_or_default();
        let ip = host
            .parse::<IpAddr>()
            .ok()
            .or_else(|| short_ipv4(host).map(IpAddr::from));
        if let Some(ip) = ip {
            return address_of_here(ip, &self.local_addrs);
        }
        host.ends_with(".localhost") || self.local_names.iter().any(|n| host == *n)
    }

    /// Why a share is refused with all it holds, from the name of its folder in the tree: an sftp share of this machine (also fish and `file` of
    /// kio-fuse), as any user, or an administrator's view of it (`admin`). `None` for another machine, and for what is not a machine.
    fn share_of_here(&self, kind: ShareKind, rel: &Path) -> Option<&'static str> {
        let mut parts = rel.components().map(|c| c.as_os_str().to_str());
        let first = parts.next()??;
        let host = match kind {
            ShareKind::Gvfs => match first.split_once(':').unwrap_or((first, "")) {
                ("admin", _) => return Some(m::DROP_SYSTEM),
                ("sftp", fields) => {
                    unescape_uri(fields.split(',').find_map(|f| f.strip_prefix("host="))?)?
                }
                _ => return None,
            },
            ShareKind::KioFuse => match first {
                "admin" => return Some(m::DROP_SYSTEM),
                "file" => return Some(m::DROP_HERE),
                "sftp" | "fish" => {
                    let auth = unescape_uri(parts.next()??)?;
                    let host = auth.rsplit_once('@').map_or(auth.as_str(), |(_, h)| h);
                    match host.strip_prefix('[') {
                        Some(v6) => v6.split(']').next(),
                        None => host.split(':').next(),
                    }?
                    .to_string()
                }
                _ => return None,
            },
        };
        self.is_here(&host).then_some(m::DROP_HERE)
    }

    /// A node of the tree of documents is a document (or inside one) only below `doc/<id>/` or `doc/by-app/<app>/<id>/`; the folders of the tree
    /// itself (`doc`, `doc/<id>`, `doc/by-app/...`) are not, and the portal would name for them the folder that holds the file.
    pub fn document_node(&self, path: &Path) -> bool {
        let Some((root, _)) = &self.documents else {
            return false;
        };
        let Ok(rel) = path.strip_prefix(root) else {
            return false;
        };
        let parts: Vec<_> = rel.components().collect();
        let need = if parts.first() == Some(&Component::Normal("by-app".as_ref())) {
            4
        } else {
            2
        };
        parts.len() >= need && parts.iter().all(|c| matches!(c, Component::Normal(_)))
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
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
}

/// The names of this machine, lower case, with no final dot: those of the loopback address; the host name; when it is a full one, the name up to
/// its first dot too; when it is a short one, that name in each search domain of `resolv` (the text of resolv.conf); the short name in `.local`
/// (mDNS); the names that `hosts` (the text of /etc/hosts) gives to an address of this machine.
fn names_of_here(host: Option<&str>, hosts: &str, resolv: &str, addrs: &[IpAddr]) -> Vec<String> {
    let clean = |n: &str| n.trim_end_matches('.').to_ascii_lowercase();
    let mut names: Vec<String> = [
        "localhost",
        "localhost.localdomain",
        "localhost4",
        "localhost4.localdomain4",
        "localhost6",
        "localhost6.localdomain6",
        "ip6-localhost",
        "ip6-loopback",
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    if let Some(host) = host.map(clean).filter(|h| !h.is_empty()) {
        let short = host.split('.').next().unwrap_or_default().to_string();
        if short == host {
            // The last `search` or `domain` line counts (resolv.conf(5)).
            let domains = resolv.lines().rev().find_map(|l| {
                let mut words = l.split_whitespace();
                matches!(words.next(), Some("search" | "domain")).then_some(words)
            });
            names.extend(
                domains
                    .into_iter()
                    .flatten()
                    .map(|d| clean(d.trim_start_matches('.')))
                    .filter(|d| !d.is_empty())
                    .map(|d| format!("{short}.{d}")),
            );
        }
        names.push(format!("{short}.local"));
        names.push(short);
        names.push(host);
    }
    for line in hosts.lines() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let Some(ip) = words.next().and_then(|a| a.parse::<IpAddr>().ok()) else {
            continue;
        };
        if address_of_here(ip, addrs) {
            names.extend(words.map(clean));
        }
    }
    names
}

/// A loopback or unspecified address, or one of `addrs`, the addresses of the interfaces.
fn address_of_here(ip: IpAddr, addrs: &[IpAddr]) -> bool {
    let ip = ip.to_canonical();
    ip.is_loopback() || ip.is_unspecified() || addrs.iter().any(|a| a.to_canonical() == ip)
}

/// The name of the user, of the password database or else of `$USER`: never empty, or the reason why nothing is given.
fn user_name(passwd: Option<String>, env: Option<String>) -> Result<String, &'static str> {
    passwd
        .or(env)
        .filter(|u| !u.is_empty())
        .ok_or(m::DROP_WHY_USER)
}

/// The addresses of this machine's interfaces (`getifaddrs`); empty when they cannot be read.
fn interface_addresses() -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs allocates the list and sets the pointer; it is freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    let mut cur = list;
    while !cur.is_null() && out.len() < 1024 {
        // SAFETY: cur is a node of the list made by getifaddrs.
        let ifa = unsafe { &*cur };
        if !ifa.ifa_addr.is_null() {
            // SAFETY: ifa_addr points to a sockaddr whose family says its real type.
            match unsafe { (*ifa.ifa_addr).sa_family } as i32 {
                libc::AF_INET => {
                    let sa = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                    out.push(IpAddr::from(u32::from_be(sa.sin_addr.s_addr).to_be_bytes()));
                }
                libc::AF_INET6 => {
                    let sa = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
                    out.push(IpAddr::from(sa.sin6_addr.s6_addr));
                }
                _ => {}
            }
        }
        cur = ifa.ifa_next;
    }
    // SAFETY: list came from getifaddrs.
    unsafe { libc::freeifaddrs(list) };
    out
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

/// Read a small text file without waiting on it (a FIFO in its place does not block) and only when it is a regular file. `Ok(None)` when it is
/// not there; `Err` when it is there but cannot be read whole within `max` bytes.
fn read_small(path: &Path, max: u64) -> Result<Option<String>, ()> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
        Ok(f) => f,
    };
    if !f.metadata().is_ok_and(|md| md.is_file()) {
        return Err(());
    }
    let mut s = String::new();
    match f.take(max + 1).read_to_string(&mut s) {
        Ok(n) if (n as u64) <= max => Ok(Some(s)),
        _ => Err(()),
    }
}

impl Rules {
    /// Read what the rule needs from the session of the actor. Without a home folder, the name of the user or the runtime folder nothing of a drag
    /// is given: the error is the reason, one of the texts of messages.rs.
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
        let user = user_name(
            passwd.as_ref().map(|p| p.1.clone()),
            std::env::var("USER").ok(),
        )?;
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
                match read_small(&file, 64 << 10) {
                    Ok(text) => Home {
                        mains: Mains::Listed(
                            main_folders_from(text.as_deref(), &path)
                                .into_iter()
                                .map(resolved)
                                .collect(),
                        ),
                        desktop: Some(resolved(desktop_from(text.as_deref(), &path))),
                        path,
                    },
                    Err(()) => Home {
                        mains: Mains::Unknown,
                        desktop: None,
                        path,
                    },
                }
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
        // The trees of shares and of documents, from the table of mounts (the folders are not touched: a stuck FUSE mount would block): a FUSE mount
        // of the user, of the type that its daemon makes. A plain folder with that name is not one.
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        let fuse = |dir: &Path| crate::view::fuse_mount(&mountinfo, dir, uid);
        let mut shares = Vec::new();
        for root in
            std::iter::once(runtime.join("gvfs")).chain(homes.iter().map(|h| h.path.join(".gvfs")))
        {
            if fuse(&root).is_some_and(|(t, _)| t == "fuse.gvfsd-fuse") {
                shares.push(Shares {
                    root,
                    kind: ShareKind::Gvfs,
                });
            }
        }
        if let Ok(rd) = std::fs::read_dir(&runtime) {
            for e in rd.flatten().take(4096) {
                if e.file_name().as_encoded_bytes().starts_with(b"kio-fuse-")
                    && fuse(&e.path()).is_some()
                {
                    shares.push(Shares {
                        root: e.path(),
                        kind: ShareKind::KioFuse,
                    });
                }
            }
        }
        let documents = fuse(&runtime.join("doc"))
            .filter(|(t, _)| t == "fuse.portal")
            .map(|(_, dev)| (runtime.join("doc"), dev));
        let mut wide = Vec::new();
        for w in WIDE.iter().map(PathBuf::from).chain([
            Path::new("/media").join(&user),
            Path::new("/run/media").join(&user),
        ]) {
            let r = resolved(w.clone());
            if r != w && r.as_path() != Path::new("/") {
                wide.push(r);
            }
            wide.push(w);
        }
        let local_addrs = interface_addresses();
        // A file that cannot be read gives no names.
        let text = |path: &str| {
            read_small(Path::new(path), 1 << 20)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        let local_names = names_of_here(
            host_name().as_deref(),
            &text("/etc/hosts"),
            &text("/etc/resolv.conf"),
            &local_addrs,
        );
        Ok(Rules {
            homes,
            runtime,
            run_user: PathBuf::from(format!("/run/user/{uid}")),
            shares,
            documents,
            program_data,
            path_dirs,
            wide,
            local_names,
            local_addrs,
            cache: Some(cache),
        })
    }

    /// A folder of the user in /tmp or /var/tmp that holds a socket (`ssh-XXXX`, `tmux-<uid>`): a folder of another program's sockets, part of
    /// the session; with write, the app could plant links in it. Read through the descriptor that was checked (`fd`, a folder); a folder that
    /// cannot be read, or holds more than 4096 entries, is refused too.
    pub fn socket_folder(&self, name: &str, real: &Path, fd: std::os::fd::RawFd) -> Option<String> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        if !(real.starts_with("/tmp") || real.starts_with("/var/tmp")) {
            return None;
        }
        let at = PathBuf::from(format!("/proc/self/fd/{fd}"));
        // SAFETY: getuid cannot fail.
        let mine = std::fs::metadata(&at).map(|md| md.uid() == unsafe { libc::getuid() });
        if matches!(mine, Ok(false)) {
            return None;
        }
        let refuse = match std::fs::read_dir(&at) {
            Err(_) => true,
            Ok(rd) => {
                let mut n = 0usize;
                let mut holds = false;
                for e in rd {
                    n += 1;
                    if n > 4096 {
                        holds = true;
                        break;
                    }
                    match e {
                        Ok(e) if e.file_type().is_ok_and(|t| !t.is_socket()) => {}
                        _ => {
                            holds = true;
                            break;
                        }
                    }
                }
                holds
            }
        };
        refuse.then(|| {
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

/// The value that `user-dirs.dirs` gives to `XDG_<key>_DIR`: `None` when no line names it, `Some(None)` when it names the home folder itself,
/// read as GLib reads it (spaces and tabs around `=`, the value between the first and the last quote; the last line wins, as in xdg-user-dirs).
fn named_dir(text: Option<&str>, key: &str, home: &Path) -> Option<Option<PathBuf>> {
    let mut found = None;
    for line in text?.lines() {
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
        found = Some(path.filter(|p| p.as_path() != home));
    }
    found
}

/// The desktop folder that the text of `user-dirs.dirs` names (the home folder itself when it names that), or `~/Desktop`.
fn desktop_from(text: Option<&str>, home: &Path) -> PathBuf {
    match named_dir(text, "DESKTOP", home) {
        Some(Some(p)) => p,
        Some(None) => home.to_path_buf(),
        None => home.join("Desktop"),
    }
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
    KEYS.iter()
        .filter_map(|(key, default)| match named_dir(text, key, home) {
            Some(p) => p,
            None => Some(home.join(default)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session as the table of 2026-12-21 describes it: home /home/u (Pictures under a localized name, Music on another disk, the data folder
    /// moved to ~/sync/data, ~/src/tools/bin on PATH), a second home /var/home/u, runtime folder /run/user/1000, a GVfs tree, a kio-fuse tree and
    /// the tree of documents, an atomic system (`/mnt` is `/var/mnt`), this machine named "box" with the address 192.168.1.20.
    fn rules() -> Rules {
        let home = PathBuf::from("/home/u");
        let mut wide: Vec<PathBuf> = WIDE.iter().map(PathBuf::from).collect();
        wide.extend(
            [
                "/media/u",
                "/run/media/u",
                "/var/mnt",
                "/var/opt",
                "/var/srv",
            ]
            .map(PathBuf::from),
        );
        Rules {
            homes: vec![
                Home {
                    path: home.clone(),
                    mains: Mains::Listed(vec![
                        home.join("Desktop"),
                        home.join("Bilder"),
                        home.join("Documents"),
                        PathBuf::from("/mnt/data/Music"),
                    ]),
                    desktop: Some(home.join("Desktop")),
                },
                Home {
                    path: PathBuf::from("/var/home/u"),
                    mains: Mains::Listed(vec![PathBuf::from("/var/home/u/Documents")]),
                    desktop: Some(PathBuf::from("/var/home/u/Desktop")),
                },
            ],
            runtime: PathBuf::from("/run/user/1000"),
            run_user: PathBuf::from("/run/user/1000"),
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
            documents: Some((PathBuf::from("/run/user/1000/doc"), 77)),
            program_data: vec![
                home.join("conf"),
                home.join("sync/data"),
                home.join(".cache"),
                home.join(".var/app"),
                home.join(".gnupg"),
            ],
            path_dirs: vec![
                home.join("bin"),
                home.join(".local/bin"),
                home.join("Applications"),
                home.join("src/tools/bin"),
            ],
            wide,
            local_names: names_of_here(Some("box.example.org"), "", "", &[]),
            local_addrs: vec!["192.168.1.20".parse().unwrap(), "fe80::1".parse().unwrap()],
            cache: Some(home.join(".cache")),
        }
    }

    /// The text for `p` (a folder when it ends with `/`), in English.
    fn why_in(r: &Rules, p: &str) -> Option<String> {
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

    fn why(p: &str) -> Option<String> {
        why_in(&rules(), p)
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
        given("/home/u/Bilder/2026/");
        given("/home/u/Documents/a.pdf");
        given("/home/u/src/x/");
        given("/mnt/data/Music/song.ogg");
        assert!(why("/home/u/Bilder/")
            .unwrap()
            .contains("your whole Bilder folder. Drag or paste only"));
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
        // A path that only starts with the same letters is not inside: /home/uu is not /home/u.
        given("/home/uu/Bilder/");
        given("/home/u2/bin/tool");
    }

    #[test]
    fn h1_a_folder_that_holds_a_protected_place_is_not_given_whole() {
        // A folder of programs on PATH, a moved folder of program data, a main folder on another disk, each below the top of the folder.
        assert!(why("/home/u/src/")
            .unwrap()
            .contains("cannot receive all of ~/src: it holds ~/src/tools/bin"));
        says("/home/u/src/tools/", "it holds ~/src/tools/bin");
        says("/home/u/sync/", "it holds ~/sync/data");
        says("/mnt/data/", "it holds /mnt/data/Music");
        // What holds no protected place passes, files of those folders too.
        given("/home/u/src/x/");
        given("/home/u/src/tools/README");
        given("/home/u/sync/notes/");
        given("/mnt/disk/");
    }

    #[test]
    fn rows_of_hidden_names_program_data_and_programs() {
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
        // P2, rows 9 and 11: where programs keep settings and data, wherever it is (here moved to the visible ~/conf and ~/sync/data).
        for p in [
            "/home/u/conf/app/token",
            "/home/u/conf/",
            "/home/u/sync/data/x",
            "/home/u/.var/app/org.x.Y/Documents/a.odt",
        ] {
            says(p, "programs keep their settings and data there");
        }
        // Row 33 and H2: folders of programs on PATH, files inside them too, and the launchers directly on the desktop.
        for p in [
            "/home/u/bin/",
            "/home/u/bin/tool",
            "/home/u/src/tools/bin/run.sh",
            "/home/u/.local/bin/x",
            "/home/u/Applications/x.AppImage",
            "/home/u/Desktop/app.desktop",
            "/var/home/u/Desktop/app.desktop",
        ] {
            says(p, "it is in a folder of programs that your system runs");
        }
        given("/home/u/Desktop/notes.txt");
        given("/home/u/Desktop/sub/app.desktop");
        given("/home/u/Documents/app.desktop");
        given("/home/u/Desktop/odd.desktop/");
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
        // Rows 17, 22, 32: folders that hold far more than a task needs, as a whole, also as they are on an atomic system; their files pass.
        for p in [
            "/tmp/",
            "/var/tmp/",
            "/media/",
            "/media/u/",
            "/run/media/",
            "/run/media/u/",
            "/mnt/",
            "/var/mnt/",
            "/var/opt/",
            "/var/srv/",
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
            "/var/mnt/disk/",
            "/data/",
            "/etc/os-release",
            "/usr/share/backgrounds/a.png",
            "/var/log/syslog",
        ] {
            given(p);
        }
    }

    #[test]
    fn row_29_the_runtime_folder_elsewhere_and_run_user_both_count() {
        let mut r = rules();
        r.runtime = PathBuf::from("/srv/rt/1000");
        for p in [
            "/srv/rt/1000/bus",
            "/run/user/1000/keyring/control",
            "/run/user/1000/",
        ] {
            assert!(
                why_in(&r, p).is_some_and(|w| w.contains("part of the system")),
                "{p}"
            );
        }
    }

    #[test]
    fn rows_of_shares_of_other_machines() {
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
        // kio-fuse: `<protocol>/<host>`, and for SMB `smb/<host>/<share>`, is the root of a share.
        says("/run/user/1000/kio-fuse-AbCdEf/", "part of the system");
        says("/run/user/1000/kio-fuse-AbCdEf/sftp/nas/", "far more");
        says("/run/user/1000/kio-fuse-AbCdEf/smb/nas/", "far more");
        says("/run/user/1000/kio-fuse-AbCdEf/smb/nas/share/", "far more");
        given("/run/user/1000/kio-fuse-AbCdEf/smb/nas/share/a.txt");
        // Another machine is not mapped: its /home/u is not this one.
        given("/run/user/1000/gvfs/sftp:host=nas/home/u/");
        given("/run/user/1000/kio-fuse-AbCdEf/sftp/nas/home/u/");
        given("/run/user/1000/gvfs/sftp:host=boxer/home/u/");
    }

    #[test]
    fn a_share_of_this_machine_is_refused_with_all_it_holds() {
        // Its names and addresses: localhost, the host name and its full name, an address of an interface, loopback and unspecified addresses
        // also in the short forms, IPv6 as GVfs escapes it in the name of the mount; as any user, on any port.
        for host in [
            "localhost",
            "LocalHost.",
            "x.localhost",
            "box",
            "box.example.org",
            "192.168.1.20",
            "127.0.0.1",
            "127.1",
            "2130706433",
            "0x7f.1",
            "0177.0.0.1",
            "0.0.0.0",
            "0",
            "%5B%3A%3A1%5D",
            "%3A%3A1",
            "%3A%3Affff%3A127.0.0.1",
            "%5Bfe80%3A%3A1%5D",
        ] {
            for user in ["", ",user=u", ",user=root", ",port=2222"] {
                for path in ["/", "/home/u/", "/home/u/Documents/a.pdf", "/home/u/src/x/"] {
                    says(
                        &format!("/run/user/1000/gvfs/sftp:host={host}{user}{path}"),
                        "it is on a network share of this same computer",
                    );
                }
            }
        }
        // Through kio-fuse: `sftp/[user@]host[:port]/...`, and `file/...`.
        for p in [
            "sftp/localhost/home/u/Documents/a.pdf",
            "sftp/u@localhost:22/home/u/Documents/a.pdf",
            "sftp/root@box/etc/hosts",
            "sftp/[::1]:22/home/u/Documents/",
            "fish/127.1/home/u/a.txt",
            "file/home/u/Documents/a.pdf",
        ] {
            says(
                &format!("/run/user/1000/kio-fuse-AbCdEf/{p}"),
                "it is on a network share of this same computer",
            );
        }
        // This machine as an administrator is part of the system.
        for p in [
            "/run/user/1000/gvfs/admin/etc/hosts",
            "/run/user/1000/gvfs/admin/",
            "/run/user/1000/kio-fuse-AbCdEf/admin/etc/hosts",
        ] {
            says(p, "part of the system");
        }
        // Other machines whose name or address only looks like this one.
        for host in [
            "boxer",
            "box.other.org",
            "localhost.other.org",
            "localhosts",
            "notlocalhost",
            "192.168.1.2",
            "128.1",
            "nas",
        ] {
            given(&format!("/run/user/1000/gvfs/sftp:host={host}/srv/a.txt"));
        }
    }

    #[test]
    fn the_names_of_this_machine_are_whole_names() {
        let addrs: Vec<IpAddr> = vec!["192.168.1.20".parse().unwrap()];
        let hosts = "127.0.1.1 Web.corp.test web # web.comment.test\n192.168.1.20\tlan-name\n192.168.1.2 other\n::1 six\nbad line\n";
        let resolv =
            "nameserver 127.0.0.53\nsearch old.test\n# search no.test\nsearch lan. . corp.test\n";
        let here = |host: Option<&str>, name: &str| {
            let mut r = rules();
            r.local_names = names_of_here(host, hosts, resolv, &addrs);
            r.local_addrs.clear();
            r.is_here(name)
        };
        // A full host name: itself, its short form and that form in mDNS; the search domains are not joined to it.
        for n in ["www.example.org", "WWW.Example.org.", "www", "www.local"] {
            assert!(here(Some("www.example.org"), n), "{n}");
        }
        for n in [
            "www.other.org",
            "www.lan",
            "www.example.org.other.org",
            "example.org",
        ] {
            assert!(!here(Some("www.example.org"), n), "{n}");
        }
        // A short one: also in the search domains of the last line, and no other domain.
        for n in ["www", "www.lan", "www.corp.test", "www.local"] {
            assert!(here(Some("www"), n), "{n}");
        }
        for n in ["www.other.org", "www.old.test", "www.no.test", "www."] {
            assert_eq!(here(Some("www"), n), n == "www.", "{n}");
        }
        // The names of /etc/hosts for an address of this machine, and the loopback names, also without a host name.
        for n in [
            "web.corp.test",
            "web",
            "lan-name",
            "six",
            "localhost",
            "localhost.localdomain",
        ] {
            assert!(here(None, n), "{n}");
        }
        for n in [
            "other",
            "web.comment.test",
            "localhost.other.org",
            "line",
            "",
        ] {
            assert!(!here(None, n), "{n}");
        }
    }

    #[test]
    fn a_missing_user_name_has_its_own_reason() {
        let s = |t: &str| Some(t.to_string());
        assert_eq!(user_name(s("ann"), s("bob")).as_deref(), Ok("ann"));
        assert_eq!(user_name(None, s("bob")).as_deref(), Ok("bob"));
        for (p, e) in [(None, None), (s(""), None), (None, s(""))] {
            assert_eq!(user_name(p, e), Err(m::DROP_WHY_USER));
        }
        assert_eq!(m::DROP_WHY_USER, "Panpak cannot find your user name");
    }

    #[test]
    fn an_address_in_a_short_form_is_read_as_inet_aton_does() {
        let v4 = |s: &str| short_ipv4(s).map(|a| a.to_string());
        assert_eq!(v4("127.1").as_deref(), Some("127.0.0.1"));
        assert_eq!(v4("2130706433").as_deref(), Some("127.0.0.1"));
        assert_eq!(v4("0x7f.0.1").as_deref(), Some("127.0.0.1"));
        assert_eq!(v4("0177.0.0.01").as_deref(), Some("127.0.0.1"));
        assert_eq!(v4("10.0.300").as_deref(), Some("10.0.1.44"));
        for bad in [
            "",
            ".",
            "127.",
            "256.1",
            "1.2.3.256",
            "1.2.3.4.5",
            "0x",
            "08",
            "+1",
            "4294967296",
            "nas",
        ] {
            assert_eq!(v4(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_plain_folder_named_gvfs_is_not_a_tree_of_shares() {
        let mut r = rules();
        r.shares.clear();
        assert!(why_in(&r, "/run/user/1000/gvfs/sftp:host=nas/a.txt")
            .unwrap()
            .contains("part of the system"));
    }

    #[test]
    fn only_nodes_below_a_document_are_documents() {
        let r = rules();
        for p in [
            "/run/user/1000/doc/4f2a/x.pdf",
            "/run/user/1000/doc/4f2a/folder/a.txt",
            "/run/user/1000/doc/by-app/org.x.Y/4f2a/x.pdf",
        ] {
            assert!(r.document_node(Path::new(p)), "{p}");
        }
        for p in [
            "/run/user/1000/doc",
            "/run/user/1000/doc/4f2a",
            "/run/user/1000/doc/by-app",
            "/run/user/1000/doc/by-app/org.x.Y",
            "/run/user/1000/doc/by-app/org.x.Y/4f2a",
            "/run/user/1000/other/4f2a/x.pdf",
        ] {
            assert!(!r.document_node(Path::new(p)), "{p}");
        }
        let mut none = rules();
        none.documents = None;
        assert!(!none.document_node(Path::new("/run/user/1000/doc/4f2a/x.pdf")));
    }

    #[test]
    fn an_unreadable_user_dirs_counts_every_folder_directly_in_the_home() {
        let mut r = rules();
        r.homes[0].mains = Mains::Unknown;
        assert!(why_in(&r, "/home/u/Fotos/")
            .unwrap()
            .contains("your whole Fotos folder"));
        assert_eq!(why_in(&r, "/home/u/Fotos/a.png"), None);
        assert_eq!(why_in(&r, "/home/u/Fotos/2026/"), None);
        // The desktop folder is not known either: a launcher in any folder directly in the home, or in the home itself, is refused.
        r.homes[0].desktop = None;
        for p in ["/home/u/Schreibtisch/app.desktop", "/home/u/app.desktop"] {
            assert!(
                why_in(&r, p).unwrap().contains("a folder of programs"),
                "{p}"
            );
        }
        assert_eq!(why_in(&r, "/home/u/Fotos/2026/app.desktop"), None);
        assert_eq!(why_in(&r, "/home/u/notes.txt"), None);
    }

    #[test]
    fn the_main_folders_come_from_user_dirs_or_the_default_names() {
        let home = Path::new("/home/u");
        let names = |t: Option<&str>| -> Vec<String> {
            main_folders_from(t, home)
                .iter()
                .map(|p| p.display().to_string())
                .collect()
        };
        // No file: the six default names.
        assert_eq!(
            names(None),
            [
                "/home/u/Desktop",
                "/home/u/Documents",
                "/home/u/Downloads",
                "/home/u/Music",
                "/home/u/Pictures",
                "/home/u/Videos"
            ]
        );
        // The localized names of a file as xdg-user-dirs writes it (German), with a key that is not a main folder and is not taken.
        let de = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n\
                  XDG_TEMPLATES_DIR=\"$HOME/Vorlagen\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\nXDG_MUSIC_DIR=\"$HOME/Musik\"\n\
                  XDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_VIDEOS_DIR=\"$HOME/Videos\"\n";
        assert_eq!(
            names(Some(de)),
            [
                "/home/u/Schreibtisch",
                "/home/u/Dokumente",
                "/home/u/Downloads",
                "/home/u/Musik",
                "/home/u/Bilder",
                "/home/u/Videos"
            ]
        );
        // Spaces around `=`, as GLib reads them.
        assert!(names(Some("XDG_PICTURES_DIR = \"$HOME/Fotos\"\n"))
            .contains(&"/home/u/Fotos".to_string()));
        // A folder outside the home counts (this reading only refuses); one pointed at the home is left out; a line not understood is skipped and
        // the default name stays; the last line of a key wins.
        let odd = "XDG_PICTURES_DIR=\"/data/Pictures\"\nXDG_DESKTOP_DIR=\"$HOME/\"\nXDG_MUSIC_DIR=Music\nXDG_VIDEOS_DIR=\"$HOME/V1\"\nXDG_VIDEOS_DIR=\"$HOME/V2\"\n";
        let got = names(Some(odd));
        assert!(
            got.contains(&"/data/Pictures".to_string())
                && !got.contains(&"/home/u/Pictures".to_string()),
            "{got:?}"
        );
        assert!(
            !got.iter().any(|p| p == "/home/u" || p == "/home/u/Desktop"),
            "{got:?}"
        );
        assert!(
            got.contains(&"/home/u/Music".to_string())
                && got.contains(&"/home/u/V2".to_string())
                && !got.contains(&"/home/u/V1".to_string()),
            "{got:?}"
        );
        // The desktop folder, for its launchers: named, the home itself, or the default.
        assert_eq!(desktop_from(Some(de), home), home.join("Schreibtisch"));
        assert_eq!(desktop_from(Some(odd), home), home);
        assert_eq!(desktop_from(None, home), home.join("Desktop"));
    }

    #[test]
    fn a_name_of_a_mount_is_decoded_as_gvfs_escapes_it() {
        assert_eq!(unescape_uri("%5B%3A%3A1%5D").as_deref(), Some("[::1]"));
        assert_eq!(unescape_uri("plain").as_deref(), Some("plain"));
        assert_eq!(unescape_uri("bad%zz"), None);
        assert_eq!(unescape_uri("cut%4"), Some("cut%4".into()));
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
        assert!(r.local_names.iter().any(|h| h == "localhost"));
        assert!(r.wide.iter().any(|w| w == Path::new("/tmp")));
        assert_eq!(
            Rules::for_session(Path::new("/no/such/runtime/folder")).err(),
            Some(m::DROP_WHY_SESSION)
        );
    }

    #[test]
    fn a_fifo_in_place_of_user_dirs_does_not_block() {
        let tmp = std::env::temp_dir().join(format!("panpak-droprule-fifo-{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let c = std::ffi::CString::new(tmp.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(read_small(&tmp, 64 << 10), Err(()));
        assert_eq!(
            read_small(Path::new("/no/such/user-dirs.dirs"), 64 << 10),
            Ok(None)
        );
        std::fs::remove_file(&tmp).unwrap();
    }
}
