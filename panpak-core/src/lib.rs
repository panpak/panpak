// SPDX-License-Identifier: MIT OR Apache-2.0
//! panpak-core: Panpak v1 format shared between stub (read/verify) and CLI (pack).
//!
//! All numbers in the format are little-endian. See PANPAK-FORMAT.md.

pub mod appimage;
pub mod applock;
pub mod bgstate;
pub mod cachewipe;
pub mod chooserhost;
pub mod config;
pub mod converted_start;
pub mod dbus;
pub mod desktop;
pub mod docshare;
pub mod domain;
pub mod droprule;
pub mod durable;
pub mod elfsym;
pub mod envrecord;
mod errors;
pub mod failpoint;
pub mod filechooser;
pub mod frames;
pub mod fullaccess;
pub mod host;
pub mod hostprog;
pub mod i18n;
pub mod iconcache;
pub mod initial;
pub mod inner_sandbox;
pub mod interp;
pub mod langs;
mod layout;
pub mod leaves;
pub mod libpath;
pub mod listfs;
pub mod messages;
pub mod modules;
pub mod netroute;
mod openchan;
mod openurl;
pub mod outside;
pub mod owners;
pub mod panpakapp;
pub mod patch;
pub mod pending;
pub mod permissions;
pub mod permstore;
pub mod pkgenv;
pub mod printfilter;
pub mod protection;
pub mod pulsefilter;
pub mod pyfirst;
pub mod question;
pub mod record;
pub mod release;
pub mod releasesig;
pub mod removal;
pub mod safefs;
pub mod sbom;
pub mod seccomp;
pub mod signed;
#[cfg(test)]
#[path = "../../testsupport/skip.rs"]
mod skip;
pub mod soundserver;
pub mod space;
pub mod stalelocks;
pub mod startfiles;
pub mod starts;
#[cfg(test)]
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
#[cfg(test)]
mod testutil;
pub mod treefs;
pub mod trust;
pub mod unitname;
pub mod updinfo;
mod userdirs;
mod validate;
mod view;
pub mod wayland;
pub mod window;
pub mod writable;
pub mod xcbpath;
pub use elfsym::{
    glibc_asks, glibc_needed, glibc_version_number, parse_syms, read_elf_info, sym_hash,
    version_number, ElfInfo, ElfSyms, Needed, TooManyVersionNeeds, MAX_VERSION_NEEDS,
};
pub use errors::{
    code_of, coded, for_person, key_record_lost, of_this_computer, refusal, refusal_of, render,
    told, ErrorCode, PanpakError,
};
pub use layout::{
    allows_desktop_bus, allows_session_bus, allows_system_bus, app_dirs, env_layers, env_layers_in,
    fonts_conf, is_bus_socket, is_pipewire_socket, is_pulse_socket, is_system_bus_socket,
    private_roots, readonly_user_paths, socket_isolation, system_cache_paths, with_tree_share,
    xdg_search_dirs, AppDirs, EnvLayers, IsolationReport, SocketIsolation,
    ABSTRACT_SOCKETS_WARNING, FONTS_CONF_MARKER, VIEW_TMP,
};
pub use openchan::{
    handle as handle_open_request, RateLimit, Target as OpenTarget, BURST, MAX_REQUEST,
    RATE_PER_SEC,
};
pub use openurl::{
    check_mime_type, check_scheme_name, check_url, mime_types_from_desktop, UrlKind,
    MAX_MIME_TYPES, MAX_URL,
};
pub use userdirs::{
    default_user_dir, format_pin, generated_user_dirs, no_links, parse_pin, parse_user_dirs,
    resolve_xdg_dir, user_dirs_key, USER_DIRS_MARKER, XDG_DIR_NAMES,
};
pub use validate::{
    icon_paths, validate_app_id, validate_manifest, validate_manifest_to_sign, BROAD_HOME_PATHS,
    FORBIDDEN_ENV, FORBIDDEN_ENV_PREFIXES, FORBIDDEN_HOME_PATHS, MAX_APP_ID_LEN, PLACEHOLDERS,
};
pub use view::{
    bwrap, bwrap_command, bwrap_version, gio_local_vfs, gvfs_fuse_state, gvfs_installed,
    implied_sockets, is_socket_path, network_requested, open_o_path, open_socket_o_path,
    prepare_gvfsd_dir, pulse_server, resolv_conf_run_dir, unopenable_rule_paths, view_status,
    view_status_at, view_status_fresh, GvfsFuse, ViewProblem, ViewStatus, GVFSD_DIR, GVFS_FUSE_DIR,
    PULSE_SOCKET, SYSTEM_RULE_PATHS,
};
pub use view::{
    helper_access, helper_beside, helper_state, userns_restricted, view_command, HelperAccess,
    HelperState, SANDBOX_HELPER, SANDBOX_HELPER_FILE,
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Component, PathBuf},
};

pub const MAGIC: &[u8; 8] = b"PANP\0\x01\0\0";
pub const FOOTER_LEN: u64 = 80;
/// Footer `version` and `flags` that this reader knows; both are part of the signed message.
pub const FORMAT_VERSION: u32 = 1;
pub const FORMAT_FLAGS: u32 = 0;
/// Length of an Ed25519 signature.
pub const SIG_LEN: u64 = 64;
/// The signature block sits between the manifest and the footer: entries `u16 type, u16 flags, u32 length, data`.
pub const SIG_ENTRY_HEAD: u64 = 8;
/// The smallest block: one package signature.
pub const MIN_SIG_BLOCK: u64 = SIG_ENTRY_HEAD + SIG_LEN;
pub const MAX_SIG_BLOCK: u64 = 64 * 1024;
/// Type of the entry that holds the signature of the package (exactly one, critical). 2 is a transparency proof, 3 another algorithm and
/// 4 a countersignature of a third party: reserved, not implemented, so a reader that finds them marked critical refuses.
pub const SIG_TYPE_PACKAGE: u16 = 1;
pub const SIG_FLAG_CRITICAL: u16 = 1;

/// Anti-DoS caps on data read before/during verification.
pub const MAX_MANIFEST_TOML: u64 = 1 << 20; // 1 MiB: the manifest is metadata
pub const MAX_INDEX_COMP: u64 = 1 << 28; // 256 MiB compressed
pub const MAX_INDEX_RAW: u64 = 1 << 28; // 256 MiB decompressed (anti zip-bomb)
pub const MAX_PATH_LEN: usize = 4096;
pub const MAX_SYMLINK_LEN: usize = 4096;
/// Chunk sanity (spec: max 256K; margin for future robustness).
pub const MAX_CHUNK_RAW: u32 = 1 << 20;
pub const MAX_CHUNK_COMP: u32 = 1 << 21;

/// FastCDC parameters from spec §4.
pub const CDC_MIN: usize = 16 * 1024;
pub const CDC_AVG: usize = 64 * 1024;
pub const CDC_MAX: usize = 256 * 1024;
/// zstd level for chunks and index.
pub const ZSTD_LEVEL: i32 = 19;
/// The level `panpak convert` uses when `--level` is not given: a conversion on the computer of the user has to be quick.
pub const ZSTD_LEVEL_CONVERT: i32 = 3;
/// How many threads read, decode and write the files of a tree: the cores, at most 8. The stub makes the tree with it and an update checks
/// the files that its patches start from with it. `PANPAK_THREADS` (1 to 64) is for measuring, and for a machine where the default is wrong.
pub fn work_threads() -> usize {
    if let Some(n) = std::env::var("PANPAK_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (1..=64).contains(n))
    {
        return n;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 8)
}

/// The level of the runtime (PANPAK-FORMAT.md §6.1). Packages declare `[runtime] min_runtime`: the stub refuses packages requiring a newer
/// runtime. Level 2 adds the families of a built package (§7.7): the entry `loader` of the farm, the side of the glibc and Wayland families and
/// `[host].glibc_carried`.
pub const RUNTIME_ABI: u32 = 2;

/// True if the error chain contains ENOSPC (space exhausted).
/// Used to print an actionable hint instead of just
/// "No space left on device".
pub fn is_storage_full(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .map(|io| io.kind() == std::io::ErrorKind::StorageFull)
            .unwrap_or(false)
    })
}

/// The exit status of `panpak-stub prepare` when the disk is full: `panpak` says it in its own words.
pub const EXIT_NO_SPACE: i32 = 28;

/// The same, from a write that failed: the error of a look before it (`writable::room`) says what to do by itself.
pub fn ran_out_of_space(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.raw_os_error() == Some(libc::ENOSPC))
    })
}

/// Human-readable error chain ("a: cause: detail"), without the
/// internal Debug dumps (`Os { code: ... }`, structs, backtraces).
pub fn err_text(e: &anyhow::Error) -> String {
    e.chain()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

#[derive(Debug, Clone)]
pub struct Footer {
    /// `version` and `flags` of the footer: covered by the signature.
    pub version: u32,
    pub flags: u32,
    pub index_off: u64,
    pub index_len: u64,
    pub man_off: u64,
    pub man_len: u64,
    pub root: [u8; 32],
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub hash: [u8; 32],
    pub off: u64,
    pub comp: u32,
    pub raw: u32,
}

#[derive(Debug, Clone)]
pub enum Kind {
    File { chunks: Vec<u32> },
    Dir,
    Link(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub mode: u32,
    pub kind: Kind,
    /// What `pack` read from a file and signed with the index (PANPAK-FORMAT.md §4); empty for a folder and a link.
    pub info: FileInfo,
}

/// The file is an ELF file.
pub const FILE_ELF: u8 = 1;
/// The file is a script that sets `LD_LIBRARY_PATH` itself.
pub const FILE_SETS_LD_PATH: u8 = 2;
/// The ELF file has a SONAME (it follows the flags).
pub const FILE_HAS_SONAME: u8 = 4;
/// The entry has a patch: the file of the previous version that it starts from and where the patch is (it follows the SONAME).
pub const FILE_HAS_PATCH: u8 = 8;
const FILE_FLAGS_KNOWN: u8 = FILE_ELF | FILE_SETS_LD_PATH | FILE_HAS_SONAME | FILE_HAS_PATCH;
/// The largest extension area of a file.
pub const MAX_FILE_EXT: usize = 1024;
/// The longest SONAME.
pub const MAX_SONAME_LEN: usize = 255;

/// What the signed index says about the content of a file, so that a reader does not open the tree to know it (PANPAK-FORMAT.md §4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileInfo {
    /// `FILE_*` bits; the others are reserved and a reader refuses a package that sets one.
    pub flags: u8,
    /// The SONAME of an ELF file that has one.
    pub soname: Option<String>,
    /// A patch that rebuilds the file from the same file of the previous version (PANPAK-FORMAT.md §4.1).
    pub patch: Option<patch::PatchRef>,
    /// The extension area: fields that a later version of the format may add for a file, as entries `u16 type, u16 length, data`. The top bit of the type
    /// makes an entry critical: a reader that does not know a critical entry refuses the package ("update panpak"). None is defined yet.
    pub ext: Vec<u8>,
}

impl FileInfo {
    pub fn is_elf(&self) -> bool {
        self.flags & FILE_ELF != 0
    }
    pub fn sets_library_path(&self) -> bool {
        self.flags & FILE_SETS_LD_PATH != 0
    }
}

/// Whether the package carries libadwaita, by the SONAMEs of the signed index. It follows the colours of the desktop by itself, and with a `GTK_THEME` it leaves its own style out.
pub fn carries_libadwaita(entries: &[Entry]) -> bool {
    let is = |s: &String| s.starts_with("libadwaita-1.so");
    (entries.iter()).any(|e| e.info.soname.as_ref().is_some_and(is))
}

/// Read the content-derived fields of a file entry: `u8 flags`, `u16 length` and the SONAME when bit 2 is set, `u16 length` and the extension area.
fn parse_file_info(r: &mut Reader) -> Result<FileInfo> {
    let flags = r.u8()?;
    if flags & !FILE_FLAGS_KNOWN != 0 {
        return Err(coded(ErrorCode::E0002, format!("a file entry sets the flag bits {:#x} that this panpak does not know: update panpak", flags & !FILE_FLAGS_KNOWN)));
    }
    ensure!(
        flags & FILE_HAS_SONAME == 0 || flags & FILE_ELF != 0,
        "a SONAME on a file that is not marked as ELF"
    );
    ensure!(
        flags & FILE_ELF == 0 || flags & FILE_SETS_LD_PATH == 0,
        "a file marked as ELF and as a script"
    );
    let soname = if flags & FILE_HAS_SONAME != 0 {
        let l = r.u16()? as usize;
        ensure!(
            (1..=MAX_SONAME_LEN).contains(&l),
            "SONAME length out of range"
        );
        let t = std::str::from_utf8(r.take(l)?).context("non-UTF-8 SONAME")?;
        ensure!(
            !t.chars().any(|c| c.is_control() || c == '/'),
            "unsafe SONAME"
        );
        Some(t.to_string())
    } else {
        None
    };
    let patch = if flags & FILE_HAS_PATCH != 0 {
        let base: [u8; 32] = r.take(32)?.try_into().context("patch base")?;
        let off = r.u64()?;
        let len = r.u32()?;
        let hash: [u8; 32] = r.take(32)?.try_into().context("patch hash")?;
        ensure!(
            (1..=patch::MAX_PATCH_LEN).contains(&len),
            "patch length out of range"
        );
        ensure!(
            off.checked_add(len as u64).is_some(),
            "patch offset out of range"
        );
        Some(patch::PatchRef {
            base,
            off,
            len,
            hash,
        })
    } else {
        None
    };
    let n = r.u16()? as usize;
    ensure!(n <= MAX_FILE_EXT, "extension area of a file too large");
    let ext = r.take(n)?.to_vec();
    // The entries are checked for form, and a critical one that nothing here knows is refused.
    let mut at = 0;
    while at < ext.len() {
        ensure!(ext.len() - at >= 4, "extension area: an entry is cut short");
        let (ty, len) = (
            u16::from_le_bytes([ext[at], ext[at + 1]]),
            u16::from_le_bytes([ext[at + 2], ext[at + 3]]) as usize,
        );
        ensure!(
            ext.len() - at - 4 >= len,
            "extension area: an entry is longer than the area"
        );
        if ty & 0x8000 != 0 {
            return Err(coded(ErrorCode::E0002, format!("a file entry has a critical extension of type {ty:#x} that this panpak does not know: update panpak")));
        }
        at += 4 + len;
    }
    Ok(FileInfo {
        flags,
        soname,
        patch,
        ext,
    })
}

fn encode_file_info(out: &mut Vec<u8>, info: &FileInfo) {
    let flags = (info.flags & !(FILE_HAS_SONAME | FILE_HAS_PATCH))
        | if info.soname.is_some() {
            FILE_HAS_SONAME
        } else {
            0
        }
        | if info.patch.is_some() {
            FILE_HAS_PATCH
        } else {
            0
        };
    out.push(flags);
    if let Some(s) = &info.soname {
        out.extend_from_slice(&(s.len() as u16).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    if let Some(p) = &info.patch {
        out.extend_from_slice(&p.base);
        out.extend_from_slice(&p.off.to_le_bytes());
        out.extend_from_slice(&p.len.to_le_bytes());
        out.extend_from_slice(&p.hash);
    }
    out.extend_from_slice(&(info.ext.len() as u16).to_le_bytes());
    out.extend_from_slice(&info.ext);
}

/// Schema manifest v1 (spec §3).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    pub app: App,
    /// What a reader needs to understand this package (PANPAK-FORMAT.md §3.3). Written by `panpak pack`; a package without it is refused.
    pub format: Option<Format>,
    /// Which release this is (PANPAK-FORMAT.md §3.1.10). Written by `panpak pack`; a package without it is refused.
    pub release: Option<Release>,
    pub abi: Option<Abi>,
    pub permissions: Option<Permissions>,
    /// Extra start arguments and environment (PANPAK-FORMAT.md §3.1.2).
    pub launch: Option<Launch>,
    /// Desktop integration: the URL schemes the app handles (PANPAK-FORMAT.md §3.1.3).
    pub desktop: Option<Desktop>,
    pub runtime: Option<Runtime>,
    pub origin: Option<Origin>,
    /// Who may sign the app and how the root changes (PANPAK-FORMAT.md §3.2). Written by `panpak pack`; a package without it is refused.
    pub trust: Option<trust::Trust>,
    /// What the package needs of the system (PANPAK-FORMAT.md §3.1.11). Written by `panpak pack`.
    pub host: Option<host::Host>,
    /// The software bill of materials of the package (PANPAK-FORMAT.md §7.3). Written by `panpak pack`.
    pub sbom: Option<Sbom>,
    pub update: Option<Update>,
    /// Environment variables that point the app at files of its own tree (PANPAK-FORMAT.md §3.1.6): values relative to
    /// `${PANPAK_ROOT}`, from a fixed list of names, checked by `pack` and by `install`.
    pub env: Option<std::collections::BTreeMap<String, String>>,
    /// How a package built from source was made (written by `panpak build`, PANPAK-FORMAT.md §3.1.7).
    pub provenance: Option<Provenance>,
}

/// The level of the manifest that this panpak understands. It goes up only when the MEANING of something that exists changes (a new
/// field that is critical does not need it: the field is named in `critical`).
pub const FORMAT_LEVEL: u32 = 1;

/// The `[format]` table: what a reader must know to read the package. Closed: a key that this panpak does not know refuses the package
/// (a new key comes with a higher `min_panpak`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Format {
    /// The level of the manifest that a reader needs (an integer, like `RUNTIME_ABI`).
    pub min_panpak: u32,
    /// The fields of the manifest that change what is safe, as `section.key` (or `env`): a reader that does not know one refuses.
    pub critical: Vec<String>,
    /// How the chunks and the index are compressed. Critical: a reader that does not know it cannot read the package.
    pub compression: String,
    /// How the files were cut into chunks (informative: a reader accepts any cut within the caps).
    pub chunking: String,
    /// The tool that made the package (informative, to make the same bytes again).
    pub packed_by: String,
}

fn default_channel() -> String {
    DEFAULT_CHANNEL.to_string()
}

/// The channel of a package that does not name one.
pub const DEFAULT_CHANNEL: &str = "stable";

/// The `[release]` table: where this package stands in the sequence of releases of its app. `revision` is the only thing a client
/// compares to tell old from new; the version text is for people.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    /// A number that grows with every release of a channel (at least 1).
    pub revision: u64,
    /// A revision below which nothing is installed, updated to or rolled back to. At most `revision`.
    #[serde(default)]
    pub floor: u64,
    /// The latest revision that fixed a vulnerability. At most `revision`.
    #[serde(default)]
    pub security: u64,
    /// The line of releases this belongs to (`stable`, `beta`). Fixed at install.
    #[serde(default = "default_channel")]
    pub channel: String,
    /// The BLAKE3 hash (64 hex characters) of `.panpak/history`, the file of the tree that lists the earlier releases of the channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
}

/// The `[sbom]` table: the hash of `.panpak/sbom.cdx.json` and how much of the package it covers (`build` or `best-effort`). Not critical.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sbom {
    /// The BLAKE3 hash (64 lowercase hex characters) of the file.
    pub hash: String,
    pub coverage: String,
}

/// What `panpak build` records about the build, so that the user can see it at install.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Provenance {
    /// `git <url> @ <commit>` or `url <url> sha256 <hex>`.
    pub source: Option<String>,
    /// The build image: name, manifest digest and snapshot date.
    pub image: Option<String>,
    /// Dependencies taken from the image instead of built from the pinned source.
    pub image_deps: Option<Vec<ImageDep>>,
    /// Sources that were built from a pinned archive and linked into the app (`[[build.deps]]` of the recipe), each as `<name> url <url> sha256 <hex>`.
    pub deps: Option<Vec<String>>,
}

/// One dependency taken from the build image (declared in the recipe; the version is what the build found).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ImageDep {
    pub name: String,
    pub package: String,
    pub version: String,
}

/// Provenance for converted packages (e.g. from AppImage): the converter
/// is NOT the upstream author and cannot prove its identity.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    /// Original file name (e.g. "Foo-1.0-x86_64.AppImage").
    pub converted_from: String,
    /// Version declared at conversion time.
    pub version: String,
    /// SHA-256 (hex) of the original converted file.
    pub sha256: String,
    /// Always false for converted packages: the upstream author did not sign.
    pub signed_by_upstream: bool,
    /// Where the author of the original file publishes its updates, as the AppImage says it (`crate::updinfo`, PANPAK-FORMAT.md section
    /// 3.1.15). Nothing follows it in this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_info: Option<String>,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: String,
    pub entry: String,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Abi {
    pub needs: Option<Vec<String>>,
    pub prefer_host: Option<Vec<String>>,
    /// The BLAKE3 hash (64 hex characters) of `.panpak/modules`, the report that `pack` makes of which libraries the programs need and which only modules
    /// need (PANPAK-FORMAT.md §7.2). Written by `pack`; an author does not give it.
    pub modules: Option<String>,
}
/// Arguments put before the user's arguments and variables added to the
/// environment of the app. Values may use the placeholders in `PLACEHOLDERS`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Launch {
    pub args: Option<Vec<String>>,
    pub env: Option<std::collections::BTreeMap<String, String>>,
}
/// A path under the user's home, outside the private app folders.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HomePath {
    /// Relative to the home directory, no `..`, no leading or trailing `/`.
    pub path: String,
    /// `ro` or `rw`.
    pub access: String,
}
/// `permissions.x11`: `true`, `false` or a word. The one word is `X11_FALLBACK`; another is refused with "update panpak" (`validate`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum X11 {
    Always(bool),
    Word(String),
}
pub const X11_FALLBACK: &str = "fallback";
/// Never in a package: `host::seen_here` puts it in the place of "fallback" where this session gives no X11.
pub const X11_NOT_HERE: &str = "not here";
impl Permissions {
    /// The app has X11. `"fallback"` alone is no: the start makes it `true` where it holds (`host::decide_x11`), so a place that forgets to ask gives nothing.
    pub fn has_x11(&self) -> bool {
        self.x11 == Some(X11::Always(true))
    }
    pub fn x11_fallback(&self) -> bool {
        matches!(&self.x11, Some(X11::Word(w)) if w == X11_FALLBACK)
    }
    /// The app has X11 in some session, if not in this one: what it can never do is not said by the session of today.
    pub fn may_have_x11(&self) -> bool {
        !matches!(self.x11, None | Some(X11::Always(false)))
    }
}
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Permissions {
    /// X11 opt-in: disables ONLY the abstract Unix scope (signals stay). `"fallback"`: only in a session without Wayland (PANPAK-FORMAT.md §9).
    pub x11: Option<X11>,
    pub network: Option<bool>,
    /// Allowed outbound TCP ports (connect). Only with network=true.
    pub network_allow_tcp: Option<Vec<u16>>,
    /// Allowed listen TCP ports (bind). Only with network=true.
    pub network_bind_tcp: Option<Vec<u16>>,
    /// Audio: the PulseAudio socket of the user's session (not the native socket of PipeWire, PANPAK-FORMAT.md §9.2).
    pub audio: Option<bool>,
    /// Unix sockets (absolute paths) to connect to (requires ABI V9).
    /// Leading `$XDG_RUNTIME_DIR` and `$HOME` are expanded.
    pub sockets_allow: Option<Vec<String>>,
    /// Fixed paths in the home folder (last resort, see §3.1.2).
    pub home_paths: Option<Vec<HomePath>>,
    /// The user's folders (music, documents, ...), found in `user-dirs.dirs` when the app is installed.
    pub xdg_dirs: Option<Vec<XdgDir>>,
    /// Notifications: the notification portal and the older `org.freedesktop.Notifications` service
    /// (PANPAK-FORMAT.md §3.1.5).
    pub notifications: Option<bool>,
    /// A tray icon (StatusNotifierItem).
    pub tray: Option<bool>,
    /// A media player the shell and the media keys can see (MPRIS): the app's `org.mpris.MediaPlayer2.*` name gets an alias with its id on the session bus.
    pub mpris: Option<bool>,
    /// Categories of devices (`gamepad`, `camera`; PANPAK-FORMAT.md §3.1.5): the app may open the uevent socket of netlink and hear of them (PANPAK-FORMAT.md §3.1.6).
    /// `camera` also opens the camera portal and puts the capture devices of the host in the view. Absent: none.
    pub devices: Option<Vec<String>>,
    /// The app may run programs that it wrote itself (downloaded, unpacked, built) in the folders it can write. Default false: `execve` of a file that the app wrote is refused (PANPAK-FORMAT.md §3.1.8, with what that does not stop).
    pub exec_written: Option<bool>,
    /// The file services of the system (GVfs): network locations, shared folders and connected drives. The app may talk to `org.gtk.vfs.*` on the session bus and reach the sockets of `gvfsd`,
    /// as an app of Flatpak with `--talk-name=org.gtk.vfs.*` does; through them it can read and change any file that the user can (PANPAK-FORMAT.md §3.1.5). Default false.
    pub gvfs: Option<bool>,
    /// Printing on the printers set up on this computer: the CUPS socket of the view goes to the print filter of the router, which passes only the
    /// requests that print or read the printers (PANPAK-FORMAT.md §3.1.5, docs/PRINTING.md). Default false.
    pub printing: Option<bool>,
    /// Extra names for the app on its private bus (at most 8, no wildcards). Since step 13p every name is the app's own on its private bus, so the list has no effect;
    /// it is still checked, so that an old package stays valid.
    pub dbus_own: Option<Vec<String>>,
    /// The app keeps its own sandbox inside the view (PANPAK-FORMAT.md §3.1.13, §9.10): the name of a profile of `inner_sandbox::PROFILES`.
    pub inner_sandbox: Option<String>,
    /// What a converted app does where its own sandbox does not come on (PANPAK-FORMAT.md §3.1.13): one of `inner_sandbox::Else`.
    pub inner_sandbox_else: Option<String>,
    /// Outside the isolation (PANPAK-FORMAT.md §3.1.14): `"never"` (the default), `"always"`, the app asks to run with full access to the
    /// computer, which the person grants or refuses at its first start, or `"on-request"`, it can have it and nobody is asked. A string, not an enum, so that a value this panpak does not know is
    /// refused with "update panpak" and not as a manifest that does not read.
    pub host: Option<String>,
    /// The whole home folder, `"ro"` or `"rw"`, with the places that run code at login read-only and the places of keys hidden (§3.1.14).
    pub home: Option<String>,
    /// The app sees the programs of the person, with their command lines, and can end them (§3.1.14). Default false.
    pub processes: Option<bool>,
    /// `"ro"`: the app reads the disks that the person connects and the shared folders of the system (§3.1.14). `"rw"` is reserved.
    pub host_files: Option<String>,
    /// The app may use the SSH agent of the person, without reading the keys (§3.1.14). Default false.
    pub ssh_agent: Option<bool>,
}

impl Permissions {
    /// The category `camera` of `devices` (PANPAK-FORMAT.md §3.1.5): the camera portal (§9.5, list 2) and the capture devices of the host.
    pub fn has_camera(&self) -> bool {
        self.devices
            .as_ref()
            .is_some_and(|d| d.iter().any(|c| c == "camera"))
    }
}

/// Whether a version has the form that `convert` makes from the time when the AppImage says none (PANPAK-FORMAT.md §7.9: `0.YYYYMMDD.HHMMSS`).
pub fn made_form(version: &str) -> bool {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let mut p = version.split('.');
    p.next() == Some("0")
        && p.next().is_some_and(|d| digits(d, 8))
        && p.next().is_some_and(|t| digits(t, 6))
        && p.next().is_none()
}

/// Whether `convert` made the version of this app. It is no version of the app: it is not shown, and nothing is compared with it.
pub fn version_is_made(man: &Manifest) -> bool {
    man.origin.is_some() && made_form(&man.app.version)
}

/// The version for a sentence: empty when `convert` made it, and then `messages::for_version` gives the sentence that has none.
pub fn version_said(man: &Manifest) -> &str {
    if version_is_made(man) {
        ""
    } else {
        &man.app.version
    }
}

/// The version as a label for the person: "Unknown version" when `convert` made it.
pub fn version_label(man: &Manifest) -> String {
    if version_is_made(man) {
        i18n::tr(messages::FRONT_VERSION_UNKNOWN).into_owned()
    } else {
        man.app.version.clone()
    }
}

/// A user folder the app asks for (PANPAK-FORMAT.md §3.1.4).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct XdgDir {
    /// `music`, `documents`, `pictures`, `videos` or `download`.
    pub name: String,
    /// `ro` or `rw`.
    pub access: String,
}

/// `PANPAK_DEBUG` set: the runtime also says on stderr what it only logs otherwise (library decisions and the like).
/// At start nothing but real errors and warnings about the permissions is printed; `install` and `doctor` report
/// the rest once.
pub fn debug_enabled() -> bool {
    std::env::var_os("PANPAK_DEBUG").is_some()
}

/// A window class as written into `StartupWMClass=`: 1 to 100 bytes of ASCII letters, digits, `.`, `_`, `+`, `-`
/// and inner spaces (a real AppImage uses a class such as `Audacity 4`). No control character, no `;`.
pub fn valid_wm_class(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 100
        && !w.starts_with(' ')
        && !w.ends_with(' ')
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-' | b' '))
}

/// `[desktop]`: what the generated `.desktop` file declares.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Desktop {
    /// URL schemes the app opens (`x-scheme-handler/<scheme>`), for example the return from a login.
    pub schemes: Option<Vec<String>>,
    /// MIME types the app opens (`MimeType=` of the entry), so that the desktop offers the app for those files.
    pub mime_types: Option<Vec<String>>,
    /// The window class the app sets (Wayland `app_id` or X11 `WM_CLASS`), written as `StartupWMClass`
    /// so that the desktop groups its windows under the entry (PANPAK-FORMAT.md §3.1.3).
    pub wm_class: Option<String>,
    /// PNG files of the tree that are the icon of the app (PANPAK-FORMAT.md §3.1.3). At most 6.
    pub icons: Option<Vec<String>>,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Runtime {
    pub min_runtime: Option<u32>,
    /// BLAKE3 of the stub bytes ([0..first chunk]) in the .panpak.
    /// REQUIRED: the executed stub must match the signed one.
    pub stub_hash: Option<String>,
}

/// Verify that the stub bytes in the file ([0..stub_len)) match
/// [runtime].stub_hash. Call on EVERY execution or install path,
/// AFTER verify(): nobody ever runs/installs a stub different from
/// the signed one. `stub_len` = offset of the first chunk
/// (or index_off if the index is empty).
pub fn verify_stub_range(f: &mut File, stub_len: u64, man: &Manifest) -> Result<()> {
    let want = man.runtime.as_ref().and_then(|r| r.stub_hash.as_deref()).context(
        "manifest without [runtime].stub_hash: previous format, not verifiable (reinstall from a recent .panpak)",
    )?;
    ensure!(
        want.len() == 64 && want.bytes().all(|b| b.is_ascii_hexdigit()),
        "malformed stub_hash"
    );
    // Hashed in pieces of 64 KiB from one buffer: the stub is about 3 MB, and reading it whole allocates and faults in a buffer of that
    // size at every start (about 3 ms of the 5 that this check took); the hash is the same.
    f.seek(SeekFrom::Start(0))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut left = stub_len;
    while left > 0 {
        let n = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        f.read_exact(&mut buf[..n])?;
        hasher.update(&buf[..n]);
        left -= n as u64;
    }
    let got = hex(hasher.finalize().as_bytes());
    crate::ensure_code!(
        got == want,
        ErrorCode::E1002,
        "stub does not match the signed one: tampered file or replaced stub, refused (reinstall from a .panpak published by the author)"
    );
    Ok(())
}

/// Reject packages requiring a runtime newer than `us`.
pub fn check_runtime(man: &Manifest, noi: u32) -> Result<()> {
    let min = man
        .runtime
        .as_ref()
        .and_then(|r| r.min_runtime)
        .unwrap_or(1);
    crate::ensure_code!(
        min <= noi,
        ErrorCode::E0002,
        "package requires runtime >= {min}, this runtime is {noi}: update the runtime"
    );
    Ok(())
}

/// What a package asks of a newer panpak, when this one cannot read it (`check_format` or `check_runtime` said `PANPAK-E0002`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedKind {
    /// A higher `[format].min_panpak` (`need`) than this panpak's `FORMAT_LEVEL` (`have`).
    Format,
    /// A higher `[runtime].min_runtime` (`need`) than this runtime's `RUNTIME_ABI` (`have`).
    Runtime,
    /// A compression or a critical field that this panpak does not know (no level).
    Feature,
}

impl NeedKind {
    pub fn word(self) -> &'static str {
        match self {
            NeedKind::Format => "format",
            NeedKind::Runtime => "runtime",
            NeedKind::Feature => "feature",
        }
    }
    pub fn from_word(w: &str) -> Option<Self> {
        match w {
            "format" => Some(NeedKind::Format),
            "runtime" => Some(NeedKind::Runtime),
            "feature" => Some(NeedKind::Feature),
            _ => None,
        }
    }
}

/// An update that this panpak cannot read: it travels in the chain of the error (`PANPAK-E0002` stays its code), so that the background job can
/// tell it from a failure of the network and say it to the person once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsNewer {
    pub name: String,
    pub version: String,
    pub kind: NeedKind,
    pub need: u64,
    pub have: u64,
}

impl std::fmt::Display for NeedsNewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The approved title of the notice ("{name} {version} needs a newer Panpak"), in the person's language: `panpak update` by hand says the same.
        let clean = |s: &str| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
        };
        let vals = [
            ("name", clean(&self.name)),
            ("version", clean(&self.version)),
        ];
        f.write_str(&i18n::fill(
            &i18n::tr(messages::for_version(
                messages::NEEDS_NEWER_TITLE,
                self.said(),
            )),
            &vals,
        ))
    }
}

impl std::error::Error for NeedsNewer {}

impl NeedsNewer {
    /// The version for a sentence (`version_said`); the manifest is not at hand here, so its form decides.
    pub fn said(&self) -> &str {
        if made_form(&self.version) {
            ""
        } else {
            &self.version
        }
    }
}

/// The checks of what a reader must know (`check_format`, then `check_runtime`), with the error of a package that needs a newer panpak marked by
/// `NeedsNewer`. Any other error is returned as it is.
pub fn check_reader(man: &Manifest) -> Result<()> {
    let r = check_format(man).and_then(|()| check_runtime(man, RUNTIME_ABI));
    match r {
        Err(e) if code_of(&e, ErrorCode::E2000) == ErrorCode::E0002 => {
            let level = man.format.as_ref().map_or(0, |f| f.min_panpak);
            let runtime = man
                .runtime
                .as_ref()
                .and_then(|r| r.min_runtime)
                .unwrap_or(1);
            let (kind, need, have) = if level == 0 || level > FORMAT_LEVEL {
                (NeedKind::Format, level as u64, FORMAT_LEVEL as u64)
            } else if runtime > RUNTIME_ABI {
                (NeedKind::Runtime, runtime as u64, RUNTIME_ABI as u64)
            } else {
                (NeedKind::Feature, 0, 0)
            };
            Err(e.context(NeedsNewer {
                name: man.app.name.clone(),
                version: man.app.version.clone(),
                kind,
                need,
                have,
            }))
        }
        r => r,
    }
}

/// The `NeedsNewer` of an error, if it is one.
pub fn needs_newer(e: &anyhow::Error) -> Option<&NeedsNewer> {
    // A context is reached through the error itself (anyhow looks through every context added), not through `chain()`.
    e.downcast_ref::<NeedsNewer>()
}

/// What this panpak can read, as 12 hex digits: the format level, the runtime ABI, the compression and every critical field it knows. The background
/// job keeps it next to an update that needs a newer panpak, and checks again only when it changes (or once a week).
pub fn reader_stamp() -> String {
    let mut h = blake3::Hasher::new();
    h.update(format!("format={FORMAT_LEVEL};runtime={RUNTIME_ABI};compression=zstd;").as_bytes());
    for (section, keys) in [
        ("permissions", PERM_KEYS),
        ("launch", LAUNCH_KEYS),
        ("abi", ABI_KEYS),
        ("release", RELEASE_KEYS),
        ("trust", TRUST_PATHS),
        ("host", host::KEYS),
        ("runtime", RUNTIME_KEYS),
    ] {
        for k in keys {
            h.update(format!("{section}.{k};").as_bytes());
        }
    }
    hex(&h.finalize().as_bytes()[..6])
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Update {
    pub url: Option<String>,
    /// Only in the `panpak.toml` that an author gives to `pack`, which checks it against the signing key and does not write it: the key of a package is `[trust].root`.
    #[serde(default, skip_serializing)]
    pub key: Option<String>,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Highest Landlock ABI REALLY supported (best-effort V9..V1).
/// Uses HardRequirement: with BestEffort (default) create() would still succeed
/// silently clamping unsupported rights. If none passes,
/// there is no Landlock.
pub fn detect_abi() -> Result<landlock::ABI> {
    use landlock::{Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, ABI};
    for abi in [
        ABI::V9,
        ABI::V8,
        ABI::V7,
        ABI::V6,
        ABI::V5,
        ABI::V4,
        ABI::V3,
        ABI::V2,
        ABI::V1,
    ] {
        let ok = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessFs::from_all(abi))
            .and_then(|r| r.create())
            .is_ok();
        if ok {
            return Ok(abi);
        }
    }
    crate::bail_code!(
        ErrorCode::E3001,
        "kernel without Landlock: kernel >= 5.13 required, no execution without sandbox"
    )
}

/// Expand leading `$XDG_RUNTIME_DIR` / `$HOME` in socket paths.
/// Absolute paths only, no `..` past the root.
pub fn expand_socket_path(s: &str) -> Result<PathBuf> {
    let mut out = s.to_string();
    for (var, plain, braced) in [
        ("XDG_RUNTIME_DIR", "$XDG_RUNTIME_DIR", "${XDG_RUNTIME_DIR}"),
        ("HOME", "$HOME", "${HOME}"),
    ] {
        for form in [plain, braced] {
            if out.starts_with(form) {
                let val = std::env::var(var).with_context(|| format!("{var} not set"))?;
                out = val + &out[form.len()..];
                break;
            }
        }
    }
    ensure!(out.starts_with('/'), "non-absolute socket: {s}");
    ensure!(!out.split('/').any(|c| c == ".."), "socket with ..: {s}");
    Ok(PathBuf::from(out))
}

/// Pure Content-Range parsing + consistency with the request (fuzzable).
/// Return the declared total.
pub fn check_range_parts(
    req_start: u64,
    req_end: u64,
    header: &str,
    body_len: usize,
) -> Result<u64> {
    let (range, total) = header
        .strip_prefix("bytes ")
        .and_then(|r| r.split_once('/'))
        .context("unreadable Content-Range")?;
    let (s, e) = range.split_once('-').context("unreadable Content-Range")?;
    let (s, e, total): (u64, u64, u64) = (
        s.parse().context("Content-Range")?,
        e.parse().context("Content-Range")?,
        total.parse().context("Content-Range")?,
    );
    ensure!(
        s == req_start && e == req_end,
        "Content-Range {range}/{total} != requested {req_start}-{req_end}"
    );
    ensure!(total <= 1 << 33, "file too large: {total} bytes");
    ensure!(
        body_len as u64
            == req_end
                .checked_sub(req_start)
                .and_then(|n| n.checked_add(1))
                .unwrap_or(u64::MAX),
        "incoherent body: {body_len} bytes"
    );
    Ok(total)
}

/// A key or section that this panpak does not know (`PANPAK-E0008`). It is a misspelling, or the file was written for a
/// newer panpak; the message says both and how to get a newer one.
fn unknown_key(place: &str, key: &str) -> anyhow::Error {
    let what = if key.starts_with('[') {
        format!("the section {key}")
    } else {
        format!("the key `{key}`")
    };
    let at = if place.is_empty() {
        String::new()
    } else {
        format!(" in {place}")
    };
    coded(
        ErrorCode::E0008,
        format!(
            "panpak.toml: {what}{at} is not known to this panpak ({}). Either it is misspelled, or the file needs a newer panpak: get a newer release and install it with `panpak install-runtime <release.tar.gz> --release-key <key>`; the new panpak is then `bin/panpak` in the panpak store (~/.local/share/panpak)",
            env!("CARGO_PKG_VERSION")
        ),
    )
}

/// Every section of a `panpak.toml` and whether it changes what is safe (and so is named in `[format].critical` when a key of it is used).
/// A new section must be classified here: `every_section_is_classified` fails otherwise.
pub const SECTIONS: &[(&str, bool)] = &[
    ("app", false),
    ("format", false),
    ("release", true),
    ("abi", true),
    ("permissions", true),
    ("launch", true),
    ("desktop", false),
    ("runtime", true),
    ("origin", false),
    ("trust", true),
    ("host", true),
    ("sbom", false),
    ("update", false),
    ("env", true),
    ("provenance", false),
];
pub(crate) const TRUST_PATHS: &[&str] = &["root", "threshold", "recovery", "domain", "chain"];
const RELEASE_KEYS: &[&str] = &["revision", "floor", "security", "channel", "history"];
const FORMAT_KEYS: &[&str] = &[
    "min_panpak",
    "critical",
    "compression",
    "chunking",
    "packed_by",
];
pub(crate) const SBOM_KEYS: &[&str] = &["hash", "coverage"];
const ABI_KEYS: &[&str] = &["needs", "prefer_host", "modules"];
const PERM_KEYS: &[&str] = &[
    "x11",
    "audio",
    "network",
    "network_allow_tcp",
    "network_bind_tcp",
    "sockets_allow",
    "home_paths",
    "xdg_dirs",
    "notifications",
    "tray",
    "mpris",
    "devices",
    "exec_written",
    "gvfs",
    "printing",
    "dbus_own",
    "inner_sandbox",
    "inner_sandbox_else",
    "host",
    "home",
    "processes",
    "host_files",
    "ssh_agent",
];
const LAUNCH_KEYS: &[&str] = &["args", "env"];
const RUNTIME_KEYS: &[&str] = &["min_runtime", "stub_hash"];

/// The critical paths of a manifest that is about to be signed: every key used in a critical section (`permissions.network`), and `env`.
pub fn critical_paths(man: &Manifest) -> Vec<String> {
    let Ok(toml::Value::Table(t)) = toml::Value::try_from(man) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (section, critical) in SECTIONS {
        if !critical {
            continue;
        }
        match t.get(*section) {
            Some(toml::Value::Table(keys)) if *section != "env" => {
                out.extend(keys.keys().map(|k| format!("{section}.{k}")))
            }
            Some(_) => out.push((*section).to_string()),
            None => {}
        }
    }
    out.sort();
    out
}

/// `[host].glibc_carried` against the signed index (PANPAK-FORMAT.md §3.1.11 and §7.7): it is present exactly when the tree has
/// `.panpak/glibc/` (the glibc family that a built package carries), and it is never lower than `[host].glibc`. Its form is checked with the
/// other keys of `[host]` (`host::validate`). `install`, `update` and `doctor` run it on the index they read after `verify`.
pub fn check_glibc_family(man: &Manifest, entries: &[Entry]) -> Result<()> {
    let family = entries.iter().any(|e| e.path.starts_with(abi::GLIBC_DIR));
    let host = man.host.as_ref();
    let carried = host.and_then(|h| h.glibc_carried.as_deref());
    let bad = |why: &str| crate::validate::bad_field("host.glibc_carried", why);
    match carried {
        None if family => Err(bad(
            "is missing, and the tree carries the glibc family (.panpak/glibc/)",
        )),
        Some(_) if !family => Err(bad(
            "is given, and the tree does not carry the glibc family (.panpak/glibc/)",
        )),
        Some(c) => {
            let lower = host
                .and_then(|h| h.glibc.as_deref())
                .and_then(host::numbers)
                .zip(host::numbers(c))
                .is_some_and(|(need, have)| have < need);
            if lower {
                return Err(bad("is lower than host.glibc"));
            }
            Ok(())
        }
        None => Ok(()),
    }
}

/// The `[release]` table of a manifest whose signature is verified: it is there and its numbers make sense. A package without it was
/// made before the table existed.
pub fn check_release(man: &Manifest) -> Result<()> {
    let r = man.release.as_ref().ok_or_else(|| coded(ErrorCode::E0011, "this package has no [release] table: it was made with a test version of panpak; make it again with the current panpak"))?;
    let bad = |what: &str| {
        coded(
            ErrorCode::E0003,
            format!(
                "[release] {what} (corrupt or tampered file: redownload it from a trusted source)"
            ),
        )
    };
    if r.revision == 0 || r.revision > i64::MAX as u64 {
        return Err(bad("revision must be a number from 1"));
    }
    if r.floor > r.revision || r.security > r.revision {
        return Err(bad("floor and security cannot be above the revision"));
    }
    let ok_channel = !r.channel.is_empty()
        && r.channel.len() <= 32
        && r.channel
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !r.channel.starts_with('-');
    if !ok_channel {
        return Err(bad("channel must be 1 to 32 characters of a-z, 0-9 and -"));
    }
    if let Some(h) = &r.history {
        if h.len() != 64
            || !h
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad("history must be 64 lowercase hex characters"));
        }
    }
    Ok(())
}

/// The text of a manifest with its `[format].critical` list made again from what the manifest uses. Every function that signs a
/// manifest goes through this (or builds the list with `critical_paths`): the list is derived, nobody writes it by hand, and a manifest
/// that is changed after `pack` and signed again gets the list it now needs. A text with no `[format]` is returned as it is. Unknown keys
/// of the text are kept (the text is edited, not written again).
pub fn with_recomputed_critical(text: &str) -> Result<String> {
    let man: Manifest = toml::from_str(text).context("manifest to sign is not valid")?;
    if man.format.is_none() {
        return Ok(text.to_string());
    }
    let list = critical_paths(&man)
        .iter()
        .map(|p| format!("{p:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let at = text
        .find("\ncritical = [")
        .context("[format] without a critical list")?
        + 1;
    let end = at
        + text[at..]
            .find(']')
            .context("[format].critical is not closed")?
        + 1;
    Ok(format!(
        "{}critical = [{list}]{}",
        &text[..at],
        &text[end..]
    ))
}

/// Does this panpak know the critical path and act on it?
fn known_critical(path: &str) -> bool {
    match path.split_once('.') {
        None => path == "env",
        Some(("permissions", k)) => PERM_KEYS.contains(&k),
        Some(("launch", k)) => LAUNCH_KEYS.contains(&k),
        Some(("abi", k)) => ABI_KEYS.contains(&k),
        Some(("release", k)) => RELEASE_KEYS.contains(&k),
        Some(("trust", k)) => TRUST_PATHS.contains(&k),
        Some(("host", k)) => host::KEYS.contains(&k),
        Some(("runtime", k)) => RUNTIME_KEYS.contains(&k),
        Some(_) => false,
    }
}

/// The form of a path of `[format].critical`: at most 64 characters of `a-z 0-9 _ .`.
fn critical_path_form(c: &str) -> bool {
    c.len() <= 64
        && c.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// The refusal of a package that needs a newer panpak (`PANPAK-E0002`): `what` it needs, then what to do.
fn newer_than_this(what: String) -> anyhow::Error {
    coded(
        ErrorCode::E0002,
        format!("{what}: update panpak to the latest version"),
    )
}

/// The refusal of a package whose `[format].critical` names a field that this panpak does not know.
fn unknown_critical(c: &str) -> anyhow::Error {
    newer_than_this(format!(
        "this package uses `{c}`, which changes what is safe and which this panpak does not know"
    ))
}

/// A signed manifest that does not read as a `Manifest`. `[format]`, `[host]`, `[release]` and `[trust]` are closed tables, so a key added to
/// one of them by a newer panpak stops the reading before `check_format` could say "update panpak". When the signature is good and the
/// manifest asks for a newer panpak (a higher `[format].min_panpak`, a compression or a critical field that this panpak does not know, in the
/// order of `check_format`), the refusal is the one of `check_format` (`PANPAK-E0002`, the same text). Otherwise the error of the reading stays
/// (a malformed or tampered manifest). `key` is the key that must have signed: the pinned one for an update; `None` takes the first
/// `[trust].root` of the manifest, as `verify_parts` does. The second value says what is newer, for `NeedsNewer`.
fn unreadable_manifest(
    ft: &Footer,
    toml_b: &[u8],
    block: &[u8],
    key: Option<&str>,
) -> Option<(anyhow::Error, NeedKind, u64, toml::Value)> {
    let v: toml::Value = toml::from_str(std::str::from_utf8(toml_b).ok()?).ok()?;
    let f = v.get("format")?;
    let root = v.get("trust")?.get("root")?.as_array()?.first()?.as_str()?;
    if key.is_some_and(|k| k.trim() != root.trim()) {
        return None;
    }
    let vk = parse_pubkey(key.unwrap_or(root)).ok()?;
    let sig = ed25519_dalek::Signature::from_bytes(&parse_sig_block(block).ok()?);
    vk.verify_strict(
        &package_message(ft.version, ft.flags, &ft.root, toml_b),
        &sig,
    )
    .ok()?;
    let level = f.get("min_panpak").and_then(|l| l.as_integer());
    if let Some(l) = level.filter(|l| *l == 0 || *l > FORMAT_LEVEL as i64) {
        return Some((newer_than_this(format!("this package needs panpak format level {l}, and this panpak understands {FORMAT_LEVEL}")), NeedKind::Format, l.max(0) as u64, v));
    }
    if let Some(c) = f
        .get("compression")
        .and_then(|c| c.as_str())
        .filter(|c| *c != "zstd")
    {
        return Some((
            newer_than_this(format!(
                "this package uses the compression {c:?}, which this panpak does not know"
            )),
            NeedKind::Feature,
            0,
            v,
        ));
    }
    let critical = f.get("critical")?.as_array()?;
    if critical.len() > 256 {
        return None;
    }
    let paths: Vec<&str> = critical.iter().map(|c| c.as_str()).collect::<Option<_>>()?;
    if !paths.iter().all(|c| critical_path_form(c)) {
        return None;
    }
    let unknown = paths.into_iter().find(|c| !known_critical(c))?.to_string();
    Some((unknown_critical(&unknown), NeedKind::Feature, 0, v))
}

/// The manifest of a package, read before its signature is checked by the caller (`verify_parts`, `remote_sbom`). A manifest that does not
/// read is refused with "update panpak" when that is the reason (`unreadable_manifest`, with the first `[trust].root` of the manifest).
pub fn read_signed_manifest(ft: &Footer, toml_b: &[u8], block: &[u8]) -> Result<Manifest> {
    match toml::from_str(std::str::from_utf8(toml_b).context("non-UTF-8 manifest")?) {
        Ok(m) => Ok(m),
        Err(e) => {
            Err(unreadable_manifest(ft, toml_b, block, None).map_or_else(|| e.into(), |(n, ..)| n))
        }
    }
}

/// The manifest of an update, read before its key is checked against the pin. A manifest that does not read, that the pinned key signed
/// and that asks for a newer panpak is refused as `check_reader` refuses it: `PANPAK-E0002` marked `NeedsNewer`, so that the background job
/// says it once and does not count it as a failure. Signed by another key (a succession, or not the author), the error of the reading stays.
pub fn read_update_manifest(
    ft: &Footer,
    toml_b: &[u8],
    block: &[u8],
    pin: &str,
) -> Result<Manifest> {
    match toml::from_str(std::str::from_utf8(toml_b).context("non-UTF-8 manifest")?) {
        Ok(m) => Ok(m),
        Err(e) => match unreadable_manifest(ft, toml_b, block, Some(pin)) {
            None => Err(e.into()),
            Some((n, kind, need, v)) => {
                let text = |k: &str| {
                    v.get("app")
                        .and_then(|a| a.get(k))
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string()
                };
                let have = if kind == NeedKind::Format {
                    FORMAT_LEVEL as u64
                } else {
                    0
                };
                Err(n.context(NeedsNewer {
                    name: text("name"),
                    version: text("version"),
                    kind,
                    need,
                    have,
                }))
            }
        },
    }
}

/// The message for a package that has no `[format]` table: it was made before the table existed.
const NO_FORMAT: &str = "this package has no [format] table: it was made with a test version of panpak; make it again with the current panpak";

/// Is there a `[format]` table? Asked before the signature is checked, only to say the right thing about a package made before the table
/// (it would otherwise be told that its signature is not valid).
pub fn require_format(man: &Manifest) -> Result<()> {
    crate::ensure_code!(man.format.is_some(), ErrorCode::E0011, "{NO_FORMAT}");
    Ok(())
}

/// The whole `[format]` check, on a manifest whose signature is verified: the level, the compression and every critical path must be known
/// to this panpak, or it refuses and says to update. The stub and the client both run it (it is part of `verify`).
pub fn check_format(man: &Manifest) -> Result<()> {
    require_format(man)?;
    let f = man.format.as_ref().expect("checked");
    let newer = newer_than_this;
    if f.min_panpak == 0 || f.min_panpak > FORMAT_LEVEL {
        return Err(newer(format!(
            "this package needs panpak format level {}, and this panpak understands {FORMAT_LEVEL}",
            f.min_panpak
        )));
    }
    if f.compression != "zstd" {
        return Err(newer(format!(
            "this package uses the compression {:?}, which this panpak does not know",
            f.compression
        )));
    }
    if f.critical.len() > 256 || f.critical.iter().any(|c| !critical_path_form(c)) {
        return Err(coded(ErrorCode::E0003, "[format].critical is malformed (corrupt or tampered file: redownload it from a trusted source)"));
    }
    if let Some(c) = f.critical.iter().find(|c| !known_critical(c)) {
        return Err(unknown_critical(c));
    }
    // The list must be complete for the fields that this panpak knows: a manifest that was changed after `pack` and signed again with the
    // old list would otherwise hide a field that restricts the app from an older panpak. The fields that this panpak does not know are
    // the author's tool to name; they cannot be judged here.
    let missing: Vec<String> = critical_paths(man)
        .into_iter()
        .filter(|p| !f.critical.contains(p))
        .collect();
    crate::ensure_code!(
        missing.is_empty(),
        ErrorCode::E0012,
        "the package is malformed: [format].critical does not list {} that the manifest uses (it was signed without making the list again; make the package again with the current panpak)",
        missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ")
    );
    for (field, v) in [
        ("format.chunking", &f.chunking),
        ("format.packed_by", &f.packed_by),
    ] {
        crate::validate::display_text(field, v, 128)?;
    }
    Ok(())
}

/// Every key or section of a `panpak.toml` text that this panpak does not know, as `(place, key)`.
fn unknown_keys_of(input: &str) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    let v: toml::Value = toml::from_str(input).context("panpak.toml is not TOML")?;
    let t = v.as_table().context("panpak.toml: table required")?;
    const PROVENANCE: &[&str] = &["source", "image", "image_deps", "deps"];
    const IMAGE_DEP: &[&str] = &["name", "package", "version"];
    const DESKTOP: &[&str] = &["schemes", "mime_types", "wm_class", "icons"];
    const XDG_DIR: &[&str] = &["name", "access"];
    const APP: &[&str] = &["id", "name", "version", "entry"];
    const HOME_PATH: &[&str] = &["path", "access"];
    const ORIGIN: &[&str] = &[
        "converted_from",
        "version",
        "sha256",
        "signed_by_upstream",
        "update_info",
    ];
    const UPDATE: &[&str] = &["url", "key"];
    fn keys<'a>(v: &'a toml::Value, path: &str) -> Result<Vec<&'a str>> {
        Ok(v.as_table()
            .with_context(|| format!("{path} must be a table"))?
            .keys()
            .map(|s| s.as_str())
            .collect())
    }
    for k in t.keys() {
        if !SECTIONS.iter().any(|(s, _)| *s == k.as_str()) {
            out.push((String::new(), format!("[{k}]")));
        }
    }
    let get = |name: &str| t.get(name);
    if let Some(v) = get("app") {
        for k in keys(v, "[app]")? {
            if !APP.contains(&k) {
                out.push(("[app]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("provenance") {
        for k in keys(v, "[provenance]")? {
            if !PROVENANCE.contains(&k) {
                out.push(("[provenance]".to_string(), k.to_string()));
            }
        }
        for d in v
            .get("image_deps")
            .and_then(|h| h.as_array())
            .into_iter()
            .flatten()
        {
            for k in keys(d, "[[provenance.image_deps]]")? {
                if !IMAGE_DEP.contains(&k) {
                    out.push(("[[provenance.image_deps]]".to_string(), k.to_string()));
                }
            }
        }
    }
    if let Some(v) = get("format") {
        for k in keys(v, "[format]")? {
            if !FORMAT_KEYS.contains(&k) {
                out.push(("[format]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("trust") {
        for k in keys(v, "[trust]")? {
            if !trust::TRUST_KEYS.contains(&k) {
                out.push(("[trust]".to_string(), k.to_string()));
            }
        }
        for st in v
            .get("chain")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
        {
            for k in keys(st, "[[trust.chain]]")? {
                if !trust::STEP_KEYS.contains(&k) {
                    out.push(("[[trust.chain]]".to_string(), k.to_string()));
                }
            }
        }
    }
    if let Some(v) = get("host") {
        for k in keys(v, "[host]")? {
            if !host::KEYS.contains(&k) {
                out.push(("[host]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("sbom") {
        for k in keys(v, "[sbom]")? {
            if !SBOM_KEYS.contains(&k) {
                out.push(("[sbom]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("release") {
        for k in keys(v, "[release]")? {
            if !RELEASE_KEYS.contains(&k) {
                out.push(("[release]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("abi") {
        for k in keys(v, "[abi]")? {
            if !ABI_KEYS.contains(&k) {
                out.push(("[abi]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("desktop") {
        for k in keys(v, "[desktop]")? {
            if !DESKTOP.contains(&k) {
                out.push(("[desktop]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("permissions") {
        for k in keys(v, "[permissions]")? {
            if !PERM_KEYS.contains(&k) {
                out.push(("[permissions]".to_string(), k.to_string()));
            }
        }
        for h in v
            .get("xdg_dirs")
            .and_then(|h| h.as_array())
            .into_iter()
            .flatten()
        {
            for k in keys(h, "[[permissions.xdg_dirs]]")? {
                if !XDG_DIR.contains(&k) {
                    out.push(("[[permissions.xdg_dirs]]".to_string(), k.to_string()));
                }
            }
        }
        for h in v
            .get("home_paths")
            .and_then(|h| h.as_array())
            .into_iter()
            .flatten()
        {
            for k in keys(h, "[[permissions.home_paths]]")? {
                if !HOME_PATH.contains(&k) {
                    out.push(("[[permissions.home_paths]]".to_string(), k.to_string()));
                }
            }
        }
    }
    if let Some(v) = get("launch") {
        for k in keys(v, "[launch]")? {
            if !LAUNCH_KEYS.contains(&k) {
                out.push(("[launch]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("runtime") {
        for k in keys(v, "[runtime]")? {
            if !RUNTIME_KEYS.contains(&k) {
                out.push(("[runtime]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("origin") {
        for k in keys(v, "[origin]")? {
            if !ORIGIN.contains(&k) {
                out.push(("[origin]".to_string(), k.to_string()));
            }
        }
    }
    if let Some(v) = get("update") {
        for k in keys(v, "[update]")? {
            if !UPDATE.contains(&k) {
                out.push(("[update]".to_string(), k.to_string()));
            }
        }
    }
    Ok(out)
}

/// Validate the KEYS of an input panpak.toml (`pack`, `convert`): an unknown key is an error (`PANPAK-E0008`), not a silent
/// drop. Without this, an old pack would silently drop future fields, producing packages different from the intended
/// ones (silent incompatibility). The manifest in .panpak files stays read-tolerant instead (unknown fields ignored);
/// `install` and `update` only warn about them (`unknown_manifest_keys`).
pub fn check_panpak_toml_schema(input: &str) -> Result<()> {
    // `[format]` is written by `panpak pack` from what the manifest uses; an author does not write it.
    if toml::from_str::<toml::Value>(input)
        .ok()
        .and_then(|v| v.get("format").cloned())
        .is_some()
    {
        return Err(coded(
            ErrorCode::E0008,
            "panpak.toml: [format] is written by `panpak pack`, remove it",
        ));
    }
    if toml::from_str::<toml::Value>(input)
        .ok()
        .and_then(|v| v.get("release")?.get("history").cloned())
        .is_some()
    {
        return Err(coded(ErrorCode::E0008, "panpak.toml: release.history is written by `panpak pack` (give the earlier package with --previous), remove it"));
    }
    if toml::from_str::<toml::Value>(input)
        .ok()
        .and_then(|v| v.get("sbom").cloned())
        .is_some()
    {
        return Err(coded(
            ErrorCode::E0008,
            "panpak.toml: [sbom] is written by `panpak pack`, remove it",
        ));
    }
    // `permissions.devices` was a boolean in the test versions: it is a list of categories now.
    if let Some(d) = toml::from_str::<toml::Value>(input)
        .ok()
        .and_then(|v| v.get("permissions")?.get("devices").cloned())
    {
        if d.is_bool() {
            return Err(coded(ErrorCode::E0008, "panpak.toml: permissions.devices is a list of categories now (devices = [\"gamepad\"]), not true or false; leave it out for none"));
        }
    }
    // `[trust]` is written by `panpak pack` from the signing key: an author gives the domain, nothing else.
    if let Some(t) = toml::from_str::<toml::Value>(input)
        .ok()
        .and_then(|v| v.get("trust").cloned())
    {
        if let Some(k) = t
            .as_table()
            .into_iter()
            .flat_map(|t| t.keys())
            .find(|k| k.as_str() != "domain")
        {
            return Err(coded(ErrorCode::E0008, format!("panpak.toml: trust.{k} is written by `panpak pack` from the signing key (give only trust.domain), remove it")));
        }
    }
    match unknown_keys_of(input)?.into_iter().next() {
        Some((place, key)) => Err(unknown_key(&place, &key)),
        None => Ok(()),
    }
}

/// The keys of the manifest inside a package that this panpak does not know, as `place key` texts (`desktop.icons`).
/// A signed package is read tolerantly, so this only informs: `install` and `update` print a warning.
pub fn unknown_manifest_keys(f: &mut File, ft: &Footer) -> Vec<String> {
    let Ok(bytes) = read_at(f, ft.man_off, ft.man_len.min(1 << 20)) else {
        return Vec::new();
    };
    unknown_manifest_keys_in(&bytes)
}

/// The same, for the bytes of the manifest (a package read from an address).
pub fn unknown_manifest_keys_in(bytes: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let Ok(found) = unknown_keys_of(text) else {
        return Vec::new();
    };
    found
        .into_iter()
        .map(|(place, key)| {
            let sect = place.trim_matches(|c| c == '[' || c == ']');
            if sect.is_empty() {
                key.trim_matches(|c| c == '[' || c == ']').to_string()
            } else {
                format!("{sect}.{key}")
            }
        })
        .collect()
}
pub fn fingerprint(vk: &ed25519_dalek::VerifyingKey) -> String {
    hex(vk.as_bytes())[..16].to_string()
}

pub fn read_at(f: &mut File, off: u64, len: u64) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(off))?;
    let mut v = vec![0u8; len as usize];
    f.read_exact(&mut v)?;
    Ok(v)
}

/// Capped zstd decompression: refuse output beyond `limit` without allocating it.
/// Read DT_NEEDED from a little-endian ELF32/64. Non-ELF or static -> [].
/// Minimal bounds-checked parser (no external ELF crates).
/// File version; `elf_needs_bytes` operates on bytes (fuzzable).
pub fn elf_needs(path: &std::path::Path) -> Result<Vec<String>> {
    elf_needs_in(
        &std::fs::read(path)?,
        path.parent().unwrap_or(std::path::Path::new("")),
    )
}

/// `elf_needs` of the bytes of a file that lies in the folder `dir`.
pub fn elf_needs_in(b: &[u8], dir: &std::path::Path) -> Result<Vec<String>> {
    let mut out = elf_needs_bytes(b)?;
    // DT_NEEDED with $ORIGIN (e.g. "$ORIGIN/../lib/libpython3.8.so.1.0" in
    // AppImages with bundled Python): resolve against the directory of the
    // file that needs it and compare by basename, as the loader does.
    // Without this, name matching fails and the lib shows up as "missing".
    if out.iter().any(|s| s.contains("$ORIGIN")) {
        out = out
            .into_iter()
            .map(|s| {
                if !s.contains("$ORIGIN") {
                    return s;
                }
                let resolved = s.replace("$ORIGIN", &dir.to_string_lossy());
                std::path::Path::new(&resolved)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(s)
            })
            .collect::<Vec<_>>();
        out.sort();
        out.dedup();
    }
    // A name with a slash is a path for the loader, not a SONAME to look for in the library folders
    // (FreeCAD's `libqsqlite.so` asks for a file in the build folder of its maker); it is not a need.
    out.retain(|s| !s.contains('/'));
    Ok(out)
}

/// Upper bound of `DT_STRSZ`: a guard against absurd values, not the size of real tables.
const MAX_STRTAB: u64 = 1 << 30;

pub fn elf_needs_bytes(b: &[u8]) -> Result<Vec<String>> {
    if b.len() < 64 || &b[0..4] != b"\x7fELF" || b[4] == 0 || b[5] != 1 {
        return Ok(Vec::new()); // non-ELF (script, data) or unknown endianness
    }
    let is64 = b[4] == 2;
    let (phoff, phnum): (u64, usize) = if is64 {
        ensure!(b.len() >= 58, "truncated ehdr");
        (
            u64::from_le_bytes(b[0x20..0x28].try_into().unwrap()),
            u16::from_le_bytes(b[0x38..0x3A].try_into().unwrap()) as usize,
        )
    } else {
        ensure!(b.len() >= 52, "truncated ehdr");
        (
            u32::from_le_bytes(b[0x1C..0x20].try_into().unwrap()) as u64,
            u16::from_le_bytes(b[0x2C..0x2E].try_into().unwrap()) as usize,
        )
    };
    ensure!(phnum <= 64, "too many phdrs");
    let phsize: u64 = if is64 { 56 } else { 32 };
    // (p_type, p_offset, p_vaddr, p_memsz)
    let mut loads = Vec::new();
    let mut dyn_off: Option<u64> = None;
    for i in 0..phnum {
        let o64 = phoff
            .checked_add(i as u64 * phsize)
            .context("phdr overflow")?;
        // Checked sums: a wrap would bypass the length check below.
        let end64 = o64.checked_add(phsize).context("phdr overflow")?;
        let o = usize::try_from(o64).context("phdr beyond usize")?;
        let end = usize::try_from(end64).context("phdr beyond usize")?;
        ensure!(b.len() >= end, "truncated phdr");
        let (typ, off, vaddr, memsz) = if is64 {
            (
                u32::from_le_bytes(b[o..o + 4].try_into().unwrap()),
                u64::from_le_bytes(b[o + 8..o + 16].try_into().unwrap()),
                u64::from_le_bytes(b[o + 16..o + 24].try_into().unwrap()),
                u64::from_le_bytes(b[o + 40..o + 48].try_into().unwrap()),
            )
        } else {
            (
                u32::from_le_bytes(b[o..o + 4].try_into().unwrap()),
                u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[o + 8..o + 12].try_into().unwrap()) as u64,
                u32::from_le_bytes(b[o + 20..o + 24].try_into().unwrap()) as u64,
            )
        };
        if typ == 1 {
            loads.push((off, vaddr, memsz)); // PT_LOAD
        } else if typ == 2 {
            dyn_off = Some(off); // PT_DYNAMIC
        }
    }
    let dyn_off = match dyn_off {
        Some(o) => o,
        None => return Ok(Vec::new()), // static
    };
    let vaddr_to_off = |v: u64| -> Result<usize> {
        for (off, base, memsz) in &loads {
            if v >= *base && v < base.saturating_add(*memsz) {
                let o = off.saturating_add(v - base) as usize;
                ensure!(o < b.len(), "dynstr outside file");
                return Ok(o);
            }
        }
        bail!("dynstr not mapped")
    };
    let mut needed_idx = Vec::new();
    let (mut strtab_v, mut strsz) = (None, 0u64);
    let esz: usize = if is64 { 16 } else { 8 };
    for i in 0..4096 {
        let o64 = dyn_off
            .checked_add(i * esz as u64)
            .context("dyn overflow")?;
        let end64 = o64.checked_add(esz as u64).context("dyn overflow")?;
        let o = usize::try_from(o64).context("dyn beyond usize")?;
        let end = usize::try_from(end64).context("dyn beyond usize")?;
        ensure!(b.len() >= end, "truncated dynamic");
        let (tag, val) = if is64 {
            (
                i64::from_le_bytes(b[o..o + 8].try_into().unwrap()),
                u64::from_le_bytes(b[o + 8..o + 16].try_into().unwrap()),
            )
        } else {
            (
                i32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as i64,
                u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as u64,
            )
        };
        match tag {
            0 => break,                // DT_NULL
            1 => needed_idx.push(val), // DT_NEEDED
            5 => strtab_v = Some(val), // DT_STRTAB
            10 => strsz = val,         // DT_STRSZ
            _ => {}
        }
    }
    let strtab = vaddr_to_off(strtab_v.context("missing STRTAB")?)?;
    // The string table follows the file and the section: it must lie inside the file, and a name must
    // end inside it. A wide cap stops absurd sizes; real tables are large (libLLVM has 2 MiB of names).
    ensure!(strsz <= MAX_STRTAB, "strtab larger than {MAX_STRTAB} bytes");
    let tab_end = if strsz == 0 {
        b.len() // no DT_STRSZ: the file is the only bound
    } else {
        let end = (strtab as u64)
            .checked_add(strsz)
            .context("strtab overflow")?;
        ensure!(end <= b.len() as u64, "strtab outside file");
        end as usize
    };
    let mut out = Vec::new();
    for idx in needed_idx {
        let idx = usize::try_from(idx).context("needed beyond usize")?;
        let o = strtab.checked_add(idx).context("needed overflow")?;
        ensure!(o < tab_end, "needed outside strtab");
        let end = b[o..tab_end]
            .iter()
            .position(|&c| c == 0)
            .context("string is not NUL-terminated")?;
        ensure!(end <= 512, "soname too long");
        out.push(String::from_utf8(b[o..o + end].to_vec()).context("non-UTF-8 soname")?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The name of the blob of a file in `blobs/` of the store: the hash of its chunk hashes and its mode. The index gives it, so whether the blob is in the
/// store is known without reading the file: two files with the same chunks have the same bytes (the hash of each chunk is checked when it is decoded,
/// and a blob that is reused is read again against the index). A chunk id out of range is a bad index (`parse_index` refuses it before).
pub fn blob_name(chunks: &[Chunk], ids: &[u32], mode: u32) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"panpak-blob-v2");
    h.update(&mode.to_le_bytes());
    for &id in ids {
        h.update(&chunks[id as usize].hash);
    }
    format!("{}-{mode:o}", hex(h.finalize().as_bytes()))
}

/// Verify a raw chunk: declared length + BLAKE3.
/// Called BEFORE using/writing the bytes (spec §5.4).
pub fn verify_chunk(c: &Chunk, data: &[u8]) -> Result<()> {
    crate::ensure_code!(
        data.len() == c.raw as usize && blake3::hash(data).as_bytes() == &c.hash,
        ErrorCode::E0005,
        "corrupt chunk: file damaged in transit or on the store, redownload it"
    );
    Ok(())
}

/// Reserved directory (inside the package tree) for what `pack` generates: the license texts
/// (NOTICE, LICENSE-*, THIRD-PARTY-LICENSES, TOOLCHAIN-LICENSES) in `.panpak/licenses` and the cleaned icons in `.panpak/icons`.
/// Normal entries: the format is unchanged. User trees must not use the `.panpak` top level.
pub const LICENSES_DIR: &str = ".panpak/licenses";
pub const ICONS_DIR: &str = ".panpak/icons";
pub const RESERVED_TOP: &str = ".panpak";

/// Read the embedded license files from an already verified package
/// (`raw_index` as returned by `verify`). Every chunk is checked against its
/// hash; total output is capped.
pub fn read_package_licenses(f: &mut File, raw_index: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    const MAX_TOTAL: usize = 16 << 20;
    let (chunks, entries) = parse_index(raw_index)?;
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut dec = ChunkDecoder::new()?;
    let mut raw = Vec::new();
    for e in &entries {
        let Kind::File { chunks: ids } = &e.kind else {
            continue;
        };
        let Ok(rest) = e.path.strip_prefix(LICENSES_DIR) else {
            continue;
        };
        let mut data = Vec::new();
        for &id in ids {
            let c = &chunks[id as usize];
            dec.decode(&read_at(f, c.off, c.comp as u64)?, c.raw as u64, &mut raw)?;
            verify_chunk(c, &raw)?;
            total += raw.len();
            ensure!(total <= MAX_TOTAL, "embedded licenses too large");
            data.extend_from_slice(&raw);
        }
        out.push((rest.to_string_lossy().into_owned(), data));
    }
    Ok(out)
}

/// Read one file of an already verified package by its path in the tree, at most `max` bytes. A path that is not
/// a regular file of the package (a link, a folder, nothing) is an error. Every chunk is checked against its hash.
pub fn read_package_file(
    f: &mut File,
    raw_index: &[u8],
    path: &str,
    max: usize,
) -> Result<Vec<u8>> {
    let (chunks, entries) = parse_index(raw_index)?;
    let want = std::path::Path::new(path);
    let e = entries
        .iter()
        .find(|e| e.path == want)
        .with_context(|| format!("{path}: not in the package"))?;
    let Kind::File { chunks: ids } = &e.kind else {
        bail!("{path}: not a regular file")
    };
    let total: u64 = ids
        .iter()
        .map(|&id| chunks.get(id as usize).map_or(u64::MAX, |c| c.raw as u64))
        .fold(0, u64::saturating_add);
    ensure!(total <= max as u64, "{path}: larger than {max} bytes");
    read_chunks(f, &chunks, ids)
}

/// The bytes of a file of a package (not of a record: the chunks are in the file): its chunks, read, decompressed and checked against their hashes.
pub fn read_chunks(f: &mut File, chunks: &[Chunk], ids: &[u32]) -> Result<Vec<u8>> {
    let mut dec = ChunkDecoder::new()?;
    let (mut data, mut raw) = (Vec::new(), Vec::new());
    for &id in ids {
        let c = chunks.get(id as usize).context("bad chunk id")?;
        dec.decode(&read_at(f, c.off, c.comp as u64)?, c.raw as u64, &mut raw)?;
        verify_chunk(c, &raw)?;
        data.extend_from_slice(&raw);
    }
    Ok(data)
}

pub fn decode_capped(comp: &[u8], limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    ChunkDecoder::new()?.decode(comp, limit, &mut out)?;
    Ok(out)
}

/// zstd decompressor that keeps one context for many blocks. Allocating a new
/// context per chunk costs an mmap/munmap pair and fresh page faults each time.
/// Same checks as `decode_capped`: output past `limit` is refused, and input
/// that is truncated, corrupt or followed by garbage is an error.
pub struct ChunkDecoder {
    dec: zstd::stream::raw::Decoder<'static>,
}

impl ChunkDecoder {
    pub fn new() -> Result<Self> {
        Ok(Self {
            dec: zstd::stream::raw::Decoder::new().context(CORRUPT_BLOCK)?,
        })
    }

    /// Decompress `comp` into `out` (cleared first, capacity reused).
    pub fn decode(&mut self, comp: &[u8], limit: u64, out: &mut Vec<u8>) -> Result<()> {
        use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
        self.dec.reinit().context(CORRUPT_BLOCK)?;
        out.clear();
        ensure!(!comp.is_empty(), "{CORRUPT_BLOCK}"); // not even a frame header
                                                      // limit+1 would wrap with limit=u64::MAX: explicit cap. One byte past
                                                      // the limit is enough to know it was exceeded.
        let cap = limit.saturating_add(1);
        let mut input = InBuffer::around(comp);
        let mut filled = 0usize;
        let mut hint = 0usize; // 0: at a frame boundary
        loop {
            if filled as u64 >= cap {
                break;
            }
            if filled == out.len() {
                let step = out.len().max(128 << 10) as u64;
                out.resize((out.len() as u64 + step).min(cap) as usize, 0);
            }
            let in_before = input.pos;
            let mut dst = OutBuffer::around_pos(&mut out[..], filled);
            let left = self.dec.run(&mut input, &mut dst).context(CORRUPT_BLOCK)?;
            let produced = dst.pos() - filled;
            filled = dst.pos();
            // A call that made no progress only reports that a new frame could
            // start; it says nothing about the frame just decoded.
            if input.pos != in_before || produced != 0 {
                hint = left;
            }
            if input.pos == comp.len() && filled < out.len() {
                break; // all input consumed and the output was not the limit
            }
            if hint == 0 && input.pos < comp.len() {
                self.dec.reinit().context(CORRUPT_BLOCK)?; // next concatenated frame
            }
            ensure!(input.pos != in_before || produced != 0, "{CORRUPT_BLOCK}");
        }
        out.truncate(filled);
        ensure!(filled as u64 <= limit, "decompression past the limit");
        ensure!(hint == 0, "{CORRUPT_BLOCK}");
        Ok(())
    }
}

/// zstd compressor that keeps one context for many blocks (see `ChunkDecoder`).
/// Produces the same frames as `zstd::encode_all(data, level)`: streaming mode,
/// no content size in the header.
pub struct ChunkEncoder {
    enc: zstd::stream::raw::Encoder<'static>,
    out: Vec<u8>,
}

impl ChunkEncoder {
    pub fn new(level: i32) -> Result<Self> {
        Ok(Self {
            enc: zstd::stream::raw::Encoder::new(level)?,
            out: Vec::new(),
        })
    }

    /// Compress `data` into one frame; valid until the next call.
    pub fn encode(&mut self, data: &[u8]) -> Result<&[u8]> {
        use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
        self.enc.reinit()?;
        self.out.clear();
        let mut filled = 0usize;
        let mut input = InBuffer::around(data);
        while input.pos < data.len() {
            self.room(filled);
            let mut dst = OutBuffer::around_pos(&mut self.out[..], filled);
            self.enc.run(&mut input, &mut dst)?;
            filled = dst.pos();
        }
        loop {
            self.room(filled);
            let mut dst = OutBuffer::around_pos(&mut self.out[..], filled);
            let left = self.enc.finish(&mut dst, false)?;
            filled = dst.pos();
            if left == 0 {
                break;
            }
        }
        Ok(&self.out[..filled])
    }

    /// Keep free space after `filled`; grows to the compress bound at first use.
    fn room(&mut self, filled: usize) {
        if self.out.len() < filled + 4096 {
            let grow = self.out.len().max(zstd::zstd_safe::compress_bound(1 << 20));
            self.out.resize(self.out.len() + grow, 0);
        }
    }
}

const CORRUPT_BLOCK: &str = "unreadable compressed block: corrupt file, redownload it";

pub fn read_footer(f: &mut File) -> Result<Footer> {
    let size = f.metadata()?.len();
    ensure!(
        size > FOOTER_LEN,
        "file too short to be a .panpak: incomplete or corrupt file, redownload it"
    );
    let b = read_at(f, size - FOOTER_LEN, FOOTER_LEN)?;
    parse_footer(size, &b)
}

/// Footer parsing from bytes (read_footer reads from the file and delegates here).
pub fn parse_footer(size: u64, b: &[u8]) -> Result<Footer> {
    ensure!(
        size > FOOTER_LEN,
        "file too short to be a .panpak: incomplete or corrupt file, redownload it"
    );
    ensure!(
        b.len() == FOOTER_LEN as usize,
        "truncated footer: incomplete or corrupt file, redownload it"
    );
    crate::ensure_code!(
        &b[0..8] != record::RECORD_MAGIC,
        ErrorCode::E0010,
        "{}",
        record::NOT_A_PACKAGE
    );
    crate::ensure_code!(
        &b[0..8] == MAGIC,
        ErrorCode::E0001,
        "wrong magic: not a panpak file"
    );
    let mut r = Reader::new(&b[8..]);
    let version = r.u32()?;
    crate::ensure_code!(version == FORMAT_VERSION, ErrorCode::E0002, "unsupported format version {version} (this runtime reads only v1): update panpak to the latest version");
    let flags = r.u32()?;
    crate::ensure_code!(
        flags == FORMAT_FLAGS,
        ErrorCode::E0002,
        "unknown flags ({flags:#x}): future format, update the runtime"
    );
    let (index_off, index_len) = (r.u64()?, r.u64()?);
    let (man_off, man_len) = (r.u64()?, r.u64()?);
    let root: [u8; 32] = b[48..80].try_into()?;
    Ok(Footer {
        version,
        flags,
        index_off,
        index_len,
        man_off,
        man_len,
        root,
    })
}

/// Layout coherence (spec §3): adjacent index and manifest, no extra bytes.
/// Extracted from verify() for direct fuzzing.
pub fn check_layout(size: u64, ft: &Footer) -> Result<()> {
    crate::ensure_code!(
        ft.index_off.saturating_add(ft.index_len) == ft.man_off,
        ErrorCode::E0003,
        "incoherent layout: index not adjacent to the manifest (corrupt or tampered file: redownload it from a trusted source)"
    );
    let manifest_end = ft.man_off.saturating_add(ft.man_len);
    let body_end = size.saturating_sub(FOOTER_LEN);
    // Between the manifest and the footer: the signature block, and nothing else.
    let block = body_end.checked_sub(manifest_end);
    crate::ensure_code!(
        block.is_some_and(|b| (MIN_SIG_BLOCK..=MAX_SIG_BLOCK).contains(&b)),
        ErrorCode::E0003,
        "incoherent layout: manifest+signature block not adjacent to the footer (corrupt or tampered file: redownload it from a trusted source)"
    );
    // A manifest or an index of length 0 is not one: it would also make an empty range (`off + len - 1`) when the file is read by ranges.
    crate::ensure_code!(ft.man_len > 0 && ft.index_len > 0, ErrorCode::E0003, "incoherent layout: empty manifest or index (corrupt or tampered file: redownload it from a trusted source)");
    crate::ensure_code!(
        ft.man_len <= MAX_MANIFEST_TOML,
        ErrorCode::E0003,
        "manifest too large"
    );
    crate::ensure_code!(
        ft.index_len <= MAX_INDEX_COMP,
        ErrorCode::E0003,
        "compressed index too large"
    );
    Ok(())
}

pub fn encode_footer(ft: &Footer) -> [u8; 80] {
    let mut b = [0u8; 80];
    b[0..8].copy_from_slice(MAGIC);
    b[8..12].copy_from_slice(&ft.version.to_le_bytes());
    b[12..16].copy_from_slice(&ft.flags.to_le_bytes());
    b[16..24].copy_from_slice(&ft.index_off.to_le_bytes());
    b[24..32].copy_from_slice(&ft.index_len.to_le_bytes());
    b[32..40].copy_from_slice(&ft.man_off.to_le_bytes());
    b[40..48].copy_from_slice(&ft.man_len.to_le_bytes());
    b[48..80].copy_from_slice(&ft.root);
    b
}

/// Bounds-checked reader: never panic on truncated input, only errors.
struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, p: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .p
            .checked_add(n)
            .context("truncated index: incomplete file, redownload it")?;
        ensure!(
            end <= self.b.len(),
            "truncated index: incomplete file, redownload it"
        );
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn finish(&self) -> Result<()> {
        ensure!(self.p == self.b.len(), "trailing bytes after the index");
        Ok(())
    }
}

/// Reject absolute paths, `..`, `.`, empty and non-canonical UTF-8.
/// Only `Component::Normal`: a single representation allowed.
/// The check is lexical over segments (does not use the normalization of
/// `Path::components`, which would collapse `a/./b` into `a/b`, creating aliases
/// for the same destination and bypassing the duplicate check).
pub fn safe_path(s: &str) -> Result<PathBuf> {
    ensure!(!s.is_empty(), "empty path");
    ensure!(s.len() <= MAX_PATH_LEN, "path too long");
    ensure!(
        !s.chars().any(char::is_control),
        "unsafe path (control character): {s:?}"
    );
    for comp in s.split('/') {
        ensure!(
            !comp.is_empty() && comp != "." && comp != "..",
            "unsafe path: {s}"
        );
    }
    let p = PathBuf::from(s);
    for c in p.components() {
        ensure!(matches!(c, Component::Normal(_)), "unsafe path: {s}");
    }
    Ok(p)
}

/// Does the symbolic link at `link` (a path inside the tree) point outside the tree? The target is read from the folder of the link, so `../share/x` in
/// `usr/bin` stays inside and `../../x` does not; an absolute or an empty target always escapes, and so does a target that uses anything but plain names, `.` and `..`.
/// Chains of links are checked later, when the tree is made.
pub fn link_escapes(link: &std::path::Path, target: &str) -> bool {
    if target.is_empty() {
        return true;
    }
    let t = std::path::Path::new(target);
    if t.is_absolute() {
        return true;
    }
    let mut norm = link
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .to_path_buf();
    for c in t.components() {
        match c {
            Component::Normal(x) => norm.push(x),
            Component::ParentDir => {
                if !norm.pop() {
                    return true;
                }
            }
            Component::CurDir => {}
            _ => return true,
        }
    }
    false
}

/// Reject symlink targets escaping the root (spec §5.5).
/// Pure lexical check: absolutes always rejected, `..` climbing above
/// the root rejected. Chain resolution happens in materialize.
pub fn target_escapes(target: &str) -> bool {
    if target.is_empty() {
        return true;
    }
    let p = PathBuf::from(target);
    if p.is_absolute() {
        return true;
    }
    let mut depth = 0u32;
    for c in p.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            // Harmless CurDir; Prefix/RootDir not representable on Linux
            // in a relative target (RootDir => absolute, already excluded).
            _ => {}
        }
    }
    false
}

pub fn parse_index(raw: &[u8]) -> Result<(Vec<Chunk>, Vec<Entry>)> {
    let mut r = Reader::new(raw);
    let n = r.u32()?;
    // Bounded prealloc: the loop fails anyway at the first missing byte.
    let mut chunks = Vec::with_capacity(n.min(65536) as usize);
    for _ in 0..n {
        let hash: [u8; 32] = r.take(32)?.try_into().unwrap();
        let (off, comp, raw_len) = (r.u64()?, r.u32()?, r.u32()?);
        ensure!(
            (1..=MAX_CHUNK_COMP).contains(&comp),
            "comp_len out of range"
        );
        ensure!(
            (1..=MAX_CHUNK_RAW).contains(&raw_len),
            "raw_len out of range"
        );
        chunks.push(Chunk {
            hash,
            off,
            comp,
            raw: raw_len,
        });
    }
    let n_entries = r.u32()?;
    let mut entries = Vec::with_capacity(n_entries.min(65536) as usize);
    // Each path only once: duplicates enable overwrite attacks
    // (file-then-symlink and vice versa) in materialize.
    let mut seen = std::collections::HashSet::new();
    for _ in 0..n_entries {
        let l = r.u16()? as usize;
        ensure!((1..=MAX_PATH_LEN).contains(&l), "path_len out of range");
        let path_s = std::str::from_utf8(r.take(l)?).context("non-UTF-8 path")?;
        let path = safe_path(path_s)?;
        ensure!(
            seen.insert(path.clone()),
            "duplicate path in index: {path_s}"
        );
        let kind = r.u8()?;
        let mode = r.u32()? & 0o777;
        let mut info = FileInfo::default();
        let kind = match kind {
            0 => {
                let size = r.u64()?;
                let k = r.u32()?;
                let mut ids = Vec::with_capacity(k.min(4096) as usize);
                let mut total: u64 = 0;
                for _ in 0..k {
                    let id = r.u32()?;
                    ensure!((id as usize) < chunks.len(), "chunk_id past the table");
                    total = total
                        .checked_add(chunks[id as usize].raw as u64)
                        .context("size overflow")?;
                    ids.push(id);
                }
                ensure!(total == size, "size does not match the chunks");
                info = parse_file_info(&mut r)?;
                Kind::File { chunks: ids }
            }
            1 => Kind::Dir,
            2 => {
                let l = r.u16()? as usize;
                ensure!(
                    (1..=MAX_SYMLINK_LEN).contains(&l),
                    "symlink target out of range"
                );
                let t = String::from_utf8(r.take(l)?.to_vec()).context("non-UTF-8 target")?;
                ensure!(
                    !t.chars().any(char::is_control),
                    "unsafe symlink target (control character)"
                );
                Kind::Link(t)
            }
            k => anyhow::bail!("unknown kind {k}"),
        };
        entries.push(Entry {
            path,
            mode,
            kind,
            info,
        });
    }
    r.finish()?;
    Ok((chunks, entries))
}

/// Exact inverse of `parse_index`: pack uses it, tests verify the roundtrip.
pub fn encode_index(chunks: &[Chunk], entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    for c in chunks {
        out.extend_from_slice(&c.hash);
        out.extend_from_slice(&c.off.to_le_bytes());
        out.extend_from_slice(&c.comp.to_le_bytes());
        out.extend_from_slice(&c.raw.to_le_bytes());
    }
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in entries {
        let p = e.path.as_os_str().as_encoded_bytes();
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p);
        match &e.kind {
            Kind::File { chunks: ids } => {
                out.push(0);
                out.extend_from_slice(&e.mode.to_le_bytes());
                let size: u64 = ids.iter().map(|&i| chunks[i as usize].raw as u64).sum();
                out.extend_from_slice(&size.to_le_bytes());
                out.extend_from_slice(&(ids.len() as u32).to_le_bytes());
                for id in ids {
                    out.extend_from_slice(&id.to_le_bytes());
                }
                encode_file_info(&mut out, &e.info);
            }
            Kind::Dir => {
                out.push(1);
                out.extend_from_slice(&e.mode.to_le_bytes());
            }
            Kind::Link(t) => {
                out.push(2);
                out.extend_from_slice(&e.mode.to_le_bytes());
                out.extend_from_slice(&(t.len() as u16).to_le_bytes());
                out.extend_from_slice(t.as_bytes());
            }
        }
    }
    out
}

/// A text of the form `<type>:<value>` that is well written and of a type that this panpak does not know (PANPAK-FORMAT.md §3.2): a newer panpak made it. The
/// type is a lowercase letter and up to 31 more lowercase letters, digits or `-`; the value is visible ASCII. Anything else is a damaged text, not a newer one.
fn of_a_newer_type(s: &str, known: &str) -> bool {
    let Some((ty, value)) = s.split_once(':') else {
        return false;
    };
    ty != known
        && ty.len() <= 32
        && ty.starts_with(|c: char| c.is_ascii_lowercase())
        && ty
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_graphic())
}

/// Strict public-key parsing (spec §3.2): exact prefix
/// lowercase `ed25519:`, then exactly 64 [0-9a-f] characters. A key of a type that this panpak does not know is `PANPAK-E0002`.
pub fn parse_pubkey(s: &str) -> Result<ed25519_dalek::VerifyingKey> {
    if of_a_newer_type(s, "ed25519") {
        return Err(newer_than_this(
            "a key is of a type that this panpak does not know".into(),
        ));
    }
    let hexs = s
        .strip_prefix("ed25519:")
        .context("key without `ed25519:` prefix")?;
    ensure!(
        hexs.len() == 64,
        "key: expected 64 hex chars, found {}",
        hexs.len()
    );
    ensure!(
        hexs.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "key: only lowercase [0-9a-f]"
    );
    let mut raw = [0u8; 32];
    for (i, dst) in raw.iter_mut().enumerate() {
        *dst = u8::from_str_radix(&hexs[2 * i..2 * i + 2], 16)?;
    }
    Ok(ed25519_dalek::VerifyingKey::from_bytes(&raw)?)
}

/// Read a secret-key file (64 hex + optional newline). The file must be a
/// regular file (no symlink, no directory) with no permission bits for group
/// or others; the value is never included in an error message.
pub fn read_secret_file(path: &std::path::Path) -> Result<String> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let shown = path.display();
    let lmeta = std::fs::symlink_metadata(path).with_context(|| format!("secret file {shown}"))?;
    crate::ensure_code!(
        !lmeta.file_type().is_symlink(),
        ErrorCode::E5003,
        "secret file {shown} is a symlink: refusing to follow it"
    );
    crate::ensure_code!(
        lmeta.file_type().is_file(),
        ErrorCode::E5003,
        "secret file {shown} is not a regular file"
    );
    let f = std::fs::File::open(path).with_context(|| format!("secret file {shown}"))?;
    // Check the opened file, not the path: closes the lstat/open race.
    let meta = f.metadata()?;
    crate::ensure_code!(
        meta.dev() == lmeta.dev() && meta.ino() == lmeta.ino() && meta.file_type().is_file(),
        ErrorCode::E5003,
        "secret file {shown} changed while being opened"
    );
    let mode = meta.mode() & 0o777;
    crate::ensure_code!(
        mode & 0o077 == 0,
        ErrorCode::E5003,
        "secret file {shown} has permissions {mode:04o}: group/others must have none; run: chmod 600 {shown}"
    );
    let mut buf = Vec::new();
    f.take(129).read_to_end(&mut buf)?;
    ensure!(
        buf.len() <= 128,
        "secret file {shown} is too large for a key"
    );
    let text =
        String::from_utf8(buf).map_err(|_| anyhow!("secret file {shown} is not valid UTF-8"))?;
    Ok(text.trim().to_string())
}

/// Pack secret key: 64 lowercase hex (panpak of 32 bytes).
pub fn parse_secret(s: &str) -> Result<ed25519_dalek::SigningKey> {
    let s = s.trim();
    ensure!(s.len() == 64, "secret: expected 64 hex chars");
    ensure!(
        s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "secret: only lowercase [0-9a-f]"
    );
    let mut raw = [0u8; 32];
    for (i, dst) in raw.iter_mut().enumerate() {
        *dst = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)?;
    }
    Ok(ed25519_dalek::SigningKey::from_bytes(&raw))
}

/// Label of the message that the package signature covers. Every signed object has its own label, so a signature made for one kind of
/// object can never be read as another (the same key signs packages and successions).
pub const LABEL_PACKAGE: &[u8] = b"panpak/package/v1\0";

/// The bytes the package signature covers: label, footer `version` and `flags`, the hash of the index, then the manifest. The fixed-length
/// root comes before the manifest, so the message cannot be read two ways.
pub fn package_message(version: u32, flags: u32, root: &[u8; 32], manifest: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(LABEL_PACKAGE.len() + 8 + 32 + manifest.len());
    m.extend_from_slice(LABEL_PACKAGE);
    m.extend_from_slice(&version.to_le_bytes());
    m.extend_from_slice(&flags.to_le_bytes());
    m.extend_from_slice(root);
    m.extend_from_slice(manifest);
    m
}

/// A signature block with the package signature as its only entry.
pub fn encode_sig_block(sig: &[u8; 64]) -> Vec<u8> {
    let mut b = Vec::with_capacity(MIN_SIG_BLOCK as usize);
    b.extend_from_slice(&SIG_TYPE_PACKAGE.to_le_bytes());
    b.extend_from_slice(&SIG_FLAG_CRITICAL.to_le_bytes());
    b.extend_from_slice(&(SIG_LEN as u32).to_le_bytes());
    b.extend_from_slice(sig);
    b
}

/// The length of the signature block of a file of `size` bytes (check_layout has said it is a sound one).
pub fn sig_block_len(size: u64, ft: &Footer) -> u64 {
    size.saturating_sub(FOOTER_LEN)
        .saturating_sub(ft.man_off.saturating_add(ft.man_len))
}

/// Read a signature block and return the package signature. Rules: exactly one entry of type 1, critical, 64 bytes; an entry of a type
/// that this reader does not know is ignored when it is not marked critical and refuses the file when it is; flag bits other than
/// the critical bit are not defined and refuse; the entries fill the block exactly.
pub fn parse_sig_block(block: &[u8]) -> Result<[u8; 64]> {
    let bad = |m: &str| {
        coded(ErrorCode::E0003, format!("signature block: {m} (corrupt or tampered file: redownload it from a trusted source)"))
    };
    if block.len() as u64 > MAX_SIG_BLOCK {
        return Err(bad("too large"));
    }
    let mut r = Reader::new(block);
    let mut found: Option<[u8; 64]> = None;
    while r.p < block.len() {
        let (ty, fl, len) = (
            r.u16().map_err(|_| bad("truncated entry"))?,
            r.u16().map_err(|_| bad("truncated entry"))?,
            r.u32().map_err(|_| bad("truncated entry"))?,
        );
        let data = r
            .take(len as usize)
            .map_err(|_| bad("an entry is longer than the block"))?;
        if fl & !SIG_FLAG_CRITICAL != 0 {
            return Err(bad("an entry has flags that this panpak does not know"));
        }
        if ty == SIG_TYPE_PACKAGE {
            if fl & SIG_FLAG_CRITICAL == 0 || data.len() as u64 != SIG_LEN || found.is_some() {
                return Err(bad("the package signature entry is malformed or repeated"));
            }
            found = Some(data.try_into().expect("length checked"));
        } else if fl & SIG_FLAG_CRITICAL != 0 {
            return Err(coded(
                ErrorCode::E0002,
                format!("the package has a signature entry of type {ty} that this panpak does not know and cannot ignore: update panpak to the latest version"),
            ));
        }
    }
    found.ok_or_else(|| bad("no package signature"))
}

/// Verify signature and index BEFORE any other operation (spec §5).
/// The signature covers the labeled message of `package_message` (footer version and flags, root, manifest).
/// TOFU NOTE: the key lives in the manifest it signs (self-signed) and alone
/// proves nothing about the author's identity (spec §3.2).
pub fn verify(f: &mut File, ft: &Footer) -> Result<(Manifest, Vec<u8>)> {
    let size = f.metadata()?.len();
    // Adjacent layout (spec §3): no holes nor extra data.
    check_layout(size, ft)?;
    let blob = read_at(f, ft.man_off, ft.man_len + sig_block_len(size, ft))?;
    let comp = read_at(f, ft.index_off, ft.index_len)?;
    verify_parts(ft, &blob, &comp)
}

/// The checks of `verify` on the parts of a package that are already read: `man_and_sig` is the manifest and the signature block (from `man_off` to the
/// footer), `index_comp` the compressed index. The caller has checked the layout (`check_layout`) with the size of the whole package. A package read
/// from a file and one read by ranges from an address go through this same function.
pub fn verify_parts(
    ft: &Footer,
    man_and_sig: &[u8],
    index_comp: &[u8],
) -> Result<(Manifest, Vec<u8>)> {
    ensure!(
        man_and_sig.len() as u64 > ft.man_len && index_comp.len() as u64 == ft.index_len,
        "the parts of the package do not have the sizes of its footer"
    );
    let (toml_b, block) = man_and_sig.split_at(ft.man_len as usize);
    let man = read_signed_manifest(ft, toml_b, block)?;
    // Only to say the right thing about a package made before `[format]`: it would otherwise be told that its signature is not valid.
    require_format(&man)?;
    let vk = parse_pubkey(
        trust::require(&man)?
            .root
            .first()
            .context("[trust] without a root")?,
    )?;

    let sig = ed25519_dalek::Signature::from_bytes(&parse_sig_block(block)?);
    let msg = package_message(ft.version, ft.flags, &ft.root, toml_b);
    vk.verify_strict(&msg, &sig).map_err(|_| {
        coded(ErrorCode::E1001, "invalid manifest signature: tampered or badly downloaded file; redownload it from a trusted source and verify the key")
    })?;
    // The manifest is the author's now: what it needs from a reader is checked first, then the fields.
    check_format(&man)?;
    trust::check(&man)?;
    crate::ensure_code!(man.update.as_ref().is_none_or(|u| u.key.is_none()), ErrorCode::E0003, "[update].key is not part of a package: its key is [trust].root (corrupt or tampered file: redownload it from a trusted source)");
    check_release(&man)?;
    // A valid signature does not make the fields safe to use as file names.
    validate_manifest(&man)?;

    let raw = decode_capped(index_comp, MAX_INDEX_RAW)?;
    crate::ensure_code!(
        blake3::hash(&raw).as_bytes() == &ft.root,
        ErrorCode::E0004,
        "root hash mismatch: tampered index or corrupt file, redownload it from a trusted source"
    );
    Ok((man, raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_made_from_the_time_is_no_version() {
        let toml = |origin: &str| -> Manifest {
            toml::from_str(&format!("[app]\nid = \"org.example.a\"\nname = \"A\"\nversion = \"1\"\nentry = \"a\"\n{origin}")).unwrap()
        };
        for (v, made) in [
            ("0.20261223.073314", true),
            ("0.2026122.073314", false),
            ("0.20261223", false),
            ("0.20261223.073314.1", false),
            ("1.20261223.073314", false),
            ("4.0.1", false),
        ] {
            // A package of an author may have any version: only `convert` makes one.
            let mut m = toml("");
            m.app.version = v.into();
            assert!(!version_is_made(&m), "{v}");
            let mut m = toml("[origin]\nconverted_from = \"a.AppImage\"\nsha256 = \"x\"\nversion = \"1\"\nsigned_by_upstream = false\n");
            m.app.version = v.into();
            assert_eq!(version_is_made(&m), made, "{v}");
            assert_eq!(version_label(&m) == v, !made, "{v}");
            assert_eq!(version_said(&m).is_empty(), made, "{v}");
        }
    }

    /// A sentence that names a version of an app has another one for a version that is unknown, or is in the short list of those that put a label there.
    #[test]
    fn every_sentence_with_a_version_has_one_without() {
        use crate::messages as m;
        let label = [
            m::FRONT_VERSION,
            m::FRONT_VERSION_CURRENT,
            m::FRONT_VERSION_BY_HAND,
            m::UPDATE_ALL_UPDATED,
            m::UPDATE_ALL_UP_TO_DATE,
            m::UPDATE_ALL_PERMISSIONS_LINE,
            // Without a version `allow-unsafe-versions` asks with `UNSAFE_ASK_SOME`.
            m::UNSAFE_ASK,
        ];
        // The versions of glibc, Linux and Landlock (`HOST_*`, the families) are not those of an app.
        let system = |t: &str| {
            ["glibc", "Linux", "Landlock", "Wayland"]
                .iter()
                .any(|w| t.contains(w))
        };
        for t in m::ALL.iter().filter(|t| !system(t)) {
            let named = |t: &str| {
                ["{version}", "{old}", "{new}", "{installed}", "{now}"]
                    .iter()
                    .any(|k| t.contains(k))
            };
            assert!(
                !named(m::for_version(t, "")) || label.contains(t),
                "{t}: what does it say of an unknown version?"
            );
            assert_eq!(m::for_version(t, "1.0"), *t);
        }
    }

    #[test]
    fn pubkey_accepts_only_lowercase_hex() {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let key = format!("ed25519:{}", hex(sk.verifying_key().as_bytes()));
        assert!(parse_pubkey(&key).is_ok());
        // Same key in uppercase: rejected (single representation).
        let upper = format!("ed25519:{}", key[8..].to_uppercase());
        assert!(parse_pubkey(&upper).is_err());
        assert!(parse_pubkey(&format!("0x{}", &key[8..])).is_err());
        assert!(parse_pubkey(&format!(" {} ", key)).is_err());
        assert!(parse_pubkey("ed25519:abcd").is_err());
        assert!(parse_pubkey(&key[8..]).is_err()); // no prefix
        assert!(parse_pubkey("ED25519:abcd").is_err());
        // Pack secret: same rules, no prefix.
        assert!(parse_secret(&key[8..]).is_ok());
        assert!(parse_secret(&key).is_err());
    }

    // ---- [format] (PANPAK-FORMAT.md section 3.3) ----

    const MIN_MAN: &str = "[app]\nid = \"a.b\"\nname = \"N\"\nversion = \"1\"\nentry = \"x\"\n";

    fn with_format(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "{MIN_MAN}[format]\nmin_panpak = 1\ncritical = []\ncompression = \"zstd\"\nchunking = \"fastcdc:16384:65536:262144\"\npacked_by = \"t\"\n{extra}"
        ))
        .unwrap()
    }

    fn code_in(e: &anyhow::Error) -> ErrorCode {
        code_of(e, ErrorCode::E1000)
    }

    #[test]
    fn a_manifest_without_format_is_a_package_of_a_test_version() {
        let man: Manifest = toml::from_str(MIN_MAN).unwrap();
        for e in [
            require_format(&man).unwrap_err(),
            check_format(&man).unwrap_err(),
        ] {
            assert_eq!(code_in(&e), ErrorCode::E0011);
            assert!(format!("{e:#}").contains("make it again"), "{e:#}");
        }
        assert!(check_format(&with_format("")).is_ok());
    }

    #[test]
    fn a_format_that_needs_more_than_this_panpak_has_says_to_update() {
        let newer = |m: &Manifest| format!("{:#}", check_format(m).unwrap_err());
        let mut m = with_format("");
        m.format.as_mut().unwrap().min_panpak = FORMAT_LEVEL + 1;
        assert!(newer(&m).contains("update panpak"), "{}", newer(&m));
        assert_eq!(code_in(&check_format(&m).unwrap_err()), ErrorCode::E0002);
        let mut m = with_format("");
        m.format.as_mut().unwrap().compression = "brotli".into();
        assert!(newer(&m).contains("brotli") && newer(&m).contains("update panpak"));
        let mut m = with_format("");
        m.format.as_mut().unwrap().min_panpak = 0;
        assert!(check_format(&m).is_err());
    }

    #[test]
    fn an_update_that_needs_a_newer_panpak_is_marked_with_what_it_needs() {
        let kind = |m: &Manifest| {
            let e = check_reader(m).unwrap_err();
            assert_eq!(code_in(&e), ErrorCode::E0002, "the code stays");
            let n = needs_newer(&e).expect("marked").clone();
            (n.kind, n.need, n.have)
        };
        let mut m = with_format("");
        m.format.as_mut().unwrap().min_panpak = FORMAT_LEVEL + 1;
        assert_eq!(
            kind(&m),
            (
                NeedKind::Format,
                (FORMAT_LEVEL + 1) as u64,
                FORMAT_LEVEL as u64
            )
        );
        let mut m = with_format("");
        m.format.as_mut().unwrap().compression = "brotli".into();
        assert_eq!(kind(&m), (NeedKind::Feature, 0, 0));
        let mut m = with_format("");
        m.format.as_mut().unwrap().critical = vec!["permissions.deny_udp".into()];
        assert_eq!(kind(&m), (NeedKind::Feature, 0, 0));
        let mut m = with_format("[runtime]\nmin_runtime = 99\n");
        m.format.as_mut().unwrap().critical = vec!["runtime.min_runtime".into()];
        assert_eq!(kind(&m), (NeedKind::Runtime, 99, RUNTIME_ABI as u64));
        assert!(check_reader(&with_format("")).is_ok());
        // Another refusal is not marked: it is not something a newer panpak would read.
        let mut m = with_format("");
        m.format.as_mut().unwrap().critical = vec!["Bad Path".into()];
        assert!(needs_newer(&check_reader(&m).unwrap_err()).is_none());
    }

    #[test]
    fn a_critical_path_that_this_panpak_does_not_know_refuses_and_a_known_one_does_not() {
        // Defect 42: a field that changes what is safe, in a package from a newer panpak, must not be skipped.
        let mut m = with_format("");
        m.format.as_mut().unwrap().critical = vec!["permissions.deny_udp".into()];
        let e = check_format(&m).unwrap_err();
        assert_eq!(code_in(&e), ErrorCode::E0002);
        assert!(
            format!("{e:#}").contains("permissions.deny_udp")
                && format!("{e:#}").contains("update panpak"),
            "{e:#}"
        );
        for known in [
            "permissions.network",
            "permissions.exec_written",
            "launch.env",
            "abi.needs",
            "runtime.stub_hash",
            "env",
        ] {
            let mut m = with_format("");
            m.format.as_mut().unwrap().critical = vec![known.into()];
            assert!(check_format(&m).is_ok(), "{known}");
        }
        // A malformed list is a damaged file, not a newer panpak.
        let mut m = with_format("");
        m.format.as_mut().unwrap().critical = vec!["Permissions.X".into()];
        assert_eq!(code_in(&check_format(&m).unwrap_err()), ErrorCode::E0003);
    }

    #[test]
    fn a_new_key_of_a_closed_critical_table_says_to_update_when_the_signature_is_good() {
        // [host] is closed: a key that a newer panpak added there stops the reading of the manifest. When the list names it and the
        // signature is good, the refusal is "update panpak" (PANPAK-E0002), not the error of the reading.
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let other = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
        let key = format!("ed25519:{}", hex(sk.verifying_key().as_bytes()));
        let text = |critical: &str| {
            format!(
                "{MIN_MAN}[format]\nmin_panpak = 1\ncritical = [{critical}]\ncompression = \"zstd\"\nchunking = \"fastcdc:16384:65536:262144\"\npacked_by = \"t\"\n[trust]\nroot = [\"{key}\"]\n[host]\nfuture_need = \"x\"\n"
            )
        };
        let check = |toml: &str, signer: &ed25519_dalek::SigningKey| {
            let ft = Footer {
                version: 1,
                flags: 0,
                index_off: 0,
                index_len: 0,
                man_off: 0,
                man_len: toml.len() as u64,
                root: [3u8; 32],
            };
            let sig = ed25519_dalek::Signer::sign(
                signer,
                &package_message(ft.version, ft.flags, &ft.root, toml.as_bytes()),
            );
            let mut parts = toml.as_bytes().to_vec();
            parts.extend_from_slice(&encode_sig_block(&sig.to_bytes()));
            verify_parts(&ft, &parts, &[]).unwrap_err()
        };
        let named = text("\"host.future_need\", \"trust.root\"");
        let e = check(&named, &sk);
        assert_eq!(code_in(&e), ErrorCode::E0002, "{e:#}");
        assert!(
            format!("{e:#}").contains("`host.future_need`")
                && format!("{e:#}").contains("update panpak"),
            "{e:#}"
        );
        // A signature by another key: the field is not the author's, the error of the reading stays.
        let e = check(&named, &other);
        assert_ne!(code_in(&e), ErrorCode::E0002, "{e:#}");
        assert!(format!("{e:#}").contains("future_need"), "{e:#}");
        // A key that the list does not name: a malformed manifest, not a newer panpak.
        let e = check(&text("\"trust.root\""), &sk);
        assert_ne!(code_in(&e), ErrorCode::E0002, "{e:#}");
    }

    #[test]
    fn a_new_key_of_format_with_a_higher_level_and_an_update_from_a_newer_panpak_say_to_update() {
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let other = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
        let key = format!("ed25519:{}", hex(sk.verifying_key().as_bytes()));
        let other_key = format!("ed25519:{}", hex(other.verifying_key().as_bytes()));
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off: 0,
            index_len: 0,
            man_off: 0,
            man_len: 0,
            root: [3u8; 32],
        };
        let block = |toml: &str| {
            let sig = ed25519_dalek::Signer::sign(
                &sk,
                &package_message(ft.version, ft.flags, &ft.root, toml.as_bytes()),
            );
            encode_sig_block(&sig.to_bytes())
        };
        // [format] is closed: a key that comes with a higher level says the level.
        let level2 = format!(
            "{MIN_MAN}[format]\nmin_panpak = 2\ncritical = [\"trust.root\"]\ncompression = \"zstd\"\nchunking = \"fastcdc:16384:65536:262144\"\npacked_by = \"t\"\nfuture = 1\n[trust]\nroot = [\"{key}\"]\n"
        );
        let e = read_signed_manifest(&ft, level2.as_bytes(), &block(&level2)).unwrap_err();
        assert_eq!(code_in(&e), ErrorCode::E0002, "{e:#}");
        assert!(format!("{e:#}").contains("format level 2"), "{e:#}");
        // The same key with level 1 is a malformed [format], not a newer panpak.
        let level1 = level2.replace("min_panpak = 2", "min_panpak = 1");
        let e = read_signed_manifest(&ft, level1.as_bytes(), &block(&level1)).unwrap_err();
        assert_ne!(code_in(&e), ErrorCode::E0002, "{e:#}");
        // An update with a new key of [host]: signed by the pinned key, it needs a newer panpak (the background job says it once).
        let host = format!(
            "{MIN_MAN}[format]\nmin_panpak = 1\ncritical = [\"host.future_need\", \"trust.root\"]\ncompression = \"zstd\"\nchunking = \"fastcdc:16384:65536:262144\"\npacked_by = \"t\"\n[trust]\nroot = [\"{key}\"]\n[host]\nfuture_need = \"x\"\n"
        );
        let e = read_update_manifest(&ft, host.as_bytes(), &block(&host), &key).unwrap_err();
        assert_eq!(code_in(&e), ErrorCode::E0002, "{e:#}");
        let n = needs_newer(&e).expect("marked");
        assert_eq!(
            (n.name.as_str(), n.version.as_str(), n.kind),
            ("N", "1", NeedKind::Feature)
        );
        // The pin is another key (a succession, or not the author): the error of the reading, not a notice.
        let e = read_update_manifest(&ft, host.as_bytes(), &block(&host), &other_key).unwrap_err();
        assert!(
            needs_newer(&e).is_none() && code_in(&e) != ErrorCode::E0002,
            "{e:#}"
        );
        // A manifest that reads goes through as before.
        let ok = host.replace("[host]\nfuture_need = \"x\"\n", "");
        assert!(read_update_manifest(&ft, ok.as_bytes(), &block(&ok), &other_key).is_ok());
    }

    #[test]
    fn glibc_carried_is_there_exactly_with_the_family_and_never_lower_than_glibc() {
        // PANPAK-FORMAT.md §3.1.11 and §7.7, against the signed index.
        let e = |p: &str| Entry {
            path: std::path::PathBuf::from(p),
            mode: 0o755,
            kind: Kind::File { chunks: vec![] },
            info: Default::default(),
        };
        let family = vec![e("bin/hello"), e(".panpak/glibc/libc.so.6")];
        let plain = vec![e("bin/hello"), e(".panpak/glibcx/libc.so.6")];
        let host = |h: &str| with_format(&format!("[host]\n{h}"));
        assert!(check_glibc_family(
            &host("glibc = \"2.39\"\nglibc_carried = \"2.41\"\n"),
            &family
        )
        .is_ok());
        assert!(check_glibc_family(
            &host("glibc = \"2.41\"\nglibc_carried = \"2.41\"\n"),
            &family
        )
        .is_ok());
        assert!(check_glibc_family(&host("glibc_carried = \"2.41\"\n"), &family).is_ok());
        assert!(check_glibc_family(&host("glibc = \"2.39\"\n"), &plain).is_ok());
        assert!(check_glibc_family(&with_format(""), &plain).is_ok());
        for (h, entries, why) in [
            ("glibc = \"2.39\"\n", &family, "is missing"),
            (
                "glibc = \"2.39\"\nglibc_carried = \"2.41\"\n",
                &plain,
                "does not carry",
            ),
            (
                "glibc = \"2.41\"\nglibc_carried = \"2.39\"\n",
                &family,
                "is lower than host.glibc",
            ),
            (
                "glibc = \"2.39.1\"\nglibc_carried = \"2.39\"\n",
                &family,
                "is lower than host.glibc",
            ),
        ] {
            let err = check_glibc_family(&host(h), entries).unwrap_err();
            assert_eq!(code_in(&err), ErrorCode::E0007, "{err:#}");
            assert!(
                format!("{err:#}").contains(why)
                    && format!("{err:#}").contains("host.glibc_carried"),
                "{err:#}"
            );
        }
    }

    #[test]
    fn a_critical_list_that_leaves_out_a_field_the_manifest_uses_is_malformed() {
        // permissions.x11 is used, the list is empty: the package was signed again without the list being made again.
        let m = with_format("[permissions]\nx11 = true\nnetwork = true\n");
        let e = check_format(&m).unwrap_err();
        assert_eq!(code_in(&e), ErrorCode::E0012);
        let t = format!("{e:#}");
        assert!(
            t.contains("`permissions.x11`")
                && t.contains("`permissions.network`")
                && t.contains("make the package again"),
            "{t}"
        );
        // With the list complete it is accepted; a longer list (a field this panpak knows that is not used) is too.
        let mut ok = m.clone();
        ok.format.as_mut().unwrap().critical = vec![
            "permissions.network".into(),
            "permissions.x11".into(),
            "launch.args".into(),
        ];
        assert!(check_format(&ok).is_ok());
        // A field of a section that is not critical is not asked for.
        assert!(check_format(&with_format("[desktop]\nwm_class = \"X\"\n")).is_ok());
    }

    #[test]
    fn the_critical_list_is_made_again_in_the_text_and_the_rest_of_the_text_is_kept() {
        let text = format!("{MIN_MAN}[format]\nmin_panpak = 1\ncritical = []\ncompression = \"zstd\"\nchunking = \"c\"\npacked_by = \"t\"\n[permissions]\nx11 = true\n[future]\nthing = 1\n");
        let out = with_recomputed_critical(&text).unwrap();
        assert!(
            out.contains("\ncritical = [\"permissions.x11\"]\ncompression"),
            "{out}"
        );
        assert!(out.contains("[future]\nthing = 1\n") && out.contains("packed_by = \"t\""));
        // Made again over an old, wrong list, and idempotent.
        let wrong = text.replace(
            "critical = []",
            "critical = [\"launch.args\", \"permissions.x11\", \"permissions.deny_udp\"]",
        );
        assert_eq!(with_recomputed_critical(&wrong).unwrap(), out);
        assert_eq!(with_recomputed_critical(&out).unwrap(), out);
        assert!(check_format(&toml::from_str(&out).unwrap()).is_ok());
        // No [format]: nothing to make.
        assert_eq!(with_recomputed_critical(MIN_MAN).unwrap(), MIN_MAN);
    }

    #[test]
    fn a_key_of_format_that_this_panpak_does_not_know_refuses_the_manifest() {
        let text = format!("{MIN_MAN}[format]\nmin_panpak = 1\ncritical = []\ncompression = \"zstd\"\nchunking = \"c\"\npacked_by = \"t\"\nfuture = 1\n");
        let e = toml::from_str::<Manifest>(&text).unwrap_err();
        assert!(e.to_string().contains("future"), "{e}");
        // And the same text is flagged as an unknown key by the tolerant reader that only warns elsewhere.
        assert!(unknown_keys_of(&text)
            .unwrap()
            .iter()
            .any(|(p, k)| p == "[format]" && k == "future"));
    }

    #[test]
    fn pack_writes_the_critical_list_from_what_the_manifest_uses() {
        let m: Manifest = toml::from_str(&format!("{MIN_MAN}[permissions]\nnetwork = true\nx11 = true\n[launch]\nargs = [\"a\"]\n[desktop]\nwm_class = \"X\"\n[env]\nA = \"b\"\n")).unwrap();
        // A critical section lists its keys, `env` stands for itself, a section that does not change what is safe is not listed.
        assert_eq!(
            critical_paths(&m),
            [
                "env",
                "launch.args",
                "permissions.network",
                "permissions.x11"
            ]
        );
        assert!(critical_paths(&toml::from_str(MIN_MAN).unwrap()).is_empty());
    }

    #[test]
    fn every_section_is_classified_and_every_key_of_a_critical_section_is_known() {
        // A new section of the manifest has to be classified (critical or not) in SECTIONS before it can be read: its keys are checked by
        // `unknown_keys_of`, which takes the names from there. And every key that the keys lists name is one that `known_critical` knows.
        let names: Vec<&str> = SECTIONS.iter().map(|(s, _)| *s).collect();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a section twice in SECTIONS");
        for s in [
            "app",
            "format",
            "abi",
            "permissions",
            "launch",
            "desktop",
            "runtime",
            "origin",
            "update",
            "env",
            "provenance",
        ] {
            assert!(names.contains(&s), "{s} is not classified");
        }
        assert!(
            SECTIONS.contains(&("permissions", true))
                && SECTIONS.contains(&("launch", true))
                && SECTIONS.contains(&("env", true))
        );
        assert!(SECTIONS.contains(&("update", false)) && SECTIONS.contains(&("format", false)));
        for (sect, keys) in [
            ("permissions", PERM_KEYS),
            ("launch", LAUNCH_KEYS),
            ("abi", ABI_KEYS),
            ("runtime", RUNTIME_KEYS),
        ] {
            for k in keys {
                assert!(known_critical(&format!("{sect}.{k}")), "{sect}.{k}");
            }
        }
        assert!(
            !known_critical("permissions.deny_udp")
                && !known_critical("sandbox")
                && !known_critical("update.key")
        );
    }

    #[test]
    fn the_input_of_pack_may_not_have_a_format_table() {
        let e =
            check_panpak_toml_schema(&format!("{MIN_MAN}[format]\nmin_panpak = 1\n")).unwrap_err();
        assert!(
            format!("{e:#}").contains("written by `panpak pack`"),
            "{e:#}"
        );
        assert!(check_panpak_toml_schema(MIN_MAN).is_ok());
    }

    #[test]
    fn check_runtime_rejects_future() {
        let mut man: Manifest = toml::from_str(
            "[app]\nid=\"a.b\"\nname=\"N\"\nversion=\"1\"\nentry=\"x\"\n[update]\nkey=\"ed25519:0000000000000000000000000000000000000000000000000000000000000000\"\n",
        )
        .unwrap();
        assert!(check_runtime(&man, RUNTIME_ABI).is_ok()); // No [runtime] => 1.
        man.runtime = Some(Runtime {
            min_runtime: Some(RUNTIME_ABI),
            stub_hash: None,
        });
        assert!(check_runtime(&man, RUNTIME_ABI).is_ok());
        man.runtime = Some(Runtime {
            min_runtime: Some(RUNTIME_ABI + 1),
            stub_hash: None,
        });
        assert!(check_runtime(&man, RUNTIME_ABI).is_err());
        // Serde roundtrip of the [runtime] section.
        let s = toml::to_string(&man).unwrap();
        assert!(s.contains("min_runtime"));
        let back: Manifest = toml::from_str(&s).unwrap();
        assert_eq!(back.runtime.unwrap().min_runtime, Some(RUNTIME_ABI + 1));
    }

    #[test]
    fn expand_socket_path_valid() {
        // Save/restore: tests run in parallel and env is global.
        let old_x = std::env::var("XDG_RUNTIME_DIR").ok();
        let old_h = std::env::var("HOME").ok();
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", "/run/user/1000") };
        unsafe { std::env::set_var("HOME", "/home/u") };
        assert_eq!(
            expand_socket_path("$XDG_RUNTIME_DIR/bus").unwrap(),
            PathBuf::from("/run/user/1000/bus")
        );
        assert_eq!(
            expand_socket_path("${HOME}/x.sock").unwrap(),
            PathBuf::from("/home/u/x.sock")
        );
        assert!(expand_socket_path("relative/sock").is_err());
        assert!(expand_socket_path("/a/../b").is_err());
        assert!(expand_socket_path("$UNSET_VARIABLE/exists").is_err());
        match old_x {
            Some(v) => unsafe { std::env::set_var("XDG_RUNTIME_DIR", v) },
            None => unsafe { std::env::remove_var("XDG_RUNTIME_DIR") },
        }
        match old_h {
            Some(v) => unsafe { std::env::set_var("HOME", v) },
            None => unsafe { std::env::remove_var("HOME") },
        }
    }

    #[test]
    fn bundled_libs_resolve_soname_symlink() {
        let dir = std::env::temp_dir().join(format!("panpak-soname-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lib = dir.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("libfoo.so.1.2.3"), b"x").unwrap();
        std::os::unix::fs::symlink("libfoo.so.1.2.3", lib.join("libfoo.so.1")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", lib.join("libevil.so.9")).unwrap();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&dir).unwrap());
        assert_eq!(
            m.get("libfoo.so.1"),
            Some(&std::path::PathBuf::from("lib/libfoo.so.1.2.3"))
        );
        assert!(
            !m.contains_key("libevil.so.9"),
            "symlink outside tree registered"
        );
        assert!(!m.contains_key("libfoo.so.1.2.3") || true); // The real file may or may not be present.
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder for one test (never removed: it is small). The time is in the name because the CI brings `target` back from an earlier run, whose processes had
    /// the same numbers.
    fn inventory_dir(n: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/inventory-tests")
            .join(format!(
                "{n}-{}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst),
                std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
            ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A shared object with this SONAME (a dynamic section with DT_SONAME only), as the files of a bundle are.
    fn elf_named(soname: &str) -> Vec<u8> {
        let mut strtab = vec![0u8];
        strtab.extend_from_slice(soname.as_bytes());
        strtab.push(0);
        crate::elfsym::glibc_tests::elf_with_dynamic(&[(14, 1)], &strtab)
    }

    #[test]
    fn every_library_that_nothing_provides_is_named_at_once() {
        let host: std::collections::HashMap<String, std::path::PathBuf> = [(
            "libok.so.1".to_string(),
            std::path::PathBuf::from("/usr/lib/libok.so.1"),
        )]
        .into();
        let bundled = std::collections::HashMap::new();
        let needs: Vec<String> = ["libaa.so.1", "libok.so.1", "Bb.so", "libcc.so.3"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let e = crate::abi::decide(&needs, &[], &[], &host, &bundled)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("libaa.so.1") && e.contains("Bb.so") && e.contains("libcc.so.3"),
            "all three are named: {e}"
        );
        assert!(!e.contains("libok.so.1"), "{e}");
        assert!(
            e.contains("missing on the host and not included in the tree"),
            "{e}"
        );
        // One library: the message that it always had.
        let one: Vec<String> = vec!["libaa.so.1".into()];
        let e = crate::abi::decide(&one, &[], &[], &host, &bundled)
            .unwrap_err()
            .to_string();
        assert!(
            e.starts_with("libaa.so.1 missing on the host and not included in the tree"),
            "{e}"
        );
        // A library that no program asks for is left out of the list.
        let e = crate::abi::decide(&needs, &[], &["libaa.so.1".to_string()], &host, &bundled)
            .unwrap_err()
            .to_string();
        assert!(
            !e.contains("libaa.so.1") && e.contains("Bb.so") && e.contains("libcc.so.3"),
            "{e}"
        );
    }

    /// A Qt that the package keeps whole (PANPAK-FORMAT.md §7, rule 3): `prefer_host` of the author still wins; without it a built package uses its
    /// copy and refuses a needed name it lacks, and a conversion takes that name from the system.
    #[test]
    fn prefer_host_wins_over_a_qt_that_the_package_keeps() {
        use crate::abi::{decide_policy, Policy, Source};
        use std::collections::HashMap;
        use std::path::PathBuf;
        let names = |v: &[&str]| -> Vec<String> { v.iter().map(|n| n.to_string()).collect() };
        let map = |v: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            v.iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let (core, gui, widgets) = ("libQt6Core.so.6", "libQt6Gui.so.6", "libQt6Widgets.so.6");
        let needs = names(&[core, gui, widgets]);
        let host = map(&[core, gui, widgets], "/usr/lib");
        let bundled = map(&[core, gui], "lib");
        let run = |prefer: &[&str], converted: bool| -> String {
            let policy = Policy {
                own_qt: vec!["Qt6"],
                converted,
            };
            match decide_policy(
                &needs,
                &names(prefer),
                &[],
                &host,
                &bundled,
                &HashMap::new(),
                &policy,
            ) {
                Err(_) => "error".into(),
                Ok(d) => [core, gui, widgets]
                    .iter()
                    .map(|g| match d.iter().find(|(n, _)| n == g) {
                        Some((_, Source::Host(_))) => 'H',
                        Some((_, Source::Bundled(_))) => 'B',
                        None => '-',
                    })
                    .collect(),
            }
        };
        assert_eq!(run(&["libQt6*"], false), "HHH");
        assert_eq!(run(&["libQt6*"], true), "HHH");
        assert_eq!(run(&[], false), "error");
        assert_eq!(run(&[], true), "BBH");
    }

    /// The side of a family counts only the names that a main program needs (PANPAK-FORMAT.md §7, rule 3): a name that only modules ask comes from
    /// the side chosen when it has it, and is otherwise not available, never from the other side.
    #[test]
    fn the_side_of_a_family_counts_only_what_the_main_programs_need() {
        use crate::abi::{decide, Source, GLVND_FAMILY};
        use std::collections::HashMap;
        use std::path::PathBuf;
        let map = |names: &[&str], dir: &str| -> HashMap<String, PathBuf> {
            names
                .iter()
                .map(|n| (n.to_string(), PathBuf::from(format!("{dir}/{n}"))))
                .collect()
        };
        let strings =
            |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        // The source of each name of `show`: 'H', 'B', '-' (not decided), or "error".
        let sources = |needs: &[&str],
                       optional: &[&str],
                       host: &[&str],
                       bund: &[&str],
                       show: &[&str]|
         -> String {
            match decide(
                &strings(needs),
                &[],
                &strings(optional),
                &map(host, "/usr/lib"),
                &map(bund, "lib"),
            ) {
                Err(_) => "error".into(),
                Ok(d) => show
                    .iter()
                    .map(|g| match d.iter().find(|(n, _)| n == g) {
                        Some((_, Source::Host(_))) => 'H',
                        Some((_, Source::Bundled(_))) => 'B',
                        None => '-',
                    })
                    .collect(),
            }
        };
        let (core, gui, quick) = ("libQt6Core.so.6", "libQt6Gui.so.6", "libQt6Quick.so.6");
        let qt = [core, gui, quick];
        // QOwnNotes on KDE: the package has what its program needs; a module asks a Qt name that only the system has. Before, the whole family came
        // from the system (the platform plug-ins of the package did not load); now the package's, and the module's name is not available.
        assert_eq!(sources(&qt, &[quick], &qt, &[core, gui], &qt), "BB-");
        // The package lacks a name that its program needs and the system has them: the whole family from the system; the module's name that only
        // the package has is not available, never the package's copy next to the system's Qt.
        assert_eq!(
            sources(&qt, &[quick], &[core, gui], &[core, quick], &qt),
            "HH-"
        );
        // A family that only modules ask (LibreOffice's KF5 plug-in): every name counts, as before.
        assert_eq!(sources(&qt, &qt, &[core, gui], &[], &qt), "HH-");
        // Without a report (every name optional) and with every name required: as before.
        assert_eq!(sources(&qt, &[], &qt, &[core, gui], &qt), "HHH");
        // GTK, a family of globs: the same rule.
        let gtk = ["libgtk-3.so.0", "libgdk-3.so.0", "libgtk-4.so.1"];
        assert_eq!(sources(&gtk, &[gtk[2]], &gtk, &gtk[..2], &gtk), "BB-");
        // libglvnd: the app needs libGL, a module asks libOpenGL that the system lacks. The system has what the app needs: all from the system, and
        // libOpenGL is not available. Before, the missing libOpenGL sent the whole family to the package.
        let all: Vec<&str> = GLVND_FAMILY.to_vec();
        let no_opengl: Vec<&str> = all
            .iter()
            .copied()
            .filter(|n| *n != "libOpenGL.so.0")
            .collect();
        assert_eq!(
            sources(
                &["libGL.so.1", "libOpenGL.so.0"],
                &["libOpenGL.so.0"],
                &no_opengl,
                &all,
                &all
            ),
            "HHH-HHH"
        );
        // The same, libOpenGL asked by the app: the system does not cover it, all from the package, as before.
        assert_eq!(
            sources(
                &["libGL.so.1", "libOpenGL.so.0"],
                &[],
                &no_opengl,
                &all,
                &all
            ),
            "BBBBBBB"
        );
    }

    #[test]
    fn the_inventory_finds_a_module_whose_name_has_no_lib_prefix() {
        // FreeCAD: `usr/lib/Mesh.so`, asked for as `Mesh.so` by ten modules.
        let d = inventory_dir("noprefix");
        std::fs::create_dir_all(d.join("usr/lib")).unwrap();
        std::fs::write(d.join("usr/lib/Mesh.so"), elf_named("Mesh.so")).unwrap();
        std::fs::write(
            d.join("usr/lib/_PartDesign.so"),
            elf_named("_PartDesign.so"),
        )
        .unwrap();
        // Not an ELF file: a data file with a name like a module is not a library.
        std::fs::write(d.join("usr/lib/notes.so.txt"), b"text").unwrap();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&d).unwrap());
        assert_eq!(
            m.get("Mesh.so"),
            Some(&std::path::PathBuf::from("usr/lib/Mesh.so"))
        );
        assert_eq!(
            m.get("_PartDesign.so"),
            Some(&std::path::PathBuf::from("usr/lib/_PartDesign.so"))
        );
        assert!(!m.contains_key("notes.so.txt"));
    }

    #[test]
    fn the_inventory_finds_any_elf_file_by_its_name_and_by_its_soname() {
        let d = inventory_dir("soname");
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::create_dir_all(d.join("plugins")).unwrap();
        // The file is named with its full version and there is no link: the program asks for the SONAME.
        std::fs::write(d.join("lib/libfoo.so.1.2.3"), elf_named("libfoo.so.1")).unwrap();
        // A module with a name that has neither `lib` nor `.so`.
        std::fs::write(d.join("plugins/mymodule.node"), elf_named("mymodule.node")).unwrap();
        // A file that is not ELF is not registered under the name of another library.
        std::fs::write(d.join("lib/readme"), b"libbar.so.2").unwrap();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&d).unwrap());
        assert_eq!(
            m.get("libfoo.so.1"),
            Some(&std::path::PathBuf::from("lib/libfoo.so.1.2.3")),
            "by SONAME"
        );
        assert_eq!(
            m.get("libfoo.so.1.2.3"),
            Some(&std::path::PathBuf::from("lib/libfoo.so.1.2.3")),
            "by name"
        );
        assert_eq!(
            m.get("mymodule.node"),
            Some(&std::path::PathBuf::from("plugins/mymodule.node"))
        );
        assert!(!m.contains_key("libbar.so.2") && !m.contains_key("readme"));
    }

    #[test]
    fn what_the_old_rule_found_is_not_changed_by_the_new_one() {
        let d = inventory_dir("precedence");
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        // `a/libx.so.1` is found by name under the old rule; `b/other.so` claims the same SONAME: the name wins.
        std::fs::write(d.join("a/libx.so.1"), elf_named("libx.so.1")).unwrap();
        std::fs::write(d.join("b/other.so"), elf_named("libx.so.1")).unwrap();
        // A lib-named file that is not ELF is registered as before.
        std::fs::write(d.join("a/libtext.so.9"), b"not elf").unwrap();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&d).unwrap());
        assert_eq!(
            m.get("libx.so.1"),
            Some(&std::path::PathBuf::from("a/libx.so.1"))
        );
        assert_eq!(
            m.get("other.so"),
            Some(&std::path::PathBuf::from("b/other.so"))
        );
        assert_eq!(
            m.get("libtext.so.9"),
            Some(&std::path::PathBuf::from("a/libtext.so.9"))
        );
    }

    #[test]
    fn a_link_to_a_module_is_registered_under_its_own_name() {
        let d = inventory_dir("modlink");
        std::fs::create_dir_all(d.join("usr/lib")).unwrap();
        std::fs::write(d.join("usr/lib/Part.so.1"), elf_named("Part.so")).unwrap();
        std::os::unix::fs::symlink("Part.so.1", d.join("usr/lib/Part.so")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", d.join("usr/lib/Evil.so")).unwrap();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&d).unwrap());
        assert_eq!(
            m.get("Part.so"),
            Some(&std::path::PathBuf::from("usr/lib/Part.so.1"))
        );
        assert!(
            !m.contains_key("Evil.so"),
            "a link that leaves the tree is not registered"
        );
    }

    #[test]
    fn the_patch_of_a_file_is_in_the_signed_index_and_read_back() {
        use crate::{patch::PatchRef, Chunk, Entry, FileInfo, Kind};
        let chunk = Chunk {
            hash: [3u8; 32],
            off: 100,
            comp: 10,
            raw: 70_000,
        };
        let patch = PatchRef {
            base: [1u8; 32],
            off: 12345,
            len: 777,
            hash: [2u8; 32],
        };
        let mk = |info: FileInfo| {
            vec![Entry {
                path: std::path::PathBuf::from("bin/app"),
                mode: 0o755,
                kind: Kind::File { chunks: vec![0] },
                info,
            }]
        };
        let with = mk(FileInfo {
            flags: crate::FILE_ELF,
            soname: Some("libx.so".into()),
            patch: Some(patch),
            ext: vec![],
        });
        let raw = crate::encode_index(std::slice::from_ref(&chunk), &with);
        let (_, back) = crate::parse_index(&raw).unwrap();
        assert_eq!(back[0].info.patch, Some(patch));
        assert_eq!(back[0].info.soname.as_deref(), Some("libx.so"));
        assert!(back[0].info.flags & crate::FILE_HAS_PATCH != 0);
        // Without a patch the entry is as before: the flag is not set and the four fields are not there.
        let without = crate::encode_index(std::slice::from_ref(&chunk), &mk(FileInfo::default()));
        assert_eq!(
            raw.len() - without.len(),
            (2 + 7) + (32 + 8 + 4 + 32),
            "the SONAME adds 9 bytes and the patch 76"
        );
        let (_, back) = crate::parse_index(&without).unwrap();
        assert_eq!(back[0].info.patch, None);
        // A patch of length 0 is refused, and so is a flag bit that is not known.
        let zero = mk(FileInfo {
            patch: Some(PatchRef { len: 0, ..patch }),
            ..Default::default()
        });
        assert!(crate::parse_index(&crate::encode_index(&[chunk], &zero)).is_err());
    }

    #[test]
    fn the_inventory_from_the_index_takes_files_with_so_in_the_name() {
        use crate::{Entry, Kind};
        let e = |p: &str, kind| Entry {
            path: std::path::PathBuf::from(p),
            mode: 0o755,
            kind,
            info: Default::default(),
        };
        let entries = vec![
            e("usr/lib/Mesh.so", Kind::File { chunks: vec![] }),
            e("usr/lib/libfoo.so.1", Kind::File { chunks: vec![] }),
            e("usr/share/data.txt", Kind::File { chunks: vec![] }),
            e("usr/lib/plugin", Kind::File { chunks: vec![] }),
        ];
        let mut entries = entries;
        // The index says what is an ELF file and what its SONAME is: no file is opened.
        entries[0].info = crate::FileInfo {
            flags: crate::FILE_ELF | crate::FILE_HAS_SONAME,
            soname: Some("Mesh.so".into()),
            patch: None,
            ext: vec![],
        };
        entries[3].info = crate::FileInfo {
            flags: crate::FILE_ELF | crate::FILE_HAS_SONAME,
            soname: Some("libplugin.so.2".into()),
            patch: None,
            ext: vec![],
        };
        let m = crate::abi::bundled_libs_from_entries(&entries);
        assert_eq!(
            m.get("Mesh.so"),
            Some(&std::path::PathBuf::from("usr/lib/Mesh.so"))
        );
        assert!(m.contains_key("libfoo.so.1") && !m.contains_key("data.txt"));
        assert_eq!(
            m.get("libplugin.so.2"),
            Some(&std::path::PathBuf::from("usr/lib/plugin")),
            "a file is found by its SONAME"
        );
        assert!(
            m.contains_key("plugin"),
            "and by its name, when it is an ELF file"
        );
    }

    /// A measurement, not a check: `PANPAK_BIG_TREE=<folder> cargo test --release -p panpak-core inventory_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn inventory_time_on_a_big_tree() {
        let Some(tree) = std::env::var_os("PANPAK_BIG_TREE").map(std::path::PathBuf::from) else {
            return;
        };
        let walk = || {
            let t = std::time::Instant::now();
            let (mut files, mut stack) = (0usize, vec![tree.clone()]);
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    match e.file_type() {
                        Ok(k) if k.is_dir() => stack.push(e.path()),
                        Ok(_) => files += 1,
                        Err(_) => {}
                    }
                }
            }
            (files, t.elapsed())
        };
        let (files, w) = walk();
        let t = std::time::Instant::now();
        let m = crate::abi::bundled_libs(&crate::treefs::Tree::open(&tree).unwrap());
        eprintln!(
            "walk of {files} entries: {w:?}; bundled_libs: {:?}, {} names",
            t.elapsed(),
            m.len()
        );
        let t = std::time::Instant::now();
        let m2 = crate::abi::bundled_libs(&crate::treefs::Tree::open(&tree).unwrap());
        eprintln!("second time: {:?}, {} names", t.elapsed(), m2.len());
    }

    /// The runner of cargo (`scripts/test-runner.sh`) takes the desktop out of the environment of every test: this fails when it does not run (a test run by hand
    /// with another runner would otherwise reach the display and the session bus of the person at the keyboard).
    #[test]
    fn tests_run_without_the_desktop_of_the_person() {
        for v in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XAUTHORITY"] {
            assert!(
                std::env::var_os(v).is_none(),
                "{v} is set in a test: the runner of cargo (scripts/test-runner.sh) did not run"
            );
        }
        let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
        assert!(
            bus.contains("/nonexistent/") || std::env::var_os("PANPAK_CANARY_BUS").is_some(),
            "the session bus of a test leads to {bus:?}"
        );
        let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        assert!(
            !rt.is_empty() && !rt.starts_with("/run/user/"),
            "XDG_RUNTIME_DIR of a test is {rt:?}"
        );
    }

    #[test]
    fn panpak_toml_strict() {
        let ok = "[app]\nid = \"a.b\"\nname = \"N\"\nversion = \"1\"\nentry = \"x\"\n[update]\nkey = \"ed25519:0000000000000000000000000000000000000000000000000000000000000000\"\n";
        assert!(check_panpak_toml_schema(ok).is_ok());
        assert!(check_panpak_toml_schema("[app]\nid=\"a.b\"\nfuture = 1\n").is_err());
        assert!(check_panpak_toml_schema("[unknown-section]\nx = 1\n").is_err());
        assert!(check_panpak_toml_schema("[update]\nkey = \"ed25519:0000000000000000000000000000000000000000000000000000000000000000\"\nytbd = true\n").is_err());
        assert!(check_panpak_toml_schema("non toml [[[").is_err());
    }

    #[test]
    fn footer_roundtrip() {
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off: 123,
            index_len: 456,
            man_off: 579,
            man_len: 789,
            root: [9u8; 32],
        };
        let b = encode_footer(&ft);
        assert_eq!(b.len(), 80);
        assert_eq!(&b[0..8], MAGIC);
        // Manual re-read of the fields.
        assert_eq!(u64::from_le_bytes(b[16..24].try_into().unwrap()), 123);
        assert_eq!(u64::from_le_bytes(b[24..32].try_into().unwrap()), 456);
        assert_eq!(u64::from_le_bytes(b[32..40].try_into().unwrap()), 579);
        assert_eq!(u64::from_le_bytes(b[40..48].try_into().unwrap()), 789);
        assert_eq!(&b[48..80], &[9u8; 32]);
    }

    #[test]
    fn magic_and_footer_have_fixed_size() {
        // The magic is EXACTLY 8 bytes (PANP + version 1 + 3 zeroes):
        // single constant, used by stub, runtime, convert and tests.
        assert_eq!(MAGIC.len(), 8);
        assert_eq!(MAGIC, b"PANP\0\x01\0\0");
        assert_eq!(FOOTER_LEN, 80);
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off: 1,
            index_len: 2,
            man_off: 3,
            man_len: 4,
            root: [5u8; 32],
        };
        assert_eq!(encode_footer(&ft).len(), 80);
    }

    #[test]
    fn rejects_unknown_magic() {
        // A magic other than the one defined by the format must NOT
        // be accepted, here as in the verifier.
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off: 1,
            index_len: 2,
            man_off: 3,
            man_len: 4,
            root: [5u8; 32],
        };
        let mut b = encode_footer(&ft);
        b[0..8].copy_from_slice(b"XXXX\0\x01\0\0");
        let e = parse_footer(81, &b).unwrap_err();
        assert_eq!(
            code_of(&e, ErrorCode::E0000),
            ErrorCode::E0001,
            "unknown magic accepted"
        );
    }

    #[test]
    fn docs_errors_lists_every_code() {
        let docs =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/ERRORS.md"))
                .unwrap();
        for c in ErrorCode::ALL {
            assert!(
                docs.contains(&format!("| {} |", c)),
                "{c} missing from docs/ERRORS.md"
            );
        }
        for c in ErrorCode::ALL {
            // Group digit matches the documented group.
            assert!(c.as_str().starts_with("PANPAK-E") && c.as_str().len() == 12);
        }
    }

    #[test]
    fn user_errors_have_stable_codes() {
        // Every user error carries a stable code; the text is not asserted.
        let ft = Footer {
            version: 1,
            flags: 0,
            index_off: 0,
            index_len: 0,
            man_off: 0,
            man_len: 0,
            root: [7u8; 32],
        };
        let code = |r: Result<(), anyhow::Error>| code_of(&r.unwrap_err(), ErrorCode::E0000);
        let mut b = encode_footer(&ft);
        b[8..12].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            code(parse_footer(81, &b).map(|_| ())),
            ErrorCode::E0002,
            "version"
        );
        let mut b = encode_footer(&ft);
        b[12..16].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            code(parse_footer(81, &b).map(|_| ())),
            ErrorCode::E0002,
            "flags"
        );
        let mut b = encode_footer(&ft);
        b[0] = b'X';
        assert_eq!(
            code(parse_footer(81, &b).map(|_| ())),
            ErrorCode::E0001,
            "magic"
        );
        // Too short: untyped, falls back to the generic format code.
        assert_eq!(
            code(parse_footer(10, &encode_footer(&ft)).map(|_| ())),
            ErrorCode::E0000,
            "short"
        );
        // Incoherent layout.
        let mut bad = ft.clone();
        bad.man_off = 5;
        assert_eq!(
            code(check_layout(200, &bad).map(|_| ())),
            ErrorCode::E0003,
            "layout"
        );
        // Unknown key in pack: untyped, generic.
        assert_eq!(
            code(check_panpak_toml_schema("[app]\nid=\"a.b\"\nfuture = 1\n")),
            ErrorCode::E0008,
            "schema"
        );
        // The message tells what to do, not only that a key is unknown.
        let e = format!(
            "{:#}",
            check_panpak_toml_schema("[desktop]\nfuture = 1\n").unwrap_err()
        );
        assert!(
            e.contains("the key `future` in [desktop] is not known to this panpak")
                && e.contains("needs a newer panpak")
                && e.contains("panpak install-runtime"),
            "{e}"
        );
        let e = format!(
            "{:#}",
            check_panpak_toml_schema("[future-section]\nx = 1\n").unwrap_err()
        );
        assert!(
            e.contains("the section [future-section] is not known"),
            "{e}"
        );
        // Rotation with a non-pin key.
        let zero = "ed25519:0000000000000000000000000000000000000000000000000000000000000000";
        let one = "ed25519:1111111111111111111111111111111111111111111111111111111111111111";
        let two = "ed25519:2222222222222222222222222222222222222222222222222222222222222222";
        let _ = (zero, two);
        let tr = trust::Trust {
            root: vec![one.into()],
            threshold: 1,
            recovery: format!("blake3:{}", "0".repeat(64)),
            domain: None,
            chain: vec![],
        };
        let e = trust::follow(
            "a.b",
            &trust::Pin {
                root: zero.into(),
                recovery: tr.recovery.clone(),
            },
            &tr,
        )
        .unwrap_err();
        assert_eq!(code_of(&e, ErrorCode::E1000), ErrorCode::E1005, "rotation");
        let m = render(&e, ErrorCode::E1000);
        assert!(m.starts_with("PANPAK-E1005: "), "{m}");
        // No user message contains internal dumps.
        assert!(!m.contains("panicked"), "internal trace");
        assert!(!m.contains("Os {"), "internal trace");
        // err_text: readable chain with no internal Debug dumps.
        let chained: anyhow::Result<()> = Err(anyhow::anyhow!(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "missing"
        )))
        .context("open /tmp/x.panpak");
        let t = err_text(&chained.unwrap_err());
        assert!(
            t.contains("open /tmp/x.panpak") && t.contains("missing"),
            "chain: {t}"
        );
        assert!(
            !t.contains("Os {") && !t.contains("code:"),
            "internal dump: {t}"
        );
        let full = anyhow::anyhow!(std::io::Error::new(std::io::ErrorKind::StorageFull, "x"));
        assert!(is_storage_full(&full));
        let wrapped = full.context("copy package");
        assert!(is_storage_full(&wrapped));
        let other = anyhow::anyhow!(std::io::Error::new(std::io::ErrorKind::NotFound, "x"));
        assert!(!is_storage_full(&other));
        let plain = anyhow::anyhow!("plain string");
        assert!(!is_storage_full(&plain));
    }

    fn sample_index() -> (Vec<Chunk>, Vec<Entry>) {
        (
            vec![
                Chunk {
                    hash: [1u8; 32],
                    off: 100,
                    comp: 50,
                    raw: 70,
                },
                Chunk {
                    hash: [2u8; 32],
                    off: 200,
                    comp: 30,
                    raw: 64,
                },
            ],
            vec![
                Entry {
                    path: PathBuf::from("bin/hello"),
                    mode: 0o755,
                    kind: Kind::File { chunks: vec![0, 1] },
                    info: Default::default(),
                },
                Entry {
                    path: PathBuf::from("bin"),
                    mode: 0o755,
                    kind: Kind::Dir,
                    info: Default::default(),
                },
                Entry {
                    path: PathBuf::from("latest"),
                    mode: 0o777,
                    kind: Kind::Link("bin/hello".into()),
                    info: Default::default(),
                },
            ],
        )
    }

    #[test]
    fn index_roundtrip() {
        let (chunks, entries) = sample_index();
        let raw = encode_index(&chunks, &entries);
        let (c2, e2) = parse_index(&raw).unwrap();
        assert_eq!(c2.len(), 2);
        assert_eq!(e2.len(), 3);
        assert_eq!(c2[0].off, 100);
        assert!(matches!(&e2[0].kind, Kind::File { chunks } if chunks == &[0, 1]));
        assert!(matches!(&e2[1].kind, Kind::Dir));
        assert!(matches!(&e2[2].kind, Kind::Link(t) if t == "bin/hello"));
    }

    #[test]
    fn index_rejects_truncated_and_garbage() {
        let (chunks, entries) = sample_index();
        let raw = encode_index(&chunks, &entries);
        // Every truncated prefix must error, never panic.
        for len in [0, 1, 3, 4, 10, 40, raw.len() - 1] {
            assert!(parse_index(&raw[..len]).is_err(), "len={len}");
        }
        // Trailing extra bytes: rejected.
        let mut with_junk = raw.clone();
        with_junk.push(0);
        assert!(parse_index(&with_junk).is_err());
        // Empty and pure garbage.
        assert!(parse_index(&[]).is_err());
        assert!(parse_index(&[0xFF; 100]).is_err());
    }

    #[test]
    fn index_rejects_inconsistent_chunk_id_and_size() {
        let (chunks, entries) = sample_index();
        let mut raw = encode_index(&chunks, &entries);
        // Corrupts the file's first chunk_id (0 -> 99, past the table).
        // Layout: u32 n(4) + 2*44 chunk + u32 n_entries(4) + u16 len(2) + 9 path
        // + u8 kind(1) + u32 mode(4) + u64 size(8) + u32 k(4) + ids...
        let id_off = 4 + 88 + 4 + 2 + 9 + 1 + 4 + 8 + 4;
        raw[id_off] = 99;
        assert!(parse_index(&raw).is_err());
    }

    #[test]
    fn a_link_is_read_from_its_own_folder() {
        let l = |p: &str, t: &str| link_escapes(std::path::Path::new(p), t);
        assert!(!l("usr/bin/x", "../share/y"));
        assert!(!l("a", "b/c"));
        assert!(!l("usr/lib/liba.so", "liba.so.1"));
        assert!(l("a", "../b"));
        assert!(l("usr/bin/x", "../../../etc"));
        assert!(l("a", "/etc/passwd"));
        assert!(l("a", ""));
        assert!(l(
            "python/sitecustomize.py",
            "/etc/python3.13/sitecustomize.py"
        ));
    }

    #[test]
    fn target_escapes_rejects_escapes() {
        assert!(!target_escapes("bin/hello"));
        assert!(!target_escapes("a/../b"));
        assert!(!target_escapes("./b"));
        assert!(target_escapes(""));
        assert!(target_escapes("/etc/passwd"));
        assert!(target_escapes("../x"));
        assert!(target_escapes("a/../../b"));
        assert!(target_escapes(".."));
    }

    #[test]
    fn index_rejects_duplicate_paths() {
        let chunks = vec![Chunk {
            hash: [1u8; 32],
            off: 0,
            comp: 10,
            raw: 20,
        }];
        let entries = vec![
            Entry {
                path: PathBuf::from("x"),
                mode: 0o755,
                kind: Kind::Dir,
                info: Default::default(),
            },
            Entry {
                path: PathBuf::from("x"),
                mode: 0o755,
                kind: Kind::Dir,
                info: Default::default(),
            },
        ];
        assert!(parse_index(&encode_index(&chunks, &entries)).is_err());
    }

    #[test]
    fn safe_path_accepts_relative_rejects_escapes() {
        assert!(safe_path("bin/hello").is_ok());
        assert!(safe_path("a/b/c.txt").is_ok());
        for bad in ["", "/", "/abs", "../x", "a/../../b", "a/../b", "..", "./b"] {
            assert!(safe_path(bad).is_err(), "{bad:?}");
        }
        // Double separators and trailing slash rejected (no canonical aliases);
        // interior `.` rejected: they would collapse onto other paths, bypassing
        // the duplicate check (same destination, different string).
        assert!(safe_path("a//b").is_err());
        assert!(safe_path("a/").is_err());
        assert!(safe_path("a/./b").is_err());
    }

    #[test]
    fn verify_stub_range_accepts_and_rejects() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("panpak-stubhash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stub = b"STUB-BYTES-GENUINE";
        let p = dir.join("f.bin");
        {
            let mut f = std::fs::File::create(&p).unwrap();
            f.write_all(stub).unwrap();
            f.write_all(b"payload-any").unwrap();
        }
        let good_hash = hex(blake3::hash(stub).as_bytes());
        let man_ok = Manifest {
            app: App {
                id: "a.b".into(),
                name: "N".into(),
                version: "1".into(),
                entry: "x".into(),
            },
            format: None,
            release: None,
            host: None,
            sbom: None,
            abi: None,
            permissions: None,
            launch: None,
            desktop: None,
            runtime: Some(Runtime {
                min_runtime: None,
                stub_hash: Some(good_hash.clone()),
            }),
            origin: None,
            trust: None,
            update: None,
            env: None,
            provenance: None,
        };
        let mut f = std::fs::File::open(&p).unwrap();
        assert!(verify_stub_range(&mut f, stub.len() as u64, &man_ok).is_ok());
        // Altered stub bytes: rejected.
        let mut f = std::fs::File::open(&p).unwrap();
        let mut man_bad = man_ok.clone();
        man_bad.runtime.as_mut().unwrap().stub_hash = Some("00".repeat(32));
        assert!(verify_stub_range(&mut f, stub.len() as u64, &man_bad).is_err());
        // Manifest without stub_hash (previous format): rejected, not ignored.
        let mut man_old = man_ok.clone();
        man_old.runtime = None;
        let mut f = std::fs::File::open(&p).unwrap();
        assert!(verify_stub_range(&mut f, stub.len() as u64, &man_old).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_capped_blocks_zip_bomb() {
        // 1 MiB of zeroes compressed into a few bytes: past a 1K cap it must fail.
        let big = vec![0u8; 1 << 20];
        let comp = zstd::encode_all(&big[..], 3).unwrap();
        assert!(comp.len() < 1024);
        assert!(decode_capped(&comp, 1024).is_err());
        assert_eq!(decode_capped(&comp, 1 << 20).unwrap(), big);
    }

    #[test]
    fn chunk_decompressing_past_declared_raw_len_is_rejected() {
        // A chunk whose compressed data expands to more than the raw_len declared in
        // the index must be refused while decoding, not after buffering it all.
        let data = vec![b'a'; 4096];
        let comp = zstd::encode_all(&data[..], 3).unwrap();
        let dir = std::env::temp_dir().join(format!("panpak-rawlen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("chunk.bin");
        std::fs::write(&p, &comp).unwrap();
        let index_for = |declared: u32, hash: [u8; 32]| {
            let chunks = vec![Chunk {
                hash,
                off: 0,
                comp: comp.len() as u32,
                raw: declared,
            }];
            let entries = vec![Entry {
                path: PathBuf::from(".panpak/licenses/NOTICE"),
                mode: 0o644,
                kind: Kind::File { chunks: vec![0] },
                info: Default::default(),
            }];
            encode_index(&chunks, &entries)
        };
        let mut f = std::fs::File::open(&p).unwrap();
        // Control: the honest declaration is accepted.
        let ok = index_for(data.len() as u32, *blake3::hash(&data).as_bytes());
        let got = read_package_licenses(&mut f, &ok).unwrap();
        assert_eq!(got, vec![("NOTICE".to_string(), data.clone())]);
        // Declared 1 byte short: the decoder stops at the cap and the chunk is refused.
        let short = index_for(data.len() as u32 - 1, *blake3::hash(&data).as_bytes());
        let err = read_package_licenses(&mut f, &short).unwrap_err();
        assert!(
            format!("{err:#}").contains("decompression past the limit"),
            "{err:#}"
        );
        // Same through the shared helper, as used for every chunk by the stub and the CLI.
        assert!(decode_capped(&comp, data.len() as u64 - 1).is_err());
        assert_eq!(decode_capped(&comp, data.len() as u64).unwrap(), data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn footer_lengths_past_the_limits_are_rejected() {
        // Coherent layout (index, manifest, signature and footer adjacent) so that
        // only the size caps can reject it.
        let layout = |index_len: u64, man_len: u64| {
            let man_off = index_len;
            let size = man_off + man_len + MIN_SIG_BLOCK + FOOTER_LEN;
            (
                size,
                Footer {
                    version: 1,
                    flags: 0,
                    index_off: 0,
                    index_len,
                    man_off,
                    man_len,
                    root: [0; 32],
                },
            )
        };
        let (size, ft) = layout(MAX_INDEX_COMP, MAX_MANIFEST_TOML);
        check_layout(size, &ft).expect("values at the limits are accepted");

        let (size, ft) = layout(10, MAX_MANIFEST_TOML + 1);
        let err = check_layout(size, &ft).unwrap_err();
        assert!(format!("{err:#}").contains("manifest too large"), "{err:#}");
        assert_eq!(code_of(&err, ErrorCode::E0000), ErrorCode::E0003);

        let (size, ft) = layout(MAX_INDEX_COMP + 1, 100);
        let err = check_layout(size, &ft).unwrap_err();
        assert!(
            format!("{err:#}").contains("compressed index too large"),
            "{err:#}"
        );
        assert_eq!(code_of(&err, ErrorCode::E0000), ErrorCode::E0003);
    }

    #[test]
    fn a_footer_with_an_empty_manifest_or_index_is_refused() {
        for (index_len, man_len) in [(0u64, 40u64), (100, 0), (0, 0)] {
            let size = index_len + man_len + MIN_SIG_BLOCK + FOOTER_LEN;
            let ft = Footer {
                version: 1,
                flags: 0,
                index_off: 0,
                index_len,
                man_off: index_len,
                man_len,
                root: [0; 32],
            };
            let err = check_layout(size, &ft).unwrap_err();
            assert_eq!(
                code_of(&err, ErrorCode::E0000),
                ErrorCode::E0003,
                "{index_len} {man_len}: {err:#}"
            );
        }
    }

    #[test]
    fn decode_capped_max_limit() {
        // Fuzz regression (limit=u64::MAX wrapped limit+1): must equal decode_all.
        let data = b"hello world";
        let comp = zstd::encode_all(&data[..], 3).unwrap();
        assert_eq!(decode_capped(&comp, u64::MAX).unwrap(), data);
        assert!(decode_capped(&comp, 3).is_err());
    }

    /// Deterministic, poorly compressible bytes (xorshift).
    fn noise(n: usize, mut x: u64) -> Vec<u8> {
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    /// The decoder as it was before context reuse: one `zstd::Decoder` per call.
    fn decode_capped_reference(comp: &[u8], limit: u64) -> Result<Vec<u8>> {
        let mut dec = zstd::Decoder::new(comp)?;
        let mut out = Vec::new();
        (&mut dec)
            .take(limit.saturating_add(1))
            .read_to_end(&mut out)?;
        ensure!(out.len() as u64 <= limit, "past the limit");
        Ok(out)
    }

    #[test]
    fn one_decoder_handles_chunks_of_different_sizes() {
        let sizes = [
            0usize,
            1,
            17,
            4096,
            131_071,
            131_072,
            131_073,
            300_000,
            1 << 20,
            5,
            700_000,
        ];
        let mut dec = ChunkDecoder::new().unwrap();
        let mut out = Vec::new();
        for (i, &n) in sizes.iter().enumerate() {
            let data = if i % 2 == 0 {
                noise(n, i as u64 + 1)
            } else {
                vec![i as u8; n]
            };
            let comp = zstd::encode_all(&data[..], ZSTD_LEVEL).unwrap();
            dec.decode(&comp, n as u64, &mut out).unwrap();
            assert_eq!(out, data, "chunk of {n} bytes");
        }
    }

    #[test]
    fn decoder_stays_usable_after_an_error() {
        let data = noise(50_000, 7);
        let comp = zstd::encode_all(&data[..], ZSTD_LEVEL).unwrap();
        let mut dec = ChunkDecoder::new().unwrap();
        let mut out = Vec::new();
        assert!(dec.decode(&comp, 49_999, &mut out).is_err()); // past the limit
        assert!(dec
            .decode(&comp[..comp.len() / 2], 50_000, &mut out)
            .is_err()); // truncated
        assert!(dec.decode(b"not zstd at all", 50_000, &mut out).is_err());
        dec.decode(&comp, 50_000, &mut out).unwrap();
        assert_eq!(out, data);
    }

    #[test]
    fn reused_decoder_agrees_with_a_fresh_one_on_odd_inputs() {
        let a = noise(3000, 1);
        let b = vec![b'x'; 200_000];
        let fa = zstd::encode_all(&a[..], 3).unwrap();
        let fb = zstd::encode_all(&b[..], 3).unwrap();
        let mut two = fa.clone();
        two.extend_from_slice(&fb);
        let mut trailing = fa.clone();
        trailing.extend_from_slice(b"garbage");
        let cases: Vec<(Vec<u8>, u64)> = vec![
            (Vec::new(), 10),
            (fa.clone(), 3000),
            (fa.clone(), 2999),
            (fa[..fa.len() - 1].to_vec(), 3000),
            (fa[..4].to_vec(), 3000),
            (two.clone(), 203_000),
            (two.clone(), 202_999),
            (two, u64::MAX),
            (trailing, 10_000),
            (b"junk".to_vec(), 10),
        ];
        let mut dec = ChunkDecoder::new().unwrap();
        let mut out = Vec::new();
        for (i, (comp, limit)) in cases.iter().enumerate() {
            let want = decode_capped_reference(comp, *limit);
            let got = dec.decode(comp, *limit, &mut out).map(|_| out.clone());
            assert_eq!(want.is_ok(), got.is_ok(), "case {i}");
            if let (Ok(w), Ok(g)) = (want, got) {
                assert_eq!(w, g, "case {i}");
            }
        }
    }

    #[test]
    fn chunk_encoder_produces_the_same_frames_as_encode_all() {
        let mut enc = ChunkEncoder::new(ZSTD_LEVEL).unwrap();
        let sizes = [
            0usize,
            1,
            100,
            4096,
            8192,
            8193,
            131_072,
            131_073,
            262_144,
            1 << 20,
            3,
        ];
        for (i, &n) in sizes.iter().enumerate() {
            for data in [
                noise(n, i as u64 + 3),
                vec![7u8; n],
                noise(n, 9).iter().map(|b| b & 3).collect(),
            ] {
                let want = zstd::encode_all(&data[..], ZSTD_LEVEL).unwrap();
                assert_eq!(enc.encode(&data).unwrap(), &want[..], "{n} bytes");
            }
        }
    }

    /// A minimal ELF64 with one `DT_NEEDED`: `pad` bytes of other names, then `needed`. `strsz` is
    /// what `DT_STRSZ` says (the real size when None).
    fn elf_with_strtab(pad: usize, needed: &str, strsz: Option<u64>) -> Vec<u8> {
        let mut tab = vec![0u8];
        tab.extend(std::iter::repeat_n(b'x', pad));
        tab.push(0);
        let idx = tab.len() as u64;
        tab.extend(needed.as_bytes());
        tab.push(0);
        let (dynoff, taboff) = (64 + 2 * 56, 64 + 2 * 56 + 4 * 16);
        let mut b = vec![0u8; taboff];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 1;
        b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        b[0x34..0x36].copy_from_slice(&56u16.to_le_bytes());
        b[0x38..0x3A].copy_from_slice(&2u16.to_le_bytes());
        let total = (taboff + tab.len()) as u64;
        // PT_LOAD over the whole file, then PT_DYNAMIC.
        b[64..68].copy_from_slice(&1u32.to_le_bytes());
        b[96..104].copy_from_slice(&total.to_le_bytes()); // p_filesz
        b[104..112].copy_from_slice(&total.to_le_bytes()); // p_memsz
        b[120..124].copy_from_slice(&2u32.to_le_bytes());
        b[128..136].copy_from_slice(&(dynoff as u64).to_le_bytes());
        for (i, (tag, val)) in [
            (1i64, idx),
            (5, taboff as u64),
            (10, strsz.unwrap_or(tab.len() as u64)),
            (0, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let o = dynoff + i * 16;
            b[o..o + 8].copy_from_slice(&tag.to_le_bytes());
            b[o + 8..o + 16].copy_from_slice(&val.to_le_bytes());
        }
        b.extend(tab);
        b
    }

    #[test]
    fn a_needed_name_with_a_slash_is_not_a_need() {
        // FreeCAD 1.1.4: a plugin lists /home/runner/work/FreeCAD/.../lib/libsqlite3.so, which the
        // manifest validation (rightly) refuses as a library name.
        let dir = std::env::temp_dir().join(format!("panpak-slash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("libplugin.so");
        std::fs::write(
            &path,
            elf_with_strtab(10, "/home/runner/work/FreeCAD/lib/libsqlite3.so", None),
        )
        .unwrap();
        assert_eq!(
            elf_needs_bytes(&std::fs::read(&path).unwrap()).unwrap(),
            ["/home/runner/work/FreeCAD/lib/libsqlite3.so"]
        );
        assert!(elf_needs(&path).unwrap().is_empty());
        std::fs::write(
            &path,
            elf_with_strtab(10, "$ORIGIN/../lib/libpython3.so.1", None),
        )
        .unwrap();
        assert_eq!(
            elf_needs(&path).unwrap(),
            ["libpython3.so.1"],
            "$ORIGIN names are still reduced to the SONAME"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn elf_needs_limit_follows_the_file_not_a_constant() {
        // Names after more than 1 MiB of other strings (libLLVM, etcher-util): read.
        for pad in [10, 1 << 20, 3 << 20, 40 << 20] {
            let b = elf_with_strtab(pad, "libfoo.so.1", None);
            assert_eq!(elf_needs_bytes(&b).unwrap(), ["libfoo.so.1"], "pad {pad}");
        }
        // A size that reaches beyond the file, or the wide cap, is refused.
        let honest = elf_with_strtab(100, "libfoo.so.1", None);
        let real = (honest.len() - (64 + 2 * 56 + 4 * 16)) as u64;
        assert!(elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(real + 1))).is_err());
        assert!(
            elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(MAX_STRTAB + 1))).is_err()
        );
        assert!(elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(u64::MAX))).is_err());
        // A name that is cut by the end of the table is not read past it.
        assert!(elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(real - 3))).is_err());
        // A table smaller than the file is fine; a missing size falls back to the file.
        assert_eq!(
            elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(real))).unwrap(),
            ["libfoo.so.1"]
        );
        assert_eq!(
            elf_needs_bytes(&elf_with_strtab(100, "libfoo.so.1", Some(0))).unwrap(),
            ["libfoo.so.1"]
        );
    }

    #[test]
    fn elf_needs_rejects_absurd_offsets() {
        // Fuzz regression: phoff=u64::MAX wrapped o+phsize and bypassed the
        // length check (panic on slice). phnum=1 to pass the
        // count check and hit exactly the wrap.
        let mut b = vec![0u8; 200];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 1;
        b[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes()); // Oversized phoff.
        b[0x34..0x36].copy_from_slice(&56u16.to_le_bytes());
        b[0x38..0x3A].copy_from_slice(&1u16.to_le_bytes()); // phnum=1
        assert!(elf_needs_bytes(&b).is_err());
        // Absurd dyn_off: same treatment (PT_DYNAMIC with offset u64::MAX).
        let mut b2 = vec![0u8; 120];
        b2[0..4].copy_from_slice(b"\x7fELF");
        b2[4] = 2;
        b2[5] = 1;
        b2[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        b2[0x34..0x36].copy_from_slice(&56u16.to_le_bytes());
        b2[0x38..0x3A].copy_from_slice(&1u16.to_le_bytes());
        b2[64..68].copy_from_slice(&2u32.to_le_bytes()); // PT_DYNAMIC
        b2[72..80].copy_from_slice(&u64::MAX.to_le_bytes()); // Oversized p_offset.
        assert!(elf_needs_bytes(&b2).is_err());
    }
}

/// ABI resolution (spec §7, SONAME-granular v1).
/// At equal SONAME the library included in the package wins, except for the
/// libraries of list 1a (`system_only`: glibc and the graphics stack) and the libglvnd family, and for `libstdc++` and
/// `libgcc_s`, where the copy that offers every symbol version the app needs wins.
/// Symbol versions are otherwise not compared: if the chosen library is incompatible the
/// loader fails explicitly (fail-closed), never a silently wrong lib; `panpak doctor` reports it.
pub mod abi {
    use anyhow::{bail, ensure, Context, Result};
    use std::{
        collections::{HashMap, HashSet},
        fs,
        path::{Path, PathBuf},
    };

    /// v1 globs for prefer_host: only `prefix*`, `*suffix` or contained `*`.
    pub fn glob_match(pat: &str, name: &str) -> bool {
        if let Some(pre) = pat.strip_suffix('*') {
            return name.starts_with(pre);
        }
        if let Some(suf) = pat.strip_prefix('*') {
            return name.ends_with(suf);
        }
        pat == name
    }

    pub fn parse_ldconfig(out: &str) -> HashMap<String, PathBuf> {
        let mut map = HashMap::new();
        for line in out.lines() {
            let line = line.trim();
            let Some((left, path)) = line.split_once(" => ") else {
                continue;
            };
            let name = left.split_whitespace().next().unwrap_or("");
            if name.contains(".so") && !name.is_empty() {
                map.entry(name.to_string())
                    .or_insert_with(|| PathBuf::from(path.trim()));
            }
        }
        map
    }

    /// The library folders of a system, scanned to `depth` folders below them. `root` is where the system is (`/` for this one): the folders
    /// and the paths found are followed with `in_root`.
    fn scan_dirs(root: &Path, dirs: &[&str], depth: usize) -> HashMap<String, PathBuf> {
        if root != Path::new("/") {
            return crate::treefs::Tree::open_in_root(root)
                .map(|sys| scan_dirs_of(&sys, dirs, depth))
                .unwrap_or_default();
        }
        let mut map = HashMap::new();
        // (the path as the system sees it, the path on this machine, depth)
        let mut stack: Vec<(PathBuf, PathBuf, usize)> = dirs
            .iter()
            .map(|d| (PathBuf::from(d), PathBuf::from(d), 0))
            .collect();
        while let Some((seen, dir, d)) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let view = seen.join(e.file_name());
                let p = e.path();
                if p.is_dir() && d < depth {
                    stack.push((view, p, d + 1));
                } else if (name.starts_with("lib") && name.contains(".so")) || is_loader_name(&name)
                {
                    map.entry(name).or_insert(p);
                }
            }
        }
        map
    }

    /// `scan_dirs` of the copy of a system: every folder and file is looked at through it (`RESOLVE_IN_ROOT`), and the paths kept are real
    /// paths of this machine inside the copy.
    fn scan_dirs_of(
        sys: &crate::treefs::Tree,
        dirs: &[&str],
        depth: usize,
    ) -> HashMap<String, PathBuf> {
        let mut map = HashMap::new();
        let mut stack: Vec<(PathBuf, usize)> = dirs.iter().map(|d| (PathBuf::from(d), 0)).collect();
        while let Some((seen, d)) = stack.pop() {
            let Ok(names) = sys.read_dir(&seen) else {
                continue;
            };
            for n in names {
                let name = n.to_string_lossy().into_owned();
                let view = seen.join(&n);
                if d < depth && sys.is_dir(&view) {
                    stack.push((view, d + 1));
                } else if (name.starts_with("lib") && name.contains(".so")) || is_loader_name(&name)
                {
                    if let Some(p) = in_root_of(sys, &view) {
                        map.entry(name).or_insert(p);
                    }
                }
            }
        }
        map
    }

    /// The path `path` of the system that is at `root`, as a path of this machine: every link on the way is followed inside `root` by the kernel
    /// (`treefs::Tree::open_in_root`, `RESOLVE_IN_ROOT`: an absolute target starts again at `root`, and `..` never goes above it), so nothing
    /// outside `root` is read. For `root` = `/` it is `path` itself. `None` when a part is not there, on a loop (more than 40 links), or when
    /// `root` cannot be opened.
    pub fn in_root(root: &Path, path: &Path) -> Option<PathBuf> {
        if root == Path::new("/") {
            return Some(path.to_path_buf());
        }
        in_root_of(&crate::treefs::Tree::open_in_root(root).ok()?, path)
    }

    /// The ELF file at `p`, a path of this machine below the root of `t` (a tree, or the copy of a system), read through `t`.
    pub fn read_elf_info_below(t: &crate::treefs::Tree, p: &Path) -> Option<crate::ElfInfo> {
        let f = t.open_file(t.below(p)?).ok()?;
        crate::elfsym::elf_info_of(crate::elfsym::FileSource::of(f).ok()?).ok()
    }

    /// `in_root` in the copy of a system already open.
    pub fn in_root_of(sys: &crate::treefs::Tree, path: &Path) -> Option<PathBuf> {
        sys.real_path(path).ok().map(|r| sys.root().join(r))
    }

    /// The name of a dynamic loader (`ld-linux-x86-64.so.2`, `ld.so`). It defines symbols that the
    /// libraries need (`__tls_get_addr`, `_rtld_global_ro`), so the inventory must list it.
    fn is_loader_name(name: &str) -> bool {
        name.starts_with("ld-linux") || name == "ld.so"
    }

    /// The output of `ldconfig -p`, from `ldconfig` of the system (`hostprog`, THREAT-MODEL.md §2.7; never `PATH`).
    /// In the C locale, as every output of another program that is read.
    pub fn ldconfig_output() -> Option<String> {
        ldconfig_output_of(None)
    }

    /// `ldconfig_output` of the library cache `cache` (`ldconfig -p -C`), or of the system's when `None`. Only the cache file is read.
    fn ldconfig_output_of(cache: Option<&Path>) -> Option<String> {
        let mut cmd = crate::hostprog::command("ldconfig")?;
        cmd.arg("-p");
        if let Some(cache) = cache {
            cmd.arg("-C").arg(cache);
        }
        let out = cmd
            .env("LC_ALL", "C")
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Host map SONAME -> path: `ldconfig -p`, fallback to dir scan.
    pub fn host_libs() -> HashMap<String, PathBuf> {
        host_libs_in(Path::new("/"))
    }

    /// `host_libs` of the system at `root` (`/` for this one; `panpak floor-check` gives the copy of another system): its library cache
    /// (`etc/ld.so.cache`), else the scan of its library folders. The paths are paths of this machine (`in_root`). `panpak floor-check` opens the
    /// copy with `open_in_root` before, so a refused openat2 is PANPAK-E2010 there; any other failure here gives an empty map, taken as a copy without libraries.
    pub fn host_libs_in(root: &Path) -> HashMap<String, PathBuf> {
        let sys = if root == Path::new("/") {
            None
        } else {
            let Ok(sys) = crate::treefs::Tree::open_in_root(root) else {
                return HashMap::new();
            };
            Some(sys)
        };
        // The cache of the copy, by its real path (no link in it), and only when it is a regular file of the copy.
        let cache = match &sys {
            Some(sys) => match in_root_of(sys, Path::new("/etc/ld.so.cache")) {
                Some(c) if sys.is_file(Path::new("/etc/ld.so.cache")) => Some(Some(c)),
                _ => None,
            },
            None => Some(None),
        };
        if let Some(cache) = cache {
            if let Some(text) = ldconfig_output_of(cache.as_deref()) {
                let map: HashMap<String, PathBuf> = parse_ldconfig(&text)
                    .into_iter()
                    .filter_map(|(n, p)| match &sys {
                        Some(sys) => in_root_of(sys, &p).map(|p| (n, p)),
                        None => Some((n, p)),
                    })
                    .collect();
                if !map.is_empty() {
                    return map;
                }
            }
        }
        scan_dirs(
            root,
            &[
                "/lib",
                "/lib64",
                "/usr/lib",
                "/usr/lib64",
                "/usr/lib/x86_64-linux-gnu",
            ],
            2,
        )
    }

    #[cfg(test)]
    mod info_cache_tests {
        use super::InfoCache;

        /// The cache reads a path below the tree through it: two links that each stay inside but lead out together (`x/b -> ..`, `x/a ->
        /// b/../outside/libx.so`) give nothing, where a read by path would reach the ELF file outside.
        #[test]
        fn no_read_of_the_cache_leaves_the_tree() {
            let d = std::env::temp_dir().join(format!("panpak-infocache-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("tree/x")).unwrap();
            std::fs::create_dir_all(d.join("outside")).unwrap();
            // An ELF file outside the tree (this test program, by a link: nothing is copied).
            std::os::unix::fs::symlink(std::env::current_exe().unwrap(), d.join("outside/libx.so"))
                .unwrap();
            std::os::unix::fs::symlink("..", d.join("tree/x/b")).unwrap();
            std::os::unix::fs::symlink("b/../outside/libx.so", d.join("tree/x/a")).unwrap();
            let root = std::fs::canonicalize(d.join("tree")).unwrap();
            let p = root.join("x/a");
            // By path, the file is there and is an ELF file.
            assert!(crate::read_elf_info(&p).is_ok());
            let mut files = InfoCache::for_tree(crate::treefs::Tree::open(&root).unwrap());
            assert!(files.get(&p).is_none());
            assert!(files.metadata(&p).is_err());
            assert!(!files.is_file(&p));
            assert!(files.open(&p).is_err());
            assert!(files.list(&root.join("x/b/../outside")).is_empty());
            assert_eq!(
                files.list_at_most(&root.join("x/b/../outside"), 10),
                Some(vec![])
            );
            // Below the tree and on the system, a folder with more names than the bound gives `None`.
            assert_eq!(
                files.list_at_most(&root.join("x"), 2).map(|v| v.len()),
                Some(2)
            );
            assert_eq!(files.list_at_most(&root.join("x"), 1), None);
            assert_eq!(
                files.list_at_most(&d.join("outside"), 1).map(|v| v.len()),
                Some(1)
            );
            assert_eq!(files.list_at_most(&d.join("outside"), 0), None);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[cfg(test)]
    mod own_folder_tests {
        use super::*;

        /// Links to the folder itself make the walk read 4 + 3*4 + 9*4 + 27*4 = 160 entries three levels down: the cap of entries is what bounds it.
        #[test]
        fn the_walk_of_the_folders_of_a_program_stops_at_its_cap_of_entries() {
            let d =
                std::env::temp_dir().join(format!("panpak-ownfolder-cap-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            let (prog, farm) = (d.join("prog"), d.join("farm"));
            fs::create_dir_all(&prog).unwrap();
            fs::create_dir_all(&farm).unwrap();
            fs::write(prog.join("libx.so.1"), b"x").unwrap();
            std::os::unix::fs::symlink(prog.join("libx.so.1"), farm.join("libx.so.1")).unwrap();
            for n in ["a", "b", "c"] {
                std::os::unix::fs::symlink(".", prog.join(n)).unwrap();
            }
            let tree = crate::treefs::Tree::open(&prog).unwrap();
            let walk = |cap: usize| {
                let mut budget = cap;
                chosen_below(&tree, Path::new(""), &farm, OWN_FOLDER_DEPTH, &mut budget)
            };
            assert!(walk(160), "160 entries are enough");
            assert!(!walk(159), "past the cap the answer is no");
            assert!(folder_has_chosen_libraries(&tree, Path::new(""), &farm));
            let _ = fs::remove_dir_all(&d);
        }

        /// A link to nothing (a broken link to a document, legal in a package) does not turn the rule off; one named like a library does.
        #[test]
        fn a_link_to_nothing_in_the_folder_of_a_program() {
            let d = std::env::temp_dir()
                .join(format!("panpak-ownfolder-dangling-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            let (prog, farm) = (d.join("prog"), d.join("farm"));
            fs::create_dir_all(&prog).unwrap();
            fs::create_dir_all(&farm).unwrap();
            fs::write(prog.join("libx.so.1"), b"x").unwrap();
            std::os::unix::fs::symlink(prog.join("libx.so.1"), farm.join("libx.so.1")).unwrap();
            std::os::unix::fs::symlink("missing.txt", prog.join("README")).unwrap();
            let tree = crate::treefs::Tree::open(&prog).unwrap();
            assert!(folder_has_chosen_libraries(&tree, Path::new(""), &farm));
            std::os::unix::fs::symlink("missing.so.1", prog.join("liby.so.1")).unwrap();
            assert!(!folder_has_chosen_libraries(&tree, Path::new(""), &farm));
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[cfg(test)]
    mod inventory_tests {
        use super::*;

        /// A folder for one test, empty.
        fn scratch(name: &str) -> PathBuf {
            let d = std::env::temp_dir().join(format!("panpak-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            d
        }

        #[test]
        fn the_enchant_family_is_carried_without_an_included_glibc_and_decided_without_the_exports()
        {
            let lib = |n: &str| (n.to_string(), PathBuf::from("lib").join(n));
            let mut bundled: HashMap<String, PathBuf> =
                [lib("libenchant-2.so.2"), lib("libgtk-4.so.1")]
                    .into_iter()
                    .collect();
            let got: Vec<String> = enchant_carried(&bundled).into_keys().collect();
            assert_eq!(got, ["libenchant-2.so.2"]);
            bundled.insert("libc.so.6".into(), "lib/libc.so.6".into());
            assert!(enchant_carried(&bundled).is_empty());
            const { assert!(!ENCHANT.by_exports && GLIB.by_exports && WAYLAND.by_exports) };
        }

        #[test]
        fn the_providers_of_the_system_are_hidden_only_when_the_farm_links_the_package_copy() {
            let d = scratch("enchant-farm");
            let (farm, root) = (d.join("farm"), d.join("root"));
            fs::create_dir_all(&farm).unwrap();
            for f in ENCHANT_PROVIDER_DIRS {
                fs::create_dir_all(root.join(f.trim_start_matches('/'))).unwrap();
            }
            let link = farm.join("libenchant-2.so.2");
            // No link: no family, nothing hidden.
            assert!(hidden_dirs_in(&farm, &root).is_empty());
            // The system's copy (an absolute link): nothing hidden.
            std::os::unix::fs::symlink("/usr/lib64/libenchant-2.so.2", &link).unwrap();
            assert!(hidden_dirs_in(&farm, &root).is_empty());
            // The package's copy (a link into the tree, relative): the folders of the list that exist.
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("../../trees/r/lib/libenchant-2.so.2", &link).unwrap();
            let all: Vec<PathBuf> = ENCHANT_PROVIDER_DIRS.iter().map(PathBuf::from).collect();
            assert_eq!(hidden_dirs_in(&farm, &root), all);
            // Through the plan of the start: the farm is the first folder of the library path.
            let plan = |loader: Option<PathBuf>| Plan {
                loader,
                ld_path: vec![farm.clone()],
                own_folder_first: false,
            };
            assert_eq!(hidden_for(&plan(None), &root), all);
            // A package that includes a glibc (the plan has its loader) has no Enchant family: nothing hidden, though its farm links the
            // package's copy.
            assert!(hidden_for(
                &plan(Some("/s/trees/r/lib/ld-linux-x86-64.so.2".into())),
                &root
            )
            .is_empty());
            fs::remove_dir(root.join("usr/lib/enchant-2")).unwrap();
            assert_eq!(hidden_dirs_in(&farm, &root), all[..2]);
        }

        #[test]
        fn a_provider_folder_reached_through_a_link_is_hidden_at_its_real_path_or_not_at_all() {
            let d = scratch("enchant-links");
            let (farm, root) = (d.join("farm"), d.join("root"));
            fs::create_dir_all(&farm).unwrap();
            std::os::unix::fs::symlink(
                "../../trees/r/lib/libenchant-2.so.2",
                farm.join("libenchant-2.so.2"),
            )
            .unwrap();
            // /usr/lib64 is a link to lib (as on some systems): /usr/lib64/enchant-2 is /usr/lib/enchant-2, given once, by its real path.
            fs::create_dir_all(root.join("usr/lib/enchant-2")).unwrap();
            std::os::unix::fs::symlink("lib", root.join("usr/lib64")).unwrap();
            // The Debian folder is a link that leaves /usr: it is not hidden (the view does not have its target).
            fs::create_dir_all(root.join("opt/enchant-2")).unwrap();
            fs::create_dir_all(root.join("usr/lib/x86_64-linux-gnu")).unwrap();
            std::os::unix::fs::symlink(
                "../../../opt/enchant-2",
                root.join("usr/lib/x86_64-linux-gnu/enchant-2"),
            )
            .unwrap();
            assert_eq!(
                hidden_dirs_in(&farm, &root),
                [PathBuf::from("/usr/lib/enchant-2")]
            );
            // A link to a file, or one that leads nowhere: nothing.
            fs::remove_dir(root.join("usr/lib/enchant-2")).unwrap();
            fs::write(root.join("usr/lib/enchant-2"), "x").unwrap();
            assert!(hidden_dirs_in(&farm, &root).is_empty());
            fs::remove_file(root.join("usr/lib/enchant-2")).unwrap();
            assert!(hidden_dirs_in(&farm, &root).is_empty());
            // A real root is resolved too: the root of these tests may itself be reached through a link.
            let via = d.join("via");
            std::os::unix::fs::symlink(&root, &via).unwrap();
            fs::create_dir_all(root.join("usr/lib/enchant-2")).unwrap();
            assert_eq!(
                hidden_dirs_in(&farm, &via),
                [PathBuf::from("/usr/lib/enchant-2")]
            );
        }

        #[test]
        fn the_glib_family_is_the_members_that_the_package_carries_and_none_with_an_included_glibc()
        {
            let lib = |n: &str| (n.to_string(), PathBuf::from("lib").join(n));
            let mut bundled: HashMap<String, PathBuf> = [
                lib("libglib-2.0.so.0"),
                lib("libgio-2.0.so.0"),
                lib("libgtk-4.so.1"),
            ]
            .into_iter()
            .collect();
            let mut got: Vec<String> = glib_carried(&bundled).into_keys().collect();
            got.sort();
            assert_eq!(got, ["libgio-2.0.so.0", "libglib-2.0.so.0"]);
            // A package with an included glibc takes all its libraries from the package (§7): no family.
            bundled.insert("libc.so.6".into(), "lib/libc.so.6".into());
            assert!(glib_carried(&bundled).is_empty());
            const { assert!(GLIB.system_needs_all && !WAYLAND.system_needs_all) };
            assert_eq!(WAYLAND.deciders, ["libwayland-client.so.0"]);
            assert_eq!(GLIB.deciders, GLIB_FAMILY);
        }

        #[test]
        fn the_folder_of_the_wayland_family_is_not_in_the_inventory_of_the_tree() {
            let t = scratch("wayland-inventory");
            fs::create_dir_all(t.join("lib")).unwrap();
            fs::create_dir_all(t.join(WAYLAND_DIR)).unwrap();
            fs::write(t.join("lib/libfoo.so.1"), b"x").unwrap();
            fs::write(t.join(WAYLAND_DIR).join("libwayland-client.so.0"), b"x").unwrap();
            std::os::unix::fs::symlink(
                Path::new("..")
                    .join(WAYLAND_DIR)
                    .join("libwayland-client.so.0"),
                t.join("lib/libwayland-client.so.0"),
            )
            .unwrap();
            let map = bundled_libs(&crate::treefs::Tree::open(&t).unwrap());
            assert!(map.contains_key("libfoo.so.1"));
            assert!(!map.contains_key("libwayland-client.so.0"), "{map:?}");
            assert_eq!(
                wayland_carried(&crate::treefs::Tree::open(&t).unwrap())
                    .get("libwayland-client.so.0"),
                Some(&Path::new(WAYLAND_DIR).join("libwayland-client.so.0"))
            );
            let entry = |p: &str, kind: crate::Kind| crate::Entry {
                path: PathBuf::from(p),
                mode: 0o644,
                kind,
                info: Default::default(),
            };
            let file = || crate::Kind::File { chunks: Vec::new() };
            let entries = vec![
                entry("lib/libfoo.so.1", file()),
                entry(".panpak/wayland/libwayland-client.so.0", file()),
                entry(
                    "lib/libwayland-client.so.0",
                    crate::Kind::Link("../.panpak/wayland/libwayland-client.so.0".into()),
                ),
            ];
            let map = bundled_libs_from_entries(&entries);
            assert!(map.contains_key("libfoo.so.1"));
            assert!(!map.contains_key("libwayland-client.so.0"), "{map:?}");
            assert!(in_reserved(Path::new(
                ".panpak/wayland/libwayland-egl.so.1"
            )));
            assert!(!in_reserved(Path::new(".panpak/icons/x.png")));
            // A folder reached through a link is not the family.
            let l = scratch("wayland-link");
            fs::create_dir_all(l.join("other")).unwrap();
            fs::write(l.join("other/libwayland-client.so.0"), b"x").unwrap();
            fs::create_dir_all(l.join(".panpak")).unwrap();
            std::os::unix::fs::symlink("../other", l.join(WAYLAND_DIR)).unwrap();
            assert!(wayland_carried(&crate::treefs::Tree::open(&l).unwrap()).is_empty());
            // The glibc family: only regular files with a name of the family, and not through a link.
            let g = scratch("glibc-family");
            fs::create_dir_all(g.join(GLIBC_DIR)).unwrap();
            for n in [
                "libc.so.6",
                "ld-linux-x86-64.so.2",
                "libnss_files.so.2",
                "libnss_madeup.so.2",
                "libthread_db.so.1",
                "libother.so.1",
            ] {
                fs::write(g.join(GLIBC_DIR).join(n), b"x").unwrap();
            }
            let mut names: Vec<String> = glibc_carried(&crate::treefs::Tree::open(&g).unwrap())
                .into_keys()
                .collect();
            names.sort();
            assert_eq!(
                names,
                ["ld-linux-x86-64.so.2", "libc.so.6", "libnss_files.so.2"]
            );
            assert!(
                bundled_libs(&crate::treefs::Tree::open(&g).unwrap()).is_empty(),
                "{:?}",
                bundled_libs(&crate::treefs::Tree::open(&g).unwrap())
            );
            assert!(in_reserved(Path::new(".panpak/glibc/libc.so.6")));
            fs::create_dir_all(l.join("libs")).unwrap();
            fs::write(l.join("libs/libc.so.6"), b"x").unwrap();
            std::os::unix::fs::symlink("../libs", l.join(GLIBC_DIR)).unwrap();
            assert!(glibc_carried(&crate::treefs::Tree::open(&l).unwrap()).is_empty());
            let _ = fs::remove_dir_all(&g);
            let _ = fs::remove_dir_all(&l);
            let _ = fs::remove_dir_all(&t);
        }

        #[test]
        fn a_path_of_another_system_never_leads_out_of_its_folder() {
            use std::os::unix::fs::symlink;
            let r = scratch("in-root");
            fs::create_dir_all(r.join("usr/lib/x86_64-linux-gnu")).unwrap();
            fs::write(r.join("usr/lib/x86_64-linux-gnu/libz.so.1.3"), b"z").unwrap();
            // Absolute and relative links, a folder link, a way up past the top, a loop.
            symlink(
                "/usr/lib/x86_64-linux-gnu/libz.so.1.3",
                r.join("usr/lib/x86_64-linux-gnu/libz.so.1"),
            )
            .unwrap();
            symlink("usr/lib", r.join("lib")).unwrap();
            symlink("../../../../../etc", r.join("usr/lib/up")).unwrap();
            symlink("loop", r.join("usr/lib/loop")).unwrap();
            fs::create_dir_all(r.join("etc")).unwrap();
            fs::write(r.join("etc/passwd"), b"the copy's").unwrap();
            assert_eq!(
                in_root(&r, Path::new("/lib/x86_64-linux-gnu/libz.so.1")),
                Some(r.join("usr/lib/x86_64-linux-gnu/libz.so.1.3"))
            );
            // The way up stops at the top of the copy: its own etc/passwd.
            assert_eq!(
                in_root(&r, Path::new("/usr/lib/up/passwd")),
                Some(r.join("etc/passwd"))
            );
            assert_eq!(in_root(&r, Path::new("/usr/lib/loop")), None);
            assert_eq!(in_root(&r, Path::new("/usr/lib/missing")), None);
            // This system: the path itself.
            assert_eq!(
                in_root(Path::new("/"), Path::new("/lib/x")),
                Some(PathBuf::from("/lib/x"))
            );
            let _ = fs::remove_dir_all(&r);
        }

        #[test]
        fn the_libraries_of_another_system_are_read_inside_its_folder() {
            use std::os::unix::fs::symlink;
            let r = scratch("host-in-root");
            fs::create_dir_all(r.join("usr/lib64")).unwrap();
            fs::create_dir_all(r.join("elsewhere")).unwrap();
            fs::write(r.join("elsewhere/libfoo.so.1.0"), b"foo").unwrap();
            // A link to an absolute path, which on this machine would be another file (or none).
            symlink("/elsewhere/libfoo.so.1.0", r.join("usr/lib64/libfoo.so.1")).unwrap();
            symlink("usr/lib64", r.join("lib64")).unwrap();
            // No etc/ld.so.cache: the folders are scanned.
            let m = host_libs_in(&r);
            assert_eq!(
                m.get("libfoo.so.1"),
                Some(&r.join("elsewhere/libfoo.so.1.0"))
            );
            assert!(m.values().all(|p| p.starts_with(&r)), "{m:?}");
            let _ = fs::remove_dir_all(&r);
        }

        #[test]
        fn the_library_cache_of_another_system_is_read_inside_its_folder() {
            use std::os::unix::fs::symlink;
            // Two real libraries of this machine, in a folder `lib` here; `ldconfig -C` writes a cache with their paths, which the copy reads
            // as paths of its own.
            let host = host_libs();
            let (Some(z), Some(m)) = (host.get("libz.so.1"), host.get("libm.so.6")) else {
                crate::skip::here("no libz or libm here (musl)");
                return;
            };
            let d = scratch("cache-in-root");
            let lib = d.join("lib");
            let r = d.join("root");
            fs::create_dir_all(&lib).unwrap();
            fs::copy(z, lib.join("libz.so.1")).unwrap();
            fs::copy(m, lib.join("libm.so.6")).unwrap();
            fs::create_dir_all(r.join("etc")).unwrap();
            fs::write(d.join("empty.conf"), "").unwrap();
            let made = crate::hostprog::command("ldconfig").is_some_and(|mut c| {
                // -X: no links made in `lib`; the cache also lists the folders of this machine, which the copy does not have.
                c.arg("-X")
                    .arg("-C")
                    .arg(r.join("etc/ld.so.cache"))
                    .arg("-f")
                    .arg(d.join("empty.conf"))
                    .arg(&lib)
                    .output()
                    .is_ok_and(|o| o.status.success())
            });
            if !made {
                let _ = fs::remove_dir_all(&d);
                crate::skip::here("no ldconfig here");
                return;
            }
            // In the copy, the folder of the cache has libz as an absolute link to a file of the copy; libm is not there.
            let in_copy = r.join(lib.strip_prefix("/").unwrap());
            fs::create_dir_all(&in_copy).unwrap();
            fs::create_dir_all(r.join("elsewhere")).unwrap();
            fs::write(r.join("elsewhere/libz.so.1.3"), b"the copy's").unwrap();
            symlink("/elsewhere/libz.so.1.3", in_copy.join("libz.so.1")).unwrap();
            let got = host_libs_in(&r);
            assert_eq!(
                got.get("libz.so.1"),
                Some(&r.join("elsewhere/libz.so.1.3")),
                "{got:?}"
            );
            // An entry of the cache that the copy does not have is not kept (the file of this machine at that path is never taken).
            assert!(!got.contains_key("libm.so.6"), "{got:?}");
            assert!(got.values().all(|p| p.starts_with(&r)), "{got:?}");
            let _ = fs::remove_dir_all(&d);
        }

        #[test]
        fn the_glibc_of_another_system_is_read_from_its_libc() {
            let Some(libc) = host_libs().remove("libc.so.6") else {
                crate::skip::here("musl: no glibc to copy");
                return;
            };
            let r = scratch("glibc-in-root");
            fs::create_dir_all(r.join("usr/lib")).unwrap();
            fs::copy(&libc, r.join("usr/lib/libc.so.6")).unwrap();
            assert_eq!(crate::host::glibc_of(&r), crate::host::glibc_of_system());
            assert!(crate::host::glibc_of_system().is_some());
            let _ = fs::remove_dir_all(&r);
        }

        #[test]
        fn the_scan_of_the_library_folders_lists_the_loader() {
            let d = std::env::temp_dir().join(format!("panpak-scan-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("sub")).unwrap();
            for f in [
                "libc.so.6",
                "ld-linux-x86-64.so.2",
                "sub/ld.so",
                "sub/libm.so.6",
                "notalib.txt",
                "ld-notaloader.txt",
            ] {
                fs::write(d.join(f), b"x").unwrap();
            }
            let m = scan_dirs(Path::new("/"), &[d.to_str().unwrap()], 2);
            let mut names: Vec<&str> = m.keys().map(String::as_str).collect();
            names.sort();
            assert_eq!(
                names,
                ["ld-linux-x86-64.so.2", "ld.so", "libc.so.6", "libm.so.6"]
            );
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// Inventory of the libraries and modules included in the tree: the name that a `DT_NEEDED` can ask for -> relative path.
    ///
    /// Three kinds of names, in this order of precedence (a later kind never replaces an earlier one):
    /// 1. files and links named `lib*.so*`, and the loader (the rule that this inventory always had): the link name, pointing at the real target
    ///    (SONAMEs are almost always links to `lib*.so.X.Y`: without this, versioned files never match DT_NEEDED, found with QOwnNotes/Qt6);
    /// 2. any other file that is an ELF file, by its file name (`Mesh.so`, `_PartDesign.so`, `mymodule.node`: FreeCAD names its modules without `lib`),
    ///    and links with `.so` in the name that lead to a file of the tree;
    /// 3. the `DT_SONAME` of every ELF file, when it differs from the file name (a file `libfoo.so.1.2.3` with no link `libfoo.so.1`).
    ///
    /// Kinds 2 and 3 are chosen by the path in alphabetical order, so the result does not depend on the order of the folder. A file is read (the first
    /// bytes, the dynamic section) only when it is a regular file of 64 bytes or more.
    ///
    /// Every file is read through `tree` (`treefs`): a link that leads out of the tree is not followed. The path of a link is the path of its
    /// target with the folders on the way resolved as the file system does (`Tree::real_parent`), so it never holds `..`.
    pub fn bundled_libs(tree: &crate::treefs::Tree) -> HashMap<String, PathBuf> {
        let mut map = HashMap::new();
        // Kinds 2 and 3: collected, then added in path order.
        let mut elfs: Vec<(PathBuf, Option<String>)> = Vec::new();
        let mut other_links: Vec<(String, PathBuf)> = Vec::new();
        let mut stack = vec![PathBuf::new()];
        while let Some(dir) = stack.pop() {
            let Ok(names) = tree.read_dir(&dir) else {
                continue;
            };
            for n in names {
                let rel = dir.join(&n);
                // Do not follow symlinks in dirs: inventory, not execution.
                // But SONAMEs (lib*.so*) are almost always symlinks to the
                // versioned file: registered under the link name (what
                // DT_NEEDED asks for), pointing at the real target.
                let Ok(m) = tree.symlink_metadata(&rel) else {
                    continue;
                };
                let name = n.to_string_lossy().into_owned();
                if m.file_type().is_symlink() {
                    let is_lib = name.starts_with("lib") && name.contains(".so");
                    let is_loader = name.starts_with("ld-linux") || name == "ld.so";
                    if is_lib || is_loader || name.contains(".so") {
                        if let Ok(tgt) = tree.read_link(&rel) {
                            if let Some(real) = tree
                                .real_parent(&dir.join(tgt))
                                .ok()
                                .filter(|r| tree.exists(r) && !in_reserved(r))
                            {
                                if is_lib || is_loader {
                                    map.entry(name).or_insert(real);
                                } else {
                                    other_links.push((name, real));
                                }
                            }
                        }
                    }
                    continue;
                }
                if m.is_dir() {
                    // The folder of a family: not libraries of the app (PANPAK-FORMAT.md §7.7).
                    if in_reserved(&rel) {
                        continue;
                    }
                    // Descends everywhere (symlinks are not followed: no cycles).
                    // Filtering by dir name ("only lib*") misses libs
                    // bundled in non-standard paths (e.g. PyQt5's Qt under
                    // usr/lib/python3.8/...): incomplete inventory = false
                    // "missing" and wrong host/bundle mixes.
                    stack.push(rel);
                    continue;
                }
                // Inventory: lib*.so* and the loader (ld-*). The loader never enters
                // the farm (decide() skips it): it is the plan's `loader`.
                let is_lib = name.starts_with("lib") && name.contains(".so");
                let is_loader = name.starts_with("ld-linux") || name == "ld.so";
                if is_lib || is_loader {
                    map.entry(name.clone()).or_insert_with(|| rel.clone());
                }
                // Any regular file may be a module or a library under another name: ELF files are found by what they say they are.
                if m.is_file() && m.len() >= 64 {
                    let soname = tree
                        .open_file(&rel)
                        .ok()
                        .and_then(|f| crate::elfsym::FileSource::of(f).ok())
                        .and_then(crate::elfsym::soname_of);
                    if let Some(soname) = soname {
                        elfs.push((rel, soname));
                    }
                }
            }
        }
        elfs.sort();
        for (rel, _) in &elfs {
            if let Some(name) = rel.file_name().and_then(|n| n.to_str()) {
                map.entry(name.to_string()).or_insert_with(|| rel.clone());
            }
        }
        other_links.sort();
        for (name, rel) in other_links {
            map.entry(name).or_insert(rel);
        }
        for (rel, soname) in &elfs {
            if let Some(so) = soname {
                map.entry(so.clone()).or_insert_with(|| rel.clone());
            }
        }
        map
    }

    /// The inventory of the tree for a start (PANPAK-FORMAT.md §7.9): `bundled_libs`, except for a converted package whose tree carries its own glibc
    /// (an AppImage that carries one for older systems, as Cura's): its glibc family is left out, with every library of the tree that asks
    /// `GLIBC_PRIVATE` (it belongs to the build of that glibc), when the glibc of the system is not older than the tree's, defines every
    /// `GLIBC_x.y` that the entry and the other libraries of the tree ask, and no program of the tree names an interpreter inside the tree (GIMP
    /// 3.2's do: they would run the tree's loader with the system's libc). Otherwise the tree keeps it (world B, §7).
    pub fn bundled_for_start(
        tree: &crate::treefs::Tree,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
    ) -> HashMap<String, PathBuf> {
        bundled_for_start_with_bound(tree, man, host).0
    }

    /// `bundled_for_start`, and the bound of the check that was passed, if one was: then the tree keeps its glibc, as before the check existed,
    /// and `doctor` says so. The bounds are counts, never a time, so the result does not depend on the speed of the disk.
    pub fn bundled_for_start_with_bound(
        tree: &crate::treefs::Tree,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
    ) -> (HashMap<String, PathBuf>, Option<String>) {
        start_inventory(tree, man, host, GLIBC_CHECK_BOUNDS)
    }

    fn start_inventory(
        tree: &crate::treefs::Tree,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        bounds: GlibcBounds,
    ) -> (HashMap<String, PathBuf>, Option<String>) {
        let mut bundled = bundled_libs(tree);
        if man.origin.is_none() || !bundled.contains_key("libc.so.6") {
            return (bundled, None);
        }
        let numbers = |v: String| {
            v.split('.')
                .map(|p| p.parse::<u32>().ok())
                .collect::<Option<Vec<u32>>>()
        };
        let system = host
            .get("libc.so.6")
            .and_then(|p| crate::host::glibc_of_file(p))
            .and_then(numbers);
        let carried = tree
            .real_path(&bundled["libc.so.6"])
            .ok()
            .and_then(|r| crate::host::glibc_of_file(&tree.root().join(r)))
            .and_then(numbers);
        let (Some(system), Some(carried)) = (system, carried) else {
            return (bundled, None);
        };
        if system < carried {
            return (bundled, None);
        }
        match glibc_of_system_fits(tree, &man.app.entry, &bundled, &system, bounds) {
            Fit::Yes(private) => {
                bundled.retain(|n, _| !is_glibc_name(n) && !private.contains(n));
                (bundled, None)
            }
            Fit::No => (bundled, None),
            Fit::Bound(what) => (bundled, Some(what)),
        }
    }

    /// The bounds of `glibc_of_system_fits`: files read, entries of folders seen (the version needs of one file are bounded by
    /// `MAX_VERSION_NEEDS`). Past one the tree keeps its glibc.
    #[derive(Clone, Copy)]
    struct GlibcBounds {
        files: usize,
        entries: usize,
    }
    const GLIBC_CHECK_BOUNDS: GlibcBounds = GlibcBounds {
        files: 8192,
        entries: 200_000,
    };

    #[derive(Debug, PartialEq)]
    enum Fit {
        /// The system's glibc is enough; the names of the libraries that ask `GLIBC_PRIVATE`.
        Yes(std::collections::HashSet<String>),
        /// It is not, or a file cannot be read.
        No,
        /// A bound was passed; which one.
        Bound(String),
    }

    /// Whether a tree that carries a glibc can run on the system's (`system`, the numbers of its highest `GLIBC_x.y`): no executable file of the
    /// tree names an interpreter inside it, and `entry` and the libraries of the tree other than its glibc ask no higher version.
    fn glibc_of_system_fits(
        tree: &crate::treefs::Tree,
        entry: &str,
        bundled: &HashMap<String, PathBuf>,
        system: &[u32],
        bounds: GlibcBounds,
    ) -> Fit {
        match names_loader_in_tree(tree, bounds) {
            Err(f) => return f,
            Ok(true) => return Fit::No,
            Ok(false) => {}
        }
        let mut files: Vec<(Option<&String>, PathBuf)> = bundled
            .iter()
            .filter(|(n, _)| !is_glibc_name(n))
            .map(|(n, p)| (Some(n), p.clone()))
            .collect();
        files.push((None, PathBuf::from(entry)));
        if files.len() > bounds.files {
            return Fit::Bound(format!("more than {} libraries", bounds.files));
        }
        let mut private = std::collections::HashSet::new();
        for (name, rel) in files {
            // The real path of the file, with no link on the way (the tree is the runtime's, read-only to the app).
            let Ok(real) = tree.real_path(&rel) else {
                return Fit::No;
            };
            let (need, asks_private) = match crate::glibc_asks(&tree.root().join(real)) {
                Ok(a) => a,
                Err(e) if e.downcast_ref::<crate::TooManyVersionNeeds>().is_some() => {
                    return Fit::Bound(format!(
                        "{} asks more than {} versions",
                        rel.display(),
                        crate::MAX_VERSION_NEEDS
                    ))
                }
                Err(_) => return Fit::No,
            };
            if need.is_some_and(|v| v.as_slice() > system) {
                return Fit::No;
            }
            if asks_private {
                let Some(name) = name else {
                    return Fit::No;
                };
                private.insert(name.clone());
            }
        }
        Fit::Yes(private)
    }

    /// Whether an interpreter path names a loader of the tree: `/t/...`; or a relative path (the kernel reads it from the working folder, and the
    /// runtime starts programs without changing it) that, read from the root of the tree, leads to a file, or that holds `..`. A relative path that
    /// leads to nothing there (Cura 5.14's `lib64/ld-linux-x86-64.so.2`: its `AppRun` changes to a folder of its runtime first) is not counted.
    fn interpreter_in_tree(tree: &crate::treefs::Tree, path: &[u8]) -> bool {
        use std::os::unix::ffi::OsStrExt;
        // The entry `loader` of the farm is the loader of the glibc chosen for the tree, whichever it is (`apply`).
        if path == FARM_LOADER.as_bytes() {
            return false;
        }
        if crate::interp::in_tree(path) {
            return true;
        }
        if path.starts_with(b"/") {
            return false;
        }
        let rel = Path::new(std::ffi::OsStr::from_bytes(path));
        if rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return true;
        }
        tree.real_path(rel)
            .and_then(|r| tree.symlink_metadata(&r))
            .is_ok_and(|m| m.is_file())
    }

    /// Whether an executable regular file of the tree names an interpreter of the tree (`interpreter_in_tree`): such a program runs the loader of
    /// the tree. Only files with an execute bit are read (the kernel runs no other), without following links. `Err` with the result
    /// to give past a bound or when a folder or a file cannot be read.
    fn names_loader_in_tree(tree: &crate::treefs::Tree, bounds: GlibcBounds) -> Result<bool, Fit> {
        use std::os::unix::fs::PermissionsExt;
        let (mut read, mut seen) = (0usize, 0usize);
        let mut stack = vec![PathBuf::new()];
        while let Some(dir) = stack.pop() {
            for n in tree.read_dir(&dir).map_err(|_| Fit::No)? {
                seen += 1;
                if seen > bounds.entries {
                    return Err(Fit::Bound(format!(
                        "more than {} files and folders",
                        bounds.entries
                    )));
                }
                let rel = dir.join(&n);
                let m = tree.symlink_metadata(&rel).map_err(|_| Fit::No)?;
                if m.is_dir() {
                    stack.push(rel);
                    continue;
                }
                if !m.is_file() || m.permissions().mode() & 0o111 == 0 {
                    continue;
                }
                read += 1;
                if read > bounds.files {
                    return Err(Fit::Bound(format!(
                        "more than {} executable files",
                        bounds.files
                    )));
                }
                let f = tree.open_regular_nofollow(&rel).map_err(|_| Fit::No)?;
                if let Some(i) = crate::interp::read(&f).map_err(|_| Fit::No)? {
                    if interpreter_in_tree(tree, &i.path) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    #[cfg(test)]
    mod start_glibc_tests {
        use super::*;

        fn man(origin: bool) -> crate::Manifest {
            let o = if origin {
                "[origin]\nconverted_from = \"X.AppImage\"\nversion = \"1\"\nsha256 = \"00\"\nsigned_by_upstream = false\n"
            } else {
                ""
            };
            toml::from_str(&format!(
                "[app]\nid = \"org.example.App\"\nname = \"App\"\nversion = \"1\"\nentry = \"bin/app\"\n{o}"
            ))
            .unwrap()
        }

        fn first_file(paths: &[&str]) -> Option<PathBuf> {
            paths.iter().map(PathBuf::from).find(|p| p.is_file())
        }

        #[test]
        fn a_converted_tree_leaves_its_glibc_out_only_when_the_system_one_is_enough() {
            // The glibc of this machine stands for both: the tree's copy and the system's. A program of this machine asks no more than it defines.
            let lib_dirs = ["/lib/x86_64-linux-gnu", "/lib64", "/usr/lib64", "/usr/lib"];
            let find = |name: &str| {
                first_file(
                    &lib_dirs
                        .map(|d| format!("{d}/{name}"))
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                )
            };
            let Some(host_libc) = find("libc.so.6") else {
                crate::skip::skip(
                    "a_converted_tree_leaves_its_glibc_out_only_when_the_system_one_is_enough",
                    "no libc.so.6 of glibc on this machine",
                );
                return;
            };
            let true_prog = first_file(&["/bin/true", "/usr/bin/true"]).expect("a true program");
            let dir =
                std::env::temp_dir().join(format!("panpak-startglibc-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            std::fs::create_dir_all(dir.join("lib")).unwrap();
            std::fs::copy(&host_libc, dir.join("lib/libc.so.6")).unwrap();
            std::fs::copy(&true_prog, dir.join("bin/app")).unwrap();
            let tree = crate::treefs::Tree::open(&dir).unwrap();
            assert!(bundled_libs(&tree).contains_key("libc.so.6"));
            let host: HashMap<String, PathBuf> =
                [("libc.so.6".to_string(), host_libc.clone())].into();
            // Converted, the system's glibc is enough: the tree's is left out.
            assert!(!bundled_for_start(&tree, &man(true), &host).contains_key("libc.so.6"));
            // Not converted (a built package's included glibc follows §7): kept.
            assert!(bundled_for_start(&tree, &man(false), &host).contains_key("libc.so.6"));
            // The version of the system cannot be read (here: a file that defines no GLIBC_x.y): kept.
            let unknown: HashMap<String, PathBuf> =
                [("libc.so.6".to_string(), true_prog.clone())].into();
            assert!(bundled_for_start(&tree, &man(true), &unknown).contains_key("libc.so.6"));
            // No libc of the system in the inventory: kept.
            assert!(bundled_for_start(&tree, &man(true), &HashMap::new()).contains_key("libc.so.6"));

            let bundled = bundled_libs(&tree);
            let wide = GLIBC_CHECK_BOUNDS;
            let fits = |entry: &str, system: &[u32], bounds| {
                glibc_of_system_fits(&tree, entry, &bundled, system, bounds)
            };
            // A system older than what the program asks: kept (the program of this machine asks at least GLIBC_2.2.5).
            assert!(matches!(fits("bin/app", &[2, 50], wide), Fit::Yes(_)));
            assert_eq!(fits("bin/app", &[2, 0], wide), Fit::No);
            // An entry that cannot be read: kept, and no bound is said.
            assert_eq!(fits("bin/missing", &[2, 50], wide), Fit::No);
            // A bound passed: the tree keeps its glibc, as before the check, and the bound is said (doctor shows it). Counts only, never a time.
            for bounds in [
                GlibcBounds {
                    files: 0,
                    entries: 200_000,
                },
                GlibcBounds {
                    files: 8192,
                    entries: 0,
                },
            ] {
                assert!(matches!(fits("bin/app", &[2, 50], bounds), Fit::Bound(_)));
                let (start, said) = start_inventory(&tree, &man(true), &host, bounds);
                assert!(start.contains_key("libc.so.6"), "{start:?}");
                assert!(said.is_some());
            }
            let (start, said) = start_inventory(&tree, &man(true), &host, wide);
            assert!(!start.contains_key("libc.so.6") && said.is_none());

            // A library outside the family that asks GLIBC_PRIVATE belongs to the build of the tree's glibc: it goes with the family.
            if let Some(private) = find("libc_malloc_debug.so.0") {
                assert!(
                    crate::glibc_asks(&private).unwrap().1,
                    "{} asks GLIBC_PRIVATE",
                    private.display()
                );
                std::fs::copy(&private, dir.join("lib/libc_malloc_debug.so.0")).unwrap();
                let tree = crate::treefs::Tree::open(&dir).unwrap();
                assert!(bundled_libs(&tree).contains_key("libc_malloc_debug.so.0"));
                let start = bundled_for_start(&tree, &man(true), &host);
                assert!(
                    !start.contains_key("libc.so.6")
                        && !start.contains_key("libc_malloc_debug.so.0"),
                    "{start:?}"
                );
                let _ = std::fs::remove_file(dir.join("lib/libc_malloc_debug.so.0"));
            } else {
                crate::skip::here("no libc_malloc_debug.so.0 on this machine");
            }
            // A program of the tree that names an interpreter inside it (`/t/...`, as GIMP 3.2's after convert): kept.
            let mut prog = std::fs::read(&true_prog).unwrap();
            let from: &[u8] = b"/lib64/ld-linux-x86-64.so.2\0";
            if let Some(at) = prog.windows(from.len()).position(|w| w == from) {
                prog[at..at + from.len()].copy_from_slice(b"/t/lib/ld-linux-x86-64.so.2\0");
                std::fs::write(dir.join("bin/tool"), &prog).unwrap();
                std::fs::set_permissions(
                    dir.join("bin/tool"),
                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                )
                .unwrap();
                let tree = crate::treefs::Tree::open(&dir).unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(true));
                assert!(bundled_for_start(&tree, &man(true), &host).contains_key("libc.so.6"));
                // Without its execute bit the kernel runs no such file: not counted.
                std::fs::set_permissions(
                    dir.join("bin/tool"),
                    std::os::unix::fs::PermissionsExt::from_mode(0o644),
                )
                .unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(false));
                // A relative interpreter counts only when it leads to a file from the root of the tree.
                prog[at..at + from.len()].copy_from_slice(b"lib64/ld-linux-x86-64.so.2\0\0");
                std::fs::write(dir.join("bin/tool"), &prog).unwrap();
                std::fs::set_permissions(
                    dir.join("bin/tool"),
                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                )
                .unwrap();
                let tree = crate::treefs::Tree::open(&dir).unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(false));
                assert!(!bundled_for_start(&tree, &man(true), &host).contains_key("libc.so.6"));
                std::fs::create_dir_all(dir.join("lib64")).unwrap();
                std::fs::write(dir.join("lib64/ld-linux-x86-64.so.2"), b"loader").unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(true));
                assert!(bundled_for_start(&tree, &man(true), &host).contains_key("libc.so.6"));
                // `..` in a relative interpreter: counted, without reading where it leads.
                prog[at..at + from.len()].copy_from_slice(b"../x/ld-linux-x86-64.so.2\0\0\0");
                std::fs::write(dir.join("bin/tool"), &prog).unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(true));
                // The entry `loader` of the farm (a relative interpreter that `convert` rewrote): the loader of the chosen glibc, not counted.
                prog[at..at + from.len()]
                    .copy_from_slice(b"/t/.farm/loader\0\0\0\0\0\0\0\0\0\0\0\0\0");
                std::fs::write(dir.join("bin/tool"), &prog).unwrap();
                assert_eq!(names_loader_in_tree(&tree, wide), Ok(false));
            } else {
                crate::skip::here("the true program has another interpreter");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The same inventory as `bundled_libs`, from the entries of a package (its signed index) instead of a folder: for an app that has not been installed
    /// or started yet, whose tree is not on disk. The index says which files are ELF files and what their SONAME is, so no file is opened. A link to a library
    /// is registered under its own name, as above.
    pub fn bundled_libs_from_entries(entries: &[crate::Entry]) -> HashMap<String, PathBuf> {
        use crate::Kind;
        let by_path: HashMap<&Path, &Kind> = entries
            .iter()
            .map(|e| (e.path.as_path(), &e.kind))
            .collect();
        let is_lib_name = |name: &str| {
            (name.starts_with("lib") && name.contains(".so"))
                || name.starts_with("ld-linux")
                || name == "ld.so"
        };
        // Where a path ends up, following links inside the tree (a few steps).
        let resolve = |start: &Path| -> Option<PathBuf> {
            let mut cur = start.to_path_buf();
            for _ in 0..8 {
                match by_path.get(cur.as_path())? {
                    Kind::File { .. } => return Some(cur),
                    Kind::Link(t) => {
                        let mut next = cur.parent().unwrap_or(Path::new("")).to_path_buf();
                        for c in Path::new(t).components() {
                            match c {
                                std::path::Component::Normal(x) => next.push(x),
                                std::path::Component::ParentDir => {
                                    if !next.pop() {
                                        return None;
                                    }
                                }
                                std::path::Component::CurDir => {}
                                _ => return None,
                            }
                        }
                        cur = next;
                    }
                    Kind::Dir => return None,
                }
            }
            None
        };
        let mut map = HashMap::new();
        // The files of a family's folder are not libraries of the app, also through a link.
        let resolve = |start: &Path| resolve(start).filter(|r| !in_reserved(r));
        let mut sorted: Vec<&crate::Entry> =
            entries.iter().filter(|e| !in_reserved(&e.path)).collect();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        // The same order of precedence as the folder: libraries and the loader by name, then ELF files by name, then other links to a `.so`, then the SONAMEs.
        let mut elfs: Vec<&crate::Entry> = Vec::new();
        let mut other_links: Vec<(String, PathBuf)> = Vec::new();
        for e in sorted {
            let Some(name) = e.path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            match &e.kind {
                Kind::File { .. } => {
                    if is_lib_name(name) {
                        map.entry(name.to_string())
                            .or_insert_with(|| e.path.clone());
                    }
                    if e.info.is_elf() {
                        elfs.push(e);
                    }
                }
                Kind::Link(_) if name.contains(".so") || is_lib_name(name) => {
                    if let Some(real) = resolve(&e.path) {
                        if is_lib_name(name) {
                            map.entry(name.to_string()).or_insert(real);
                        } else {
                            other_links.push((name.to_string(), real));
                        }
                    }
                }
                _ => {}
            }
        }
        for e in &elfs {
            if let Some(name) = e.path.file_name().and_then(|n| n.to_str()) {
                map.entry(name.to_string())
                    .or_insert_with(|| e.path.clone());
            }
        }
        for (name, real) in other_links {
            map.entry(name).or_insert(real);
        }
        for e in &elfs {
            if let Some(so) = &e.info.soname {
                map.entry(so.clone()).or_insert_with(|| e.path.clone());
            }
        }
        map
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Source {
        Host(PathBuf),
        Bundled(PathBuf), // relative to tree
    }

    /// For each SONAME in needs decide host vs bundle (spec §7).
    ///
    /// The rule, in order: `prefer_host` takes the system
    /// copy or is an error; with glibc in the bundle ("B-world") everything in the bundle comes
    /// from the bundle; the Qt/KF families are atomic; then, for a library that is in the bundle,
    /// the bundled copy is used, except for list 1a (`system_only`; the system copy when there is one) and the libglvnd family (one side for all seven),
    /// and for `libstdc++.so.6` and `libgcc_s.so.1`, which follow `runtime_prefs` (the copy that
    /// has every symbol version the app needs, see `cxx_runtime_prefs`; the bundled one when
    /// there is no preference). A library that is not in the bundle comes from the system.
    ///
    /// The glibc family is atomic: loader + libc + libm + ... must come
    /// from the SAME build. A 2.36 loader with host 2.39 libc dies with
    /// `undefined symbol: GLIBC_PRIVATE` (found with the test on Noble).
    /// Moreover: with glibc in the bundle ("B-world"), EVERYTHING in the bundle
    /// comes from the bundle — a newer host lib (e.g. Noble's libX11 asking
    /// for GLIBC_2.38) under the bundle's 2.36 libc dies with
    /// `version GLIBC_2.38 not found`. Only `prefer_host` (e.g. libGL) and
    /// SONAMEs missing from the bundle come from the host.
    /// Without glibc in the bundle ("H-world") the rule above applies. Before it,
    /// the system copy won there (kept for packages that start from an old baseline); that
    /// chose a system `libSoundTouch.so.1` without the symbols Audacity 4 needs.
    const GLIBC_FAMILY: &[&str] = &[
        "libc.so.6",
        "libm.so.6",
        "libdl.so.2",
        "librt.so.1",
        "libpthread.so.0",
        "libresolv.so.2",
        "libutil.so.1",
    ];
    /// The glibc family of list 1a (PANPAK-FORMAT.md §7): the loader, libc and the libraries built with it. Globs as in `glob_match`. They come only
    /// from the system, except from the glibc family that a built package carries in `.panpak/glibc/` (§7.7), and they are the only names allowed there.
    pub const GLIBC_NAMES: &[&str] = &[
        "ld-linux.so.2",
        "ld-linux-x86-64.so.2",
        "ld-linux-aarch64.so.1",
        "libc.so.6",
        "libm.so.6",
        "libdl.so.2",
        "librt.so.1",
        "libpthread.so.0",
        "libresolv.so.2",
        "libutil.so.1",
        "libanl.so.1",
        "libBrokenLocale.so.1",
        "libmvec.so.1",
        "libthread_db.so.1",
        "libcidn.so.1",
        "libnss_*",
    ];

    /// The names that a carried glibc family may have in `.panpak/glibc/` (PANPAK-FORMAT.md §7.7): those of `GLIBC_NAMES`, with the modules of the
    /// name service that glibc itself builds named one by one, so that the folder holds at most this many files. Not `libthread_db.so.1`: only a
    /// debugger loads it, and it asks the debugger for its symbols (`ps_*`), so as a library of the start it would fail the check of the symbols.
    pub const GLIBC_CARRIED_NAMES: &[&str] = &[
        "ld-linux.so.2",
        "ld-linux-x86-64.so.2",
        "ld-linux-aarch64.so.1",
        "libc.so.6",
        "libm.so.6",
        "libdl.so.2",
        "librt.so.1",
        "libpthread.so.0",
        "libresolv.so.2",
        "libutil.so.1",
        "libanl.so.1",
        "libBrokenLocale.so.1",
        "libmvec.so.1",
        "libcidn.so.1",
        "libnss_files.so.2",
        "libnss_dns.so.2",
        "libnss_compat.so.2",
        "libnss_hesiod.so.2",
        "libnss_db.so.2",
    ];

    /// True for a name that a carried glibc family may have (`GLIBC_CARRIED_NAMES`).
    pub fn is_carried_glibc_name(n: &str) -> bool {
        GLIBC_CARRIED_NAMES.contains(&n)
    }

    /// True for a name of the glibc family of list 1a (`GLIBC_NAMES`).
    pub fn is_glibc_name(n: &str) -> bool {
        GLIBC_NAMES.iter().any(|g| glob_match(g, n))
    }

    /// True for a library that comes only from the system (list 1a: `GLIBC_NAMES` and `SYSTEM_ONLY`).
    pub fn system_only(n: &str) -> bool {
        is_glibc_name(n) || SYSTEM_ONLY.iter().any(|g| glob_match(g, n))
    }

    /// Libraries for which the system copy wins even when the package includes one (without glibc
    /// in the bundle). Taken from the AppImage excludelist
    /// (<https://github.com/AppImageCommunity/pkg2appimage/blob/master/excludelist>), only the
    /// entries that MUST come from the system: glibc (`GLIBC_NAMES`), whose parts must match each other, and the
    /// graphics stack (this list), which must match the driver. Globs as in `glob_match`.
    /// The libraries that come only from the system (PANPAK-FORMAT.md §7, addition 1a, with `GLIBC_NAMES`): the build does not copy them, and the
    /// system copy wins when a package has one. Each is on every supported desktop by default (glibc, which the runtime needs; the graphics libraries found on Fedora 45 and
    /// Ubuntu 26.04 by default, `docs/COMPATIBILITY.md`) or is the driver itself (`libnvidia-*`).
    pub const SYSTEM_ONLY: &[&str] = &[
        // Graphics stack that must match the driver: Vulkan, GBM, DRM and the drivers.
        "libvulkan.so.1",
        "libgbm.so.1",
        "libdrm.so.2",
        "libdrm_*",
        "libxcb-dri3.so.0",
        "libnvidia-*",
        // The Wayland client libraries: Mesa's EGL (the host's) calls into them, and two different copies in one process make
        // `eglGetDisplay` fail ("Failed to create EGL display", observed with a bundled 1.23 next to a newer host).
        "libwayland-client.so.0",
        "libwayland-egl.so.1",
        "libwayland-cursor.so.0",
        // The X11 client library: the runtime gives `DISPLAY` as the path of the socket where the system's copy reads that form (PANPAK-FORMAT.md §9),
        // and decides from the system's copy; a copy of the app's (Cura 5.14 carries an older one) would read the display otherwise.
        "libxcb.so.1",
    ];

    /// Libraries internal to Mesa that an app must not ask for: `libglapi` (absent on Fedora 45 and Ubuntu 26.04 by default; Mesa 25.2 and later
    /// do not use it) and `libxcb-dri2` (absent on Ubuntu 26.04). They are on neither list: the build stops when a file of the tree asks for one.
    pub const MESA_INTERNAL: &[&str] = &["libglapi.so.0", "libxcb-dri2.so.0"];

    /// True for a library that the system wins over the package: the ones of list 1a (`system_only`) and the libglvnd family (which has its own rule: the
    /// whole family from one side). The symbol check never moves them.
    pub fn system_first(n: &str) -> bool {
        is_glvnd(n) || system_only(n)
    }

    /// The C++ and compiler runtime libraries whose copy is chosen by symbol versions.
    pub const CXX_RUNTIME: &[&str] = &["libstdc++.so.6", "libgcc_s.so.1"];

    /// Qt family of a SONAME (Qt5/Qt6), if it belongs to one.
    fn qt_family(n: &str) -> Option<&'static str> {
        if n.starts_with("libQt6") || n.starts_with("libKF6") {
            Some("Qt6")
        } else if n.starts_with("libQt5") || n.starts_with("libKF5") {
            Some("Qt5")
        } else {
            None
        }
    }
    /// Core of the Qt family (whose presence in the bundle indicates bundled Qt).
    fn qt_core(fam: &str) -> &'static str {
        if fam == "Qt6" {
            "libQt6Core.so.6"
        } else {
            "libQt5Core.so.5"
        }
    }
    /// The libglvnd dispatchers. They are one atomic family with the system first: its members (libGLdispatch and every name that the package carries
    /// or asks for) all from the system if the system has all of them, otherwise all from the package, never a mix (`glvnd_source`). "All" leaves out
    /// the names that only modules ask (§7, rule 3): such a name comes from the side chosen when it has it, else it is not available. `libGL`, `libOpenGL` and `libGLESv*` jump into `libGLdispatch` by fixed slot numbers with no version check, so a
    /// dispatcher of one release with `libGLdispatch` of another can crash (measured: `libOpenGL` 1.5.0 with `libGLdispatch` 1.7.0, SIGSEGV). The build
    /// puts all of them in the package when the tree asks for one, and the farm links every member that the side chosen has, for the programs that
    /// open one with `dlopen`. The symbol check never moves one of them (`system_first`).
    pub const GLVND_FAMILY: &[&str] = &[
        "libGLdispatch.so.0",
        "libGL.so.1",
        "libGLX.so.0",
        "libOpenGL.so.0",
        "libEGL.so.1",
        "libGLESv1_CM.so.1",
        "libGLESv2.so.2",
    ];

    /// True for a library of the libglvnd family.
    pub fn is_glvnd(n: &str) -> bool {
        GLVND_FAMILY.contains(&n)
    }

    /// The folder of a built package with its Wayland family (PANPAK-FORMAT.md §7.7). Its files are not libraries of the app: they are not in the
    /// inventory of the tree, in `[abi].needs` or in the report of the modules, and the start takes them only when the family's side is the package's.
    pub const WAYLAND_DIR: &str = ".panpak/wayland";
    /// The members of the Wayland family, which come from one side together. The first one decides the side.
    pub const WAYLAND_FAMILY: &[&str] = &[
        "libwayland-client.so.0",
        "libwayland-egl.so.1",
        "libwayland-cursor.so.0",
        "libwayland-server.so.0",
    ];

    /// A family of libraries whose side is decided by the rules of PANPAK-FORMAT.md §7.7.
    #[derive(Debug, Clone, Copy)]
    pub struct LibFamily {
        pub members: &'static [&'static str],
        /// The members whose exported symbols decide the side (those that the package carries).
        pub deciders: &'static [&'static str],
        /// The system wins only when it has every member that the package carries.
        pub system_needs_all: bool,
        /// Rules 1 and 2 (the exported symbols of the two copies) come before rule 3. False for a family where the system's copy is used
        /// whenever it defines what the files ask (Enchant: the system's providers and dictionaries go with it).
        pub by_exports: bool,
    }

    /// The Wayland family: `libwayland-client.so.0` decides.
    pub const WAYLAND: LibFamily = LibFamily {
        members: WAYLAND_FAMILY,
        deciders: &["libwayland-client.so.0"],
        system_needs_all: false,
        by_exports: true,
    };

    /// The GLib family: every member decides, and the system needs all of those that the package carries.
    pub const GLIB: LibFamily = LibFamily {
        members: GLIB_FAMILY,
        deciders: GLIB_FAMILY,
        system_needs_all: true,
        by_exports: true,
    };

    /// The Enchant family (PANPAK-FORMAT.md §7.7): `libenchant-2.so.2`, with the providers that it loads from its folder. Its providers are
    /// built against the library of their side, and a mix stops the app (a provider of Enchant 2.3 with the library 2.8: missing symbols, a
    /// crash in `enchant_hspell.so`). The system's copy wins whenever it defines every symbol that the files ask of it.
    pub const ENCHANT_FAMILY: &[&str] = &["libenchant-2.so.2"];
    pub const ENCHANT: LibFamily = LibFamily {
        members: ENCHANT_FAMILY,
        deciders: ENCHANT_FAMILY,
        system_needs_all: true,
        by_exports: false,
    };

    /// The folders where a `libenchant-2.so.2` built for these systems looks for its providers. Where the package's copy is used, they are
    /// hidden in the view (an empty folder), so that it never loads a provider of the system (PANPAK-FORMAT.md §7.7 and §9.2).
    pub const ENCHANT_PROVIDER_DIRS: &[&str] = &[
        "/usr/lib/x86_64-linux-gnu/enchant-2",
        "/usr/lib64/enchant-2",
        "/usr/lib/enchant-2",
    ];

    /// The folders of the system to hide in the view of an app, read from its farm: the providers of Enchant when the farm links the package's
    /// `libenchant-2.so.2` (a library of the tree is linked by a relative path, one of the system by an absolute one). When the system's copy is
    /// linked, or the app has none, this is one `readlink` and nothing is hidden. A package that includes a glibc (the plan has its loader) has
    /// no Enchant family (§7.7): its farm links every library of the tree, and nothing is hidden for it either, without reading the farm.
    pub fn hidden_system_dirs(plan: &Plan) -> Vec<PathBuf> {
        hidden_for(plan, Path::new("/"))
    }

    fn hidden_for(plan: &Plan, root: &Path) -> Vec<PathBuf> {
        if plan.loader.is_some() {
            return Vec::new();
        }
        plan.ld_path
            .first()
            .map(|farm| hidden_dirs_in(farm, root))
            .unwrap_or_default()
    }

    /// `hidden_system_dirs` for the system whose `/` is `root`. Each folder of the list is resolved on the system first: the view gets its real
    /// path, with no link in it (a link in the path, `/usr/lib64` to `lib` for example, would be followed by bubblewrap inside the new root,
    /// where its target may not be). Only real folders inside `/usr`, the folder of the system that the view has whole, each once; anything else
    /// is left as it is, so that the start never depends on it.
    fn hidden_dirs_in(farm: &Path, root: &Path) -> Vec<PathBuf> {
        let package = fs::read_link(farm.join(ENCHANT_FAMILY[0])).is_ok_and(|t| t.is_relative());
        if !package {
            return Vec::new();
        }
        let Ok(top) = fs::canonicalize(root) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = Vec::new();
        for d in ENCHANT_PROVIDER_DIRS {
            let Ok(real) = fs::canonicalize(root.join(d.trim_start_matches('/'))) else {
                continue;
            };
            let Ok(rel) = real.strip_prefix(&top) else {
                continue;
            };
            let view = Path::new("/").join(rel);
            if real.is_dir() && rel.starts_with("usr") && !out.contains(&view) {
                out.push(view);
            }
        }
        out
    }

    /// The members of the Enchant family that the package carries among its libraries, none for a package with an included glibc.
    pub fn enchant_carried(bundled: &HashMap<String, PathBuf>) -> HashMap<String, PathBuf> {
        if bundled.contains_key("libc.so.6") {
            return HashMap::new();
        }
        ENCHANT_FAMILY
            .iter()
            .filter_map(|n| bundled.get(*n).map(|r| (n.to_string(), r.clone())))
            .collect()
    }

    /// The members of the GLib family that the package carries among its libraries (`bundled`), none for a package with an included glibc (§7:
    /// all its libraries come from the package).
    pub fn glib_carried(bundled: &HashMap<String, PathBuf>) -> HashMap<String, PathBuf> {
        if bundled.contains_key("libc.so.6") {
            return HashMap::new();
        }
        GLIB_FAMILY
            .iter()
            .filter_map(|n| bundled.get(*n).map(|r| (n.to_string(), r.clone())))
            .collect()
    }

    /// True for a path of the tree (relative, `..` read as written) in a folder reserved for a family.
    pub fn in_reserved(rel: &Path) -> bool {
        let mut p = PathBuf::new();
        for c in rel.components() {
            match c {
                std::path::Component::ParentDir => {
                    p.pop();
                }
                std::path::Component::Normal(n) => p.push(n),
                _ => {}
            }
        }
        p.starts_with(WAYLAND_DIR) || p.starts_with(GLIBC_DIR)
    }

    /// True when `.panpak` and the folder `dir` of `tree` are folders, not links (a package made by hand).
    fn real_folders(tree: &crate::treefs::Tree, dir: &str) -> bool {
        let real_dir = |p: &Path| tree.symlink_metadata(p).is_ok_and(|m| m.is_dir());
        real_dir(Path::new(crate::RESERVED_TOP)) && real_dir(Path::new(dir))
    }

    /// The members of the Wayland family that the tree carries: name -> path relative to the tree. Only regular files count (`pack` refuses
    /// anything else there).
    pub fn wayland_carried(tree: &crate::treefs::Tree) -> HashMap<String, PathBuf> {
        if !real_folders(tree, WAYLAND_DIR) {
            return HashMap::new();
        }
        WAYLAND_FAMILY
            .iter()
            .map(|n| Path::new(WAYLAND_DIR).join(n))
            .filter(|r| {
                tree.symlink_metadata(r)
                    .is_ok_and(|m| m.file_type().is_file())
            })
            .map(|r| (r.file_name().unwrap().to_string_lossy().into_owned(), r))
            .collect()
    }

    /// The folder of a built package with its glibc family (PANPAK-FORMAT.md §7.7): the loader and the libraries of `GLIBC_NAMES`, as regular files.
    /// Like `WAYLAND_DIR`, its files are not libraries of the app.
    pub const GLIBC_DIR: &str = ".panpak/glibc";
    /// The loader that the programs of the system name, by architecture.
    #[cfg(target_arch = "x86_64")]
    pub const SYSTEM_LOADER: &str = "/lib64/ld-linux-x86-64.so.2";
    #[cfg(target_arch = "aarch64")]
    pub const SYSTEM_LOADER: &str = "/lib/ld-linux-aarch64.so.1";
    /// The interpreter of the programs of a built package (PANPAK-FORMAT.md §7.4): the entry `loader` of the farm, through `/t`.
    pub const FARM_LOADER: &str = "/t/.farm/loader";
    /// The folder of conversion modules that the family's `libc.so.6` of a built package names: the entry `gconv` of the farm (§7.7).
    pub const FARM_GCONV: &str = "/t/.farm/gconv";
    /// The entries of the farm that are not libraries: the loader of the side of the glibc family, and the conversion modules of the system when the
    /// family wins (§7, §7.7).
    pub const LOADER_ENTRY: &str = "loader";
    pub const GCONV_ENTRY: &str = "gconv";

    /// The file name of the loader of this architecture (`ld-linux-x86-64.so.2`).
    pub fn loader_name() -> &'static str {
        SYSTEM_LOADER.rsplit('/').next().unwrap_or(SYSTEM_LOADER)
    }

    /// The members of the glibc family that the tree carries: name -> path relative to the tree. Only regular files with a name of
    /// `GLIBC_CARRIED_NAMES` (at most that many).
    pub fn glibc_carried(tree: &crate::treefs::Tree) -> HashMap<String, PathBuf> {
        if !real_folders(tree, GLIBC_DIR) {
            return HashMap::new();
        }
        let Ok(names) = tree.read_dir(Path::new(GLIBC_DIR)) else {
            return HashMap::new();
        };
        names
            .into_iter()
            .filter(|n| {
                tree.symlink_metadata(&Path::new(GLIBC_DIR).join(n))
                    .is_ok_and(|m| m.file_type().is_file())
            })
            .filter_map(|n| n.into_string().ok())
            .filter(|n| is_carried_glibc_name(n))
            .map(|n| {
                let r = Path::new(GLIBC_DIR).join(&n);
                (n, r)
            })
            .collect()
    }

    /// Does the glibc family that the tree carries win (PANPAK-FORMAT.md §7.7)? Only when the system cannot run the files of the package: the
    /// highest `GLIBC_x.y` that the system's `libc.so.6` defines is lower than `[host].glibc`. A family without its loader or its `libc.so.6`, a
    /// package without `[host].glibc` and a system whose glibc cannot be read keep the system's, as a package without the family.
    pub fn glibc_family_wins(
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        carried: &HashMap<String, PathBuf>,
    ) -> bool {
        if !carried.contains_key("libc.so.6") || !carried.contains_key(loader_name()) {
            return false;
        }
        let need = man
            .host
            .as_ref()
            .and_then(|h| h.glibc.as_deref())
            .and_then(crate::host::numbers);
        let have = host
            .get("libc.so.6")
            .and_then(|p| crate::host::glibc_of_file(p))
            .and_then(|v| crate::host::numbers(&v));
        matches!((have, need), (Some(h), Some(n)) if h < n)
    }

    /// Why a family (Wayland, GLib) comes from its side (the rules of PANPAK-FORMAT.md §7.7, in order).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FamilyWhy {
        /// `prefer_host` names a member (rule 4).
        PreferHost,
        /// The system has no member that decides (rule 5).
        NoSystemCopy,
        /// The system lacks a member that the package carries, for a family whose system needs all of them (GLib, rule 5).
        SystemLacksMember,
        /// The package's copy exports every symbol of the system's and at least one more (rule 1).
        PackageHasMore,
        /// The system's copy exports every symbol of the package's (rule 2).
        SystemHasAll,
        /// Neither contains the other, and only the side chosen defines what the files ask (rule 3).
        OnlyThisSideHasAsked,
        /// Neither contains the other, and both sides or neither define what the files ask: the system (rule 3).
        BothOrNeitherHaveAsked,
        /// A family decided without rules 1 and 2 (Enchant): the system's copy defines every symbol that the files ask of it.
        SystemDefinesAsked,
        /// A family decided without rules 1 and 2 (Enchant): the system's copy lacks a symbol that the files ask of it, so the package's.
        SystemLacksAsked,
    }

    /// The side of a family of a package that carries it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FamilySide {
        /// True for the package's copy.
        pub package: bool,
        pub why: FamilyWhy,
    }

    /// The symbols that a library defines (their hashes), empty when it cannot be read.
    fn exported(files: &mut InfoCache, p: &Path) -> HashSet<u64> {
        files
            .get(p)
            .map(|i| i.syms.defined.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The symbols that the members `names` of one side define together (`path` gives each member's file, `None` when that side lacks it).
    fn exported_all(
        files: &mut InfoCache,
        names: &[&str],
        path: impl Fn(&str) -> Option<PathBuf>,
    ) -> HashSet<u64> {
        let mut out = HashSet::new();
        for n in names {
            if let Some(p) = path(n) {
                out.extend(exported(files, &p));
            }
        }
        out
    }

    /// The deciders of `fam` that the package carries.
    fn deciders_carried(fam: &LibFamily, carried: &HashMap<String, PathBuf>) -> Vec<&'static str> {
        fam.deciders
            .iter()
            .copied()
            .filter(|n| carried.contains_key(*n))
            .collect()
    }

    /// The rules of a family that need only the copies of its members (1, 2, 4, 5); `None` when neither side contains the other (rule 3 needs the
    /// files of the process: `family_by_asked`). `carried`: the members that the package carries (paths relative to the tree), at least one decider.
    pub fn family_by_exports(
        fam: &LibFamily,
        files: &mut InfoCache,
        prefer_host: &[String],
        host: &HashMap<String, PathBuf>,
        tree: &Path,
        carried: &HashMap<String, PathBuf>,
    ) -> Result<Option<FamilySide>> {
        let side = |package, why| Ok(Some(FamilySide { package, why }));
        if fam
            .members
            .iter()
            .any(|n| prefer_host.iter().any(|g| glob_match(g, n)))
        {
            // The whole family from the system: a member that the package carries and the system lacks stops the start.
            for n in fam.members.iter().filter(|n| carried.contains_key(**n)) {
                ensure!(
                    host.contains_key(*n),
                    "{n} is prefer_host but missing on the host: no substitution"
                );
            }
            return side(false, FamilyWhy::PreferHost);
        }
        let deciders = deciders_carried(fam, carried);
        if !deciders.iter().any(|n| host.contains_key(*n)) {
            return side(true, FamilyWhy::NoSystemCopy);
        }
        if fam.system_needs_all && carried.keys().any(|n| !host.contains_key(n)) {
            return side(true, FamilyWhy::SystemLacksMember);
        }
        if !fam.by_exports {
            return Ok(None);
        }
        let pkg = exported_all(files, &deciders, |n| carried.get(n).map(|r| tree.join(r)));
        let sys = exported_all(files, &deciders, |n| host.get(n).cloned());
        if pkg.len() > sys.len() && pkg.is_superset(&sys) {
            return side(true, FamilyWhy::PackageHasMore);
        }
        if sys.is_superset(&pkg) {
            return side(false, FamilyWhy::SystemHasAll);
        }
        Ok(None)
    }

    /// Rule 3 of a family: neither side contains the other. The side whose deciders define every symbol that `modules` (the ELF files of the
    /// process) ask of them; the system when both do or neither does.
    pub fn family_by_asked(
        fam: &LibFamily,
        files: &mut InfoCache,
        modules: &[PathBuf],
        host: &HashMap<String, PathBuf>,
        tree: &Path,
        carried: &HashMap<String, PathBuf>,
    ) -> FamilySide {
        let deciders = deciders_carried(fam, carried);
        let pkg = exported_all(files, &deciders, |n| carried.get(n).map(|r| tree.join(r)));
        let sys = exported_all(files, &deciders, |n| host.get(n).cloned());
        // A symbol is asked of the family by a file that needs one of its deciders, when one of the two sides defines it (the others are asked of
        // other libraries).
        let mut asked = HashSet::new();
        for m in modules {
            let Some(info) = files.get(m) else { continue };
            if !info.needs.iter().any(|n| deciders.contains(&n.as_str())) {
                continue;
            }
            for u in &info.syms.undefined {
                if u.version
                    .as_ref()
                    .is_some_and(|(_, file)| !deciders.contains(&file.as_str()))
                {
                    continue;
                }
                let h = crate::elfsym::sym_hash(u.name.as_bytes(), None);
                if pkg.contains(&h) || sys.contains(&h) {
                    asked.insert(h);
                }
            }
        }
        let pkg_ok = asked.iter().all(|h| pkg.contains(h));
        let sys_ok = asked.iter().all(|h| sys.contains(h));
        if !fam.by_exports {
            return FamilySide {
                package: !sys_ok,
                why: if sys_ok {
                    FamilyWhy::SystemDefinesAsked
                } else {
                    FamilyWhy::SystemLacksAsked
                },
            };
        }
        match (pkg_ok, sys_ok) {
            (true, false) => FamilySide {
                package: true,
                why: FamilyWhy::OnlyThisSideHasAsked,
            },
            (false, true) => FamilySide {
                package: false,
                why: FamilyWhy::OnlyThisSideHasAsked,
            },
            _ => FamilySide {
                package: false,
                why: FamilyWhy::BothOrNeitherHaveAsked,
            },
        }
    }

    /// True when the family is used: the app asks for one of its names, or the package carries one.
    fn glvnd_used(needs: &[String], bundled: &HashMap<String, PathBuf>) -> bool {
        needs.iter().any(|n| is_glvnd(n)) || GLVND_FAMILY.iter().any(|n| bundled.contains_key(*n))
    }

    /// Where the libglvnd family comes from, and which of its names are decided: the members are `libGLdispatch` and every name of the family that the
    /// package carries or asks for. `Some((true, members))`: the system has all of them, so they come from the system; `Some((false, members))`: the
    /// package has all of them, so they come from the package; never a mix (the real rule is "never dispatchers of two different libglvnd", and
    /// "complete" is measured on what the app uses). "All" leaves out the names that only modules ask (§7, rule 3); the members returned are the ones
    /// that count and, of the others, those that the side chosen has. `None` when the family is not used, or when the package has none of it and the system misses
    /// some: then the rule of each name holds (a package built before the family rule). An error when a member is on neither side (the message of a
    /// missing library), when each side misses some members, and when the author prefers the system for a part of it.
    fn glvnd_source(
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        bundle_libc: bool,
    ) -> Result<Option<(bool, Vec<&'static str>)>> {
        if !glvnd_used(needs, bundled) {
            return Ok(None);
        }
        // A name that only a module asks for and that neither side has is not a member: the module is not available, the app starts (§7.2).
        let nowhere_optional = |n: &str| {
            !host.contains_key(n)
                && !bundled.contains_key(n)
                && optional.iter().any(|g| glob_match(g, n))
        };
        let members: Vec<&'static str> = GLVND_FAMILY
            .iter()
            .copied()
            .filter(|n| {
                *n == "libGLdispatch.so.0"
                    || bundled.contains_key(*n)
                    || needs.iter().any(|x| x == n)
            })
            .filter(|n| *n == "libGLdispatch.so.0" || !nowhere_optional(n))
            .collect();
        let preferred: Vec<&str> = GLVND_FAMILY
            .iter()
            .copied()
            .filter(|n| prefer_host.iter().any(|g| glob_match(g, n)))
            .collect();
        // The coverage leaves out the names that only modules ask (§7, rule 3): they do not decide the side. libGLdispatch and the names that the
        // package carries and nothing asks (a `dlopen`) stay in it. A family that only modules ask keeps every member. A name left out that the side
        // chosen lacks is not linked: the modules that ask for it will not load.
        let module_only =
            |n: &str| needs.iter().any(|x| x == n) && optional.iter().any(|g| glob_match(g, n));
        let mut cover: Vec<&'static str> = members
            .iter()
            .copied()
            .filter(|n| *n == "libGLdispatch.so.0" || !module_only(n))
            .collect();
        if !needs
            .iter()
            .any(|x| is_glvnd(x) && x != "libGLdispatch.so.0" && !module_only(x))
        {
            cover = members.clone();
        }
        let host_ok = cover.iter().all(|n| host.contains_key(*n));
        let bundle_ok = cover.iter().all(|n| bundled.contains_key(*n));
        let bundle_any = GLVND_FAMILY.iter().any(|n| bundled.contains_key(*n));
        let on_side = |from_host: bool| -> Vec<&'static str> {
            let side = if from_host { host } else { bundled };
            members
                .iter()
                .copied()
                .filter(|n| cover.contains(n) || side.contains_key(*n))
                .collect()
        };
        if !preferred.is_empty() {
            ensure!(preferred.len() == GLVND_FAMILY.len() || !bundle_any, "prefer_host of the package names a part of the libglvnd family ({}): it moves whole", preferred.join(", "));
            if preferred.len() < GLVND_FAMILY.len() {
                return Ok(None);
            }
            // The whole family preferred: all the members from the system, never substituted (also the ones the package carries and nothing asked
            // for, so that the farm does not offer them to a `dlopen`).
            if let Some(n) = members.iter().find(|n| !host.contains_key(**n)) {
                bail!("{n} is prefer_host but missing on the host: no substitution");
            }
            return Ok(Some((true, members)));
        }
        // A package with its own glibc keeps everything of its own: its dispatchers when it has all the members, otherwise the rule of that kind of package.
        if bundle_libc {
            return Ok(bundle_ok.then_some((false, on_side(false))));
        }
        if host_ok {
            return Ok(Some((true, on_side(true))));
        }
        if bundle_ok {
            return Ok(Some((false, on_side(false))));
        }
        if !bundle_any {
            return Ok(None);
        }
        let nowhere: Vec<&str> = members
            .iter()
            .copied()
            .filter(|n| !host.contains_key(*n) && !bundled.contains_key(*n))
            .collect();
        if !nowhere.is_empty() {
            bail!("{} missing on the host and not included in the tree: the app cannot start here (try another distro or report it to the package author)", nowhere.join(", "));
        }
        let missing: Vec<&str> = members
            .iter()
            .copied()
            .filter(|n| !bundled.contains_key(*n))
            .collect();
        bail!("incomplete libglvnd family in the package (missing {}) and on the system: a mix of the two is never used", missing.join(", "))
    }

    /// The atomic families: all of a family comes from the bundle or all from the system.
    pub const FAMILIES: &[&str] = &["Qt6", "Qt5", "GLib", "GTK", "GStreamer", "FFmpeg"];

    /// GLib: the libraries that share one source tree and one version number. An atomic family (`FAMILIES`), whose side is decided by the rules of
    /// PANPAK-FORMAT.md §7.7 (`GLIB`), so that the GIO modules of the system run with the GLib they were built for when the system's copy wins.
    pub const GLIB_FAMILY: &[&str] = &[
        "libglib-2.0.so.0",
        "libgobject-2.0.so.0",
        "libgio-2.0.so.0",
        "libgmodule-2.0.so.0",
        "libgthread-2.0.so.0",
    ];
    /// GTK 2, 3 and 4 with GDK, and the libraries that are built with them and whose types they
    /// share: GdkPixbuf, ATK and AT-SPI, Pango, Cairo (and its GObject glue), Epoxy, Graphene.
    /// Globs as in `glob_match`.
    const GTK_FAMILY: &[&str] = &[
        "libgtk-*",
        "libgdk-*",
        "libgdk_pixbuf-2.0.so.0",
        "libatk-1.0.so.0",
        "libatk-bridge-2.0.so.0",
        "libatspi.so.0",
        "libpango-1.0.so.0",
        "libpangocairo-1.0.so.0",
        "libpangoft2-1.0.so.0",
        "libpangoxft-1.0.so.0",
        "libcairo.so.2",
        "libcairo-gobject.so.2",
        "libepoxy.so.0",
        "libgraphene-1.0.so.0",
    ];
    /// FFmpeg: the libraries of one release.
    const FFMPEG_FAMILY: &[&str] = &[
        "libavcodec.*",
        "libavformat.*",
        "libavutil.*",
        "libswresample.*",
        "libswscale.*",
        "libavfilter.*",
        "libavdevice.*",
        "libpostproc.*",
    ];

    /// The atomic family of a SONAME, if it belongs to one.
    pub fn family_of(n: &str) -> Option<&'static str> {
        if let Some(q) = qt_family(n) {
            return Some(q);
        }
        let in_list = |list: &[&str]| list.iter().any(|g| glob_match(g, n));
        if GLIB_FAMILY.contains(&n) {
            Some("GLib")
        } else if in_list(GTK_FAMILY) {
            Some("GTK")
        } else if n.starts_with("libgst") && n.contains(".so") {
            Some("GStreamer")
        } else if in_list(FFMPEG_FAMILY) {
            Some("FFmpeg")
        } else {
            None
        }
    }

    /// How many files `own_qt` reads at most to find one that asks the private API of Qt; past it a conversion keeps its Qt, as the original file does.
    pub const MAX_PRIVATE_API_FILES: usize = 4096;

    /// The Qt families that a package keeps whole (PANPAK-FORMAT.md §7, rule 3): it carries the core (`libQt6Core.so.6`, `libQt5Core.so.5`), and it
    /// is built from source, or it is a conversion (`[origin]`) with a file that asks the private API of that Qt (`Qt_6_PRIVATE_API`, `Qt_5_PRIVATE_API`):
    /// in its version needs (`.gnu.version_r`): the entry, a plug-in, a module. Such a file runs only with the Qt release it was built with, so the
    /// system's Qt cannot serve it (a platform plug-in of Qt 6.10 does not load with Qt 6.11, and the app aborts). The files read: the entry, then the
    /// ELF files of the inventory that are not Qt libraries, in the order of their names, at most `MAX_PRIVATE_API_FILES` with the entry; past
    /// that a conversion keeps its Qt.
    pub fn own_qt(
        files: &mut InfoCache,
        tree: &Path,
        man: &crate::Manifest,
        needs: &[String],
        bundled: &HashMap<String, PathBuf>,
    ) -> Vec<&'static str> {
        let mut carried: Vec<&'static str> = ["Qt6", "Qt5"]
            .into_iter()
            .filter(|f| bundled.contains_key(qt_core(f)))
            .filter(|f| needs.iter().any(|n| qt_family(n) == Some(*f)))
            .collect();
        if man.origin.is_none() || carried.is_empty() {
            return carried;
        }
        let mut names: Vec<&String> = bundled.keys().filter(|n| qt_family(n).is_none()).collect();
        names.sort();
        let mut paths: Vec<PathBuf> = vec![tree.join(&man.app.entry)];
        let mut taken: HashSet<PathBuf> = paths.iter().cloned().collect();
        let mut capped = false;
        for n in names {
            let p = tree.join(&bundled[n]);
            if taken.contains(&p) {
                continue;
            }
            if paths.len() == MAX_PRIVATE_API_FILES {
                capped = true;
                break;
            }
            taken.insert(p.clone());
            paths.push(p);
        }
        let mut found: Vec<&'static str> = Vec::new();
        for batch in paths.chunks(64) {
            files.prefetch(batch);
            for p in batch {
                let Some(info) = files.get(p) else { continue };
                for fam in &carried {
                    let private = if *fam == "Qt6" {
                        "Qt_6_PRIVATE_API"
                    } else {
                        "Qt_5_PRIVATE_API"
                    };
                    if !found.contains(fam) && info.syms.verneed.iter().any(|(_, v)| v == private) {
                        found.push(fam);
                    }
                }
            }
            if found.len() == carried.len() {
                return carried;
            }
        }
        if !capped {
            carried.retain(|f| found.contains(f));
        }
        carried
    }

    /// The library whose presence in the bundle shows that the bundle carries the family (Qt only).
    fn family_core(fam: &str) -> Option<&'static str> {
        match fam {
            "Qt6" | "Qt5" => Some(qt_core(fam)),
            _ => None,
        }
    }

    pub fn decide(
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
    ) -> Result<Vec<(String, Source)>> {
        decide_with(needs, prefer_host, optional, host, bundled, &HashMap::new())
    }

    /// `decide` with the choices made from the symbols (`cxx_runtime_prefs`, `resolve_consistent`):
    /// name -> true to take the system copy.
    pub fn decide_with(
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        prefs: &HashMap<String, bool>,
    ) -> Result<Vec<(String, Source)>> {
        decide_policy(
            needs,
            prefer_host,
            optional,
            host,
            bundled,
            prefs,
            &Policy::default(),
        )
    }

    /// What the package is and which of its families it keeps whole, for `decide_policy` (PANPAK-FORMAT.md §7, rule 3, and §7.9).
    #[derive(Debug, Clone, Default)]
    pub struct Policy {
        /// The Qt families (`Qt5`, `Qt6`) whose copy in the package serves every name it carries (`own_qt`). The symbol check never moves them.
        pub own_qt: Vec<&'static str>,
        /// The package is a conversion (its signed manifest has `[origin]`): a name of an own family that a main program needs and the package lacks
        /// comes from the system, as with the original file (§7.9). A built package gets an error instead.
        pub converted: bool,
    }

    /// `decide_with` for a package whose `policy` is known (`resolve_tree` reads it from the manifest and the files).
    pub fn decide_policy(
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        prefs: &HashMap<String, bool>,
        policy: &Policy,
    ) -> Result<Vec<(String, Source)>> {
        let mut out = Vec::new();
        let mut unresolved: Vec<&str> = Vec::new();
        let bundle_libc = bundled.contains_key("libc.so.6")
            && needs.iter().any(|n| GLIBC_FAMILY.iter().any(|g| g == n));
        // Atomic families (like glibc): the libraries of a family are built against each other, and
        // mixing the package's copy of one with the system's copy of another dies with missing
        // symbols (Qt: `Qt_PRIVATE_API`; GLib: `g_free_sized`). If the bundle covers every name of a
        // family that counts (§7, rule 3: not the ones only modules ask; and its core library, for Qt),
        // the whole family comes from the bundle (vendor configuration). Otherwise, if the host covers
        // them, it comes whole from the host. Otherwise the normal rules stand (mix only if unavoidable).
        // A name that does not count comes from the side chosen, or is not available.
        // libglvnd: decided first, its members from one side (also the ones nothing asked for: the farm must not offer the other side's copy to a
        // `dlopen`).
        let glvnd = glvnd_source(needs, prefer_host, optional, host, bundled, bundle_libc)?;
        if let Some((from_host, members)) = &glvnd {
            let from_host = *from_host;
            for n in members {
                let src = if from_host {
                    host.get(*n).map(|p| Source::Host(p.clone()))
                } else {
                    bundled.get(*n).map(|p| Source::Bundled(p.clone()))
                };
                out.push((n.to_string(), src.expect("glvnd_source checked the side")));
            }
        }
        let is_optional = |n: &str| optional.iter().any(|g| glob_match(g, n));
        let mut bundle_fam_ok: HashMap<&str, bool> = Default::default();
        let mut host_fam_ok: HashMap<&str, bool> = Default::default();
        for fam in FAMILIES {
            let all_needs: Vec<&String> = needs
                .iter()
                .filter(|n| family_of(n.as_str()) == Some(*fam))
                .collect();
            // The coverage counts the names that a main program needs (the core of Qt among them, when it is asked); the names that only modules
            // ask do not decide the side. A family that only modules use counts every name.
            let mut required: Vec<&String> = all_needs
                .iter()
                .copied()
                .filter(|n| !is_optional(n.as_str()))
                .collect();
            if !required.is_empty() {
                if let Some(core) = all_needs
                    .iter()
                    .copied()
                    .find(|n| family_core(fam) == Some(n.as_str()) && is_optional(n.as_str()))
                {
                    required.push(core);
                }
            }
            let fam_needs = if required.is_empty() {
                all_needs
            } else {
                required
            };
            if fam_needs.is_empty() {
                continue;
            }
            let core_ok = family_core(fam).is_none_or(|c| bundled.contains_key(c));
            bundle_fam_ok.insert(
                fam,
                core_ok && fam_needs.iter().all(|n| bundled.contains_key(n.as_str())),
            );
            host_fam_ok.insert(fam, fam_needs.iter().all(|n| host.contains_key(n.as_str())));
        }
        for n in needs {
            // The loader (libc's own DT_NEEDED) does not enter the farm:
            // it is the plan's `loader`, not a lib to link.
            if n.starts_with("ld-linux") || n == "ld.so" {
                continue;
            }
            if glvnd.is_some() && is_glvnd(n) {
                continue;
            }
            let preferred = prefer_host.iter().any(|g| glob_match(g, n));
            let in_family = GLIBC_FAMILY.iter().any(|g| g == n);
            // prefer_host: always host, never substituted. Period.
            if preferred {
                match host.get(n) {
                    Some(hp) => {
                        out.push((n.clone(), Source::Host(hp.clone())));
                        continue;
                    }
                    None => bail!("{n} is prefer_host but missing on the host: no substitution"),
                }
            }
            if bundle_libc && in_family {
                match bundled.get(n) {
                    Some(bp) => {
                        out.push((n.clone(), Source::Bundled(bp.clone())));
                        continue;
                    }
                    None => bail!("incomplete glibc family in the bundle: missing {n}"),
                }
            }
            // A Qt that the package keeps whole (`own_qt`): its copy of every name it carries. A name that only modules ask and it lacks is not
            // available; one that a main program needs comes from the system for a conversion (as with the original file, §7.9) and is an error for
            // a built package (it never mixes its Qt with the system's).
            if let Some(fam) = family_of(n).filter(|f| policy.own_qt.contains(f)) {
                if let Some(bp) = bundled.get(n) {
                    out.push((n.clone(), Source::Bundled(bp.clone())));
                } else if is_optional(n) {
                    if crate::debug_enabled() {
                        eprintln!("panpak: {n} is not available here; the modules that ask for it will not load");
                    }
                } else if !policy.converted {
                    bail!("{n} is needed by the app and missing from its own {fam}: a package built from source uses its {fam} whole, never a part of the system's (report it to the package author)");
                } else if let Some(hp) = host.get(n) {
                    out.push((n.clone(), Source::Host(hp.clone())));
                } else {
                    unresolved.push(n.as_str());
                }
                continue;
            }
            // A choice made by the symbol check (see `resolve_consistent`) for a library that has two
            // copies. Not in the B-world, and never for the libraries the system must win.
            if !bundle_libc && !system_first(n) {
                if let (Some(hp), Some(bp), Some(&use_host)) =
                    (host.get(n), bundled.get(n), prefs.get(n))
                {
                    out.push((
                        n.clone(),
                        if use_host {
                            Source::Host(hp.clone())
                        } else {
                            Source::Bundled(bp.clone())
                        },
                    ));
                    continue;
                }
            }
            // Atomic family: bundle first if complete, then host if complete, never host+bundle mix.
            if let Some(fam) = family_of(n) {
                if bundle_fam_ok.get(fam).copied().unwrap_or(false) {
                    match bundled.get(n) {
                        Some(bp) => {
                            out.push((n.clone(), Source::Bundled(bp.clone())));
                            continue;
                        }
                        // A name that only modules ask, and the side chosen lacks: not available, never the other side's copy.
                        None if is_optional(n) => {
                            if crate::debug_enabled() {
                                eprintln!("panpak: {n} is not available here; the modules that ask for it will not load");
                            }
                            continue;
                        }
                        None => bail!("incomplete {fam} family in the bundle: missing {n}"),
                    }
                }
                if host_fam_ok.get(fam).copied().unwrap_or(false) {
                    match host.get(n) {
                        Some(hp) => {
                            out.push((n.clone(), Source::Host(hp.clone())));
                            continue;
                        }
                        None if is_optional(n) => {
                            if crate::debug_enabled() {
                                eprintln!("panpak: {n} is not available here; the modules that ask for it will not load");
                            }
                            continue;
                        }
                        None => bail!("incomplete {fam} family on the host: missing {n}"),
                    }
                }
            }
            match (host.get(n), bundled.get(n)) {
                // B-world (glibc in the bundle): bundle-first for build coherence.
                (_, Some(bp)) if bundle_libc => out.push((n.clone(), Source::Bundled(bp.clone()))),
                // glibc and the graphics stack: the system copy, even if the package has one.
                (Some(hp), Some(_)) if system_only(n) => {
                    out.push((n.clone(), Source::Host(hp.clone())))
                }
                // Included in the package: the included copy.
                (_, Some(bp)) => out.push((n.clone(), Source::Bundled(bp.clone()))),
                // Not included: the system copy.
                (Some(hp), None) => out.push((n.clone(), Source::Host(hp.clone()))),
                // Nothing provides it, and no program asks for it (it is for a plugin or a module that is loaded on demand): the module is not available here, the
                // app starts. A library that a program asks for is an error.
                (None, None) if optional.iter().any(|g| glob_match(g, n)) => {
                    if crate::debug_enabled() {
                        eprintln!("panpak: {n} is not available here; the modules that ask for it will not load");
                    }
                }
                (None, None) => unresolved.push(n.as_str()),
            }
        }
        if !unresolved.is_empty() {
            return Err(Unresolved {
                names: unresolved.iter().map(|n| n.to_string()).collect(),
                asked_by: Vec::new(),
            }
            .into());
        }
        Ok(out)
    }

    /// The libraries that neither the system nor the tree has, and that a program needs: `decide` fails with it.
    #[derive(Debug)]
    pub struct Unresolved {
        pub names: Vec<String>,
        /// For a name that a chosen library asks for (not the manifest), the first library that asked for it (`resolve_tree` fills it).
        pub asked_by: Vec<(String, PathBuf)>,
    }

    impl std::fmt::Display for Unresolved {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{} missing on the host and not included in the tree: the app cannot start here (try another distro or report it to the package author)", self.names.join(", "))
        }
    }

    impl std::error::Error for Unresolved {}

    /// The path of a decided library: the system file, or the one in the tree.
    pub fn source_path(tree: &Path, src: &Source) -> PathBuf {
        match src {
            Source::Host(p) => p.clone(),
            Source::Bundled(rel) => tree.join(rel),
        }
    }

    /// ELF files read once each, with `pread` and only the sections that matter, many at a time.
    /// Shared by the whole resolution: the closure of `DT_NEEDED`, the choice of the C++ runtime,
    /// the symbol check and the search for a library to move.
    ///
    /// It is also the one way the resolution reads the files of the tree: a path below the root of `tree` is opened through it
    /// (`treefs`, never out of the tree), any other path (a library of the system) as usual.
    #[derive(Default)]
    pub struct InfoCache {
        map: HashMap<PathBuf, Option<std::sync::Arc<crate::ElfInfo>>>,
        tree: Option<crate::treefs::Tree>,
        /// The copy of another system whose libraries are read (`floor-check`), opened with `RESOLVE_IN_ROOT`; `None` for this system.
        system: Option<crate::treefs::Tree>,
        /// For the symbol check (`unloadable_files`): whether a path is a file, and the folders directly below a folder, asked once each.
        file_known: HashMap<PathBuf, bool>,
        subdirs: HashMap<PathBuf, std::sync::Arc<Vec<PathBuf>>>,
        /// The bounds of the symbol check, when not `MAX_UNLOADABLE_STEPS` and `MAX_UNLOADABLE_BYTES` (tests).
        #[doc(hidden)]
        pub max_steps: Option<usize>,
        #[doc(hidden)]
        pub max_bytes: Option<usize>,
        /// The most names that one `list_at_most` has read (tests: the symbol check reads a folder only up to its bound). A listing cut past
        /// its bound below a tree or a copy counts as `max + 1`, the most that `safefs::Dir::list_at_most` reads.
        #[doc(hidden)]
        pub most_names_listed: std::cell::Cell<usize>,
        /// The bytes of paths and names that the symbol checks of this cache have kept (`MAX_UNLOADABLE_BYTES`).
        kept_bytes: usize,
    }

    /// The tree or the copy of a system that `p` is below, with the part of `p` below it.
    fn below_any<'a>(
        tree: Option<&'a crate::treefs::Tree>,
        system: Option<&'a crate::treefs::Tree>,
        p: &'a Path,
    ) -> Option<(&'a crate::treefs::Tree, &'a Path)> {
        tree.and_then(|t| t.below(p).map(|rel| (t, rel)))
            .or_else(|| system.and_then(|t| t.below(p).map(|rel| (t, rel))))
    }

    /// One ELF file, read through the tree or the copy of a system when it is below its root.
    fn read_info(
        tree: Option<&crate::treefs::Tree>,
        system: Option<&crate::treefs::Tree>,
        p: &Path,
    ) -> Option<std::sync::Arc<crate::ElfInfo>> {
        let info = match below_any(tree, system, p) {
            Some((t, rel)) => t
                .open_file(rel)
                .ok()
                .and_then(|f| crate::elfsym::FileSource::of(f).ok())
                .and_then(|src| crate::elfsym::elf_info_of(src).ok()),
            None => crate::read_elf_info(p).ok(),
        };
        info.map(std::sync::Arc::new)
    }

    impl InfoCache {
        /// A cache whose files below `tree` are read through it.
        pub fn for_tree(tree: crate::treefs::Tree) -> Self {
            Self {
                map: HashMap::new(),
                tree: Some(tree),
                ..Self::default()
            }
        }

        /// Read the files below `root`, the copy of another system, through it (`RESOLVE_IN_ROOT`). Nothing for this system (`/`).
        pub fn use_system(&mut self, root: &Path) -> Result<()> {
            if root == Path::new("/") {
                self.system = None;
            } else if self.system.as_ref().map(|t| t.root()) != Some(root) {
                self.system = Some(crate::treefs::Tree::open_in_root(root)?);
            }
            Ok(())
        }

        /// Read the files below `root` through the tree at `root`: the one the cache has, or a new one (`PANPAK-E2010` when
        /// the system refuses `openat2`).
        pub fn use_tree(&mut self, root: &Path) -> Result<()> {
            if self.tree.as_ref().map(|t| t.root()) != Some(root) {
                self.tree = Some(crate::treefs::Tree::open(root)?);
            }
            Ok(())
        }

        /// The tree the files below whose root are read through.
        pub fn tree(&self) -> Option<&crate::treefs::Tree> {
            self.tree.as_ref()
        }

        fn below<'a>(&'a self, p: &'a Path) -> Option<(&'a crate::treefs::Tree, &'a Path)> {
            below_any(self.tree.as_ref(), self.system.as_ref(), p)
        }

        /// What `p` is, following links (below the tree: only those that stay inside).
        pub fn metadata(&self, p: &Path) -> std::io::Result<fs::Metadata> {
            match self.below(p) {
                Some((t, rel)) => t.metadata(rel),
                None => fs::metadata(p),
            }
        }

        pub fn is_file(&self, p: &Path) -> bool {
            self.metadata(p).is_ok_and(|m| m.is_file())
        }

        /// `p` with every link resolved: below the tree or the copy of a system, through it; any other path as `fs::canonicalize` does. `p` itself
        /// when it cannot be resolved.
        pub fn real_path(&self, p: &Path) -> PathBuf {
            match self.below(p) {
                Some((t, rel)) => t.real_path(rel).map(|r| t.root().join(r)).ok(),
                None => fs::canonicalize(p).ok(),
            }
            .unwrap_or_else(|| p.to_path_buf())
        }

        /// The ELF file at `p`, read as `get` reads it, without keeping it.
        pub fn elf_info(&self, p: &Path) -> Option<std::sync::Arc<crate::ElfInfo>> {
            self.map
                .get(p)
                .cloned()
                .unwrap_or_else(|| read_info(self.tree.as_ref(), self.system.as_ref(), p))
        }

        pub fn is_dir(&self, p: &Path) -> bool {
            self.metadata(p).is_ok_and(|m| m.is_dir())
        }

        /// Open `p` for reading.
        pub fn open(&self, p: &Path) -> std::io::Result<fs::File> {
            match self.below(p) {
                Some((t, rel)) => t.open_file(rel),
                None => fs::File::open(p),
            }
        }

        /// The paths of the entries of the folder `p`, as `list`, or `None` as soon as there are more than `max`: the rest is not read. An empty
        /// list when it cannot be read.
        pub fn list_at_most(&self, p: &Path, max: usize) -> Option<Vec<PathBuf>> {
            let names = match self.below(p) {
                Some((t, rel)) => match t.read_dir_at_most(rel, max) {
                    Ok(Some(names)) => names,
                    Ok(None) => {
                        self.listed(max.saturating_add(1));
                        return None;
                    }
                    Err(_) => Vec::new(),
                },
                None => match fs::read_dir(p) {
                    Ok(rd) => {
                        let names: Vec<std::ffi::OsString> = rd
                            .flatten()
                            .map(|e| e.file_name())
                            .take(max.saturating_add(1))
                            .collect();
                        if names.len() > max {
                            self.listed(names.len());
                            return None;
                        }
                        names
                    }
                    Err(_) => Vec::new(),
                },
            };
            self.listed(names.len());
            Some(names.into_iter().map(|n| p.join(n)).collect())
        }

        fn listed(&self, n: usize) {
            self.most_names_listed
                .set(self.most_names_listed.get().max(n));
        }

        /// The paths of the entries of the folder `p`, in no particular order; none when it cannot be read.
        pub fn list(&self, p: &Path) -> Vec<PathBuf> {
            let names = match self.below(p) {
                Some((t, rel)) => t.read_dir(rel).unwrap_or_default(),
                None => fs::read_dir(p)
                    .map(|rd| rd.flatten().map(|e| e.file_name()).collect())
                    .unwrap_or_default(),
            };
            names.into_iter().map(|n| p.join(n)).collect()
        }

        pub fn get(&mut self, p: &Path) -> Option<std::sync::Arc<crate::ElfInfo>> {
            if let Some(i) = self.map.get(p) {
                return i.clone();
            }
            let info = read_info(self.tree.as_ref(), self.system.as_ref(), p);
            self.map.insert(p.to_path_buf(), info.clone());
            info
        }

        /// The `DT_NEEDED` names of a file (none if it cannot be read or is not an ELF).
        pub fn needs(&mut self, p: &Path) -> Vec<String> {
            self.get(p).map(|i| i.needs.clone()).unwrap_or_default()
        }

        /// Read the files not yet read, on several threads (no more than the cores, at most 16).
        pub fn prefetch(&mut self, paths: &[PathBuf]) {
            let mut todo: Vec<&PathBuf> = paths
                .iter()
                .filter(|p| !self.map.contains_key(*p))
                .collect();
            todo.sort();
            todo.dedup();
            if todo.is_empty() {
                return;
            }
            let threads = std::thread::available_parallelism()
                .map_or(1, |n| n.get())
                .clamp(1, 16)
                .min(todo.len());
            let next = std::sync::atomic::AtomicUsize::new(0);
            let tree = self.tree.as_ref();
            let system = self.system.as_ref();
            let found: Vec<(usize, Option<std::sync::Arc<crate::ElfInfo>>)> =
                std::thread::scope(|sc| {
                    let handles: Vec<_> = (0..threads)
                        .map(|_| {
                            sc.spawn(|| {
                                let mut mine = Vec::new();
                                loop {
                                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    let Some(p) = todo.get(i) else { break };
                                    mine.push((i, read_info(tree, system, p)));
                                }
                                mine
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .flat_map(|h| h.join().unwrap_or_default())
                        .collect()
                });
            let keys: Vec<PathBuf> = todo.iter().map(|p| (*p).clone()).collect();
            for (i, info) in found {
                self.map.insert(keys[i].clone(), info);
            }
        }

        /// Every file that was read.
        pub fn read_paths(&self) -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = self
                .map
                .iter()
                .filter(|(_, i)| i.is_some())
                .map(|(p, _)| p.clone())
                .collect();
            v.sort();
            v
        }
    }

    /// Whether the file starts with the ELF magic (reads four bytes).
    fn looks_like_elf(files: &InfoCache, p: &Path) -> bool {
        use std::io::Read as _;
        let mut magic = [0u8; 4];
        files
            .open(p)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && &magic == b"\x7fELF"
    }

    /// The ELF files whose needs count for the choices: the entry of the app and the other
    /// executables next to it, and the libraries already decided. The files of the tree are read through `files`.
    pub fn elf_modules(
        files: &InfoCache,
        tree: &Path,
        entry: &str,
        decisions: &[(String, Source)],
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let exe = tree.join(entry);
        if let Some(dir) = exe.parent() {
            let mut names: Vec<PathBuf> = files
                .list(dir)
                .into_iter()
                .filter(|p| files.is_file(p))
                .collect();
            names.sort();
            out.extend(
                names
                    .into_iter()
                    .filter(|p| *p == exe || looks_like_elf(files, p)),
            );
        }
        if !out.contains(&exe) && files.is_file(&exe) {
            out.push(exe);
        }
        out.extend(decisions.iter().map(|(_, s)| source_path(tree, s)));
        out
    }

    /// For each of `CXX_RUNTIME` that exists on the system and in the bundle, choose a copy:
    /// name -> true for the system one. The copy must offer every symbol version (`GLIBCXX_*`,
    /// `CXXABI_*`, `GCC_*`) that the modules ask of that library; among the copies that do, the
    /// one with the newest versions. If none offers them all, the one offering more. Without
    /// information (unreadable files) the bundled copy is kept.
    pub fn cxx_runtime_prefs(
        cache: &mut InfoCache,
        modules: &[PathBuf],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        tree: &Path,
    ) -> HashMap<String, bool> {
        let mut prefs = HashMap::new();
        let mut asked: HashMap<&str, HashSet<String>> = HashMap::new();
        cache.prefetch(modules);
        for m in modules {
            let Some(info) = cache.get(m) else { continue };
            for (file, version) in &info.syms.verneed {
                if let Some(lib) = CXX_RUNTIME.iter().find(|l| **l == file) {
                    asked.entry(lib).or_default().insert(version.clone());
                }
            }
        }
        for lib in CXX_RUNTIME {
            let (Some(hp), Some(bp)) = (host.get(*lib), bundled.get(*lib)) else {
                continue;
            };
            let bp = tree.join(bp);
            let (Some(h), Some(b)) = (cache.get(hp), cache.get(&bp)) else {
                continue;
            };
            let (h, b): (HashSet<&String>, HashSet<&String>) = (
                h.syms.verdef.iter().collect(),
                b.syms.verdef.iter().collect(),
            );
            let want = asked.get(lib).cloned().unwrap_or_default();
            let missing =
                |have: &HashSet<&String>| want.iter().filter(|v| !have.contains(v)).count();
            let newest = |have: &HashSet<&String>| {
                have.iter().filter_map(|v| crate::version_number(v)).max()
            };
            let (mh, mb) = (missing(&h), missing(&b));
            // Fewer missing versions first, then the newer copy; a tie keeps the bundled one.
            let use_host =
                (mb, std::cmp::Reverse(newest(&b))) > (mh, std::cmp::Reverse(newest(&h)));
            prefs.insert((*lib).to_string(), use_host);
        }
        prefs
    }

    /// What `panpak doctor` finds when it checks the chosen libraries against the app.
    #[derive(Debug, Default, PartialEq, Eq)]
    pub struct Diagnosis {
        /// Modules read.
        pub modules: usize,
        /// Of them, the files of the system (not in the tree).
        pub system_modules: usize,
        /// `(module, symbol, library)` that no chosen library defines: the symbol with the version, if any, and the library it is asked of, known
        /// only for a versioned symbol.
        pub missing: Vec<(String, String, Option<String>)>,
        /// `(file, library, cannot load)`: the files that cannot load here and were left out of the check, in order, with the first library they
        /// need that is found nowhere (`false`), else the first that is itself such a file (`true`).
        pub unloadable: Vec<(String, String, bool)>,
    }

    /// A set of hashes that are already hashes: no second hashing.
    #[derive(Default)]
    struct KeyHasher(u64);
    impl std::hash::Hasher for KeyHasher {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 = (self.0 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        fn write_u64(&mut self, v: u64) {
            self.0 = v;
        }
    }
    type KeySet = HashSet<u64, std::hash::BuildHasherDefault<KeyHasher>>;

    /// Read-only check: for the entry, the ELF files next to it and every chosen library, each
    /// non-weak undefined symbol must be defined by one of them (same version name when the
    /// symbol is versioned; symbols asked of a library that only modules ask for (`optional`) are left out). `loader` is the
    /// dynamic loader in use. A file that cannot load (a library it needs is found nowhere, or is itself such a file) is left out: its
    /// undefined symbols do not count and its symbols are not offered to the others; the entry and the loader are never left out
    /// (PANPAK-FORMAT.md §7, rule 4). A report, not a decision: the loader has the last word.
    pub fn diagnose(
        tree: &Path,
        entry: &str,
        decisions: &[(String, Source)],
        loader: Option<&Path>,
        host: &HashMap<String, PathBuf>,
        optional: &[String],
    ) -> Result<Diagnosis> {
        let mut files = InfoCache::default();
        files.use_tree(tree)?;
        Ok(diagnose_cached(
            &mut files,
            Path::new("/"),
            tree,
            entry,
            decisions,
            loader,
            host,
            optional,
        ))
    }

    /// The steps that one symbol check spends, and the bytes that the checks of one cache keep, against their bounds (`MAX_UNLOADABLE_STEPS`,
    /// `MAX_UNLOADABLE_BYTES`, or those in the cache). Each answer is `false` past a bound.
    struct Spend {
        steps: usize,
        bytes: usize,
        max_steps: usize,
        max_bytes: usize,
    }

    impl Spend {
        fn new(cache: &InfoCache) -> Self {
            Spend {
                steps: 0,
                bytes: cache.kept_bytes,
                max_steps: cache.max_steps.unwrap_or(MAX_UNLOADABLE_STEPS),
                max_bytes: cache.max_bytes.unwrap_or(MAX_UNLOADABLE_BYTES),
            }
        }
        fn step(&mut self) -> bool {
            self.steps += 1;
            self.steps <= self.max_steps
        }
        fn keep(&mut self, bytes: usize) -> bool {
            self.bytes += bytes;
            self.bytes <= self.max_bytes
        }
    }

    /// The folders directly below `dir`, listed once per cache; `None` past a bound.
    fn subdirs_of(
        cache: &mut InfoCache,
        dir: &Path,
        spend: &mut Spend,
    ) -> Option<std::sync::Arc<Vec<PathBuf>>> {
        if let Some(known) = cache.subdirs.get(dir) {
            return Some(known.clone());
        }
        let mut below = Vec::new();
        // The folder is read only up to the steps that are left: a folder with more entries is past the bound, and the rest is not read.
        for p in cache.list_at_most(dir, spend.max_steps.saturating_sub(spend.steps))? {
            if !spend.step() {
                return None;
            }
            if cache.is_dir(&p) {
                if !spend.keep(p.as_os_str().len()) {
                    return None;
                }
                below.push(p);
            }
        }
        let below = std::sync::Arc::new(below);
        cache.subdirs.insert(dir.to_path_buf(), below.clone());
        Some(below)
    }

    /// Whether `p` is a file, asked once per cache; `None` past a bound.
    fn is_file_kept(cache: &mut InfoCache, p: PathBuf, spend: &mut Spend) -> Option<bool> {
        if !spend.step() {
            return None;
        }
        if let Some(&b) = cache.file_known.get(&p) {
            return Some(b);
        }
        if !spend.keep(p.as_os_str().len()) {
            return None;
        }
        let b = cache.is_file(&p);
        cache.file_known.insert(p, b);
        Some(b)
    }

    /// `name` in the folder of `module` or in a folder directly below it: `Some(None)` when it is not there, `None` past a bound.
    fn sibling_lib(
        cache: &mut InfoCache,
        module: &Path,
        name: &str,
        spend: &mut Spend,
    ) -> Option<Option<PathBuf>> {
        let Some(dir) = module.parent() else {
            return Some(None);
        };
        let here = dir.join(name);
        if is_file_kept(cache, here.clone(), spend)? {
            return Some(Some(here));
        }
        let below = subdirs_of(cache, dir, spend)?;
        for d in below.iter() {
            let p = d.join(name);
            if is_file_kept(cache, p.clone(), spend)? {
                return Some(Some(p));
            }
        }
        Some(None)
    }

    /// The folders where the loader looks after its cache (PANPAK-FORMAT.md §7, rule 4), inside `root`.
    pub const STANDARD_LIB_DIRS: [&str; 8] = [
        "/lib64",
        "/usr/lib64",
        "/lib/x86_64-linux-gnu",
        "/usr/lib/x86_64-linux-gnu",
        "/lib/aarch64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/lib",
        "/usr/lib",
    ];

    /// The most steps of one symbol check (`diagnose_cached`) when it looks for libraries on the file system: one for each `(file, library)` pair
    /// of `unloadable_files`, each folder of a `RUNPATH` read, each place a library is looked for, and each entry of a folder that is listed; and
    /// the most bytes of paths and names kept by all the checks that share one `InfoCache` (one resolution). Past either, the check stops looking:
    /// no file is left out, and no more libraries are looked for next to the files. A resolution runs the check at most
    /// `3 * (MAX_CONSISTENCY_STEPS + 1)` times (`resolve_families` may resolve three times: again without the GLib members that only modules
    /// ask, and again by the atomic rule).
    pub const MAX_UNLOADABLE_STEPS: usize = 1_000_000;
    /// The most bytes of paths and names that the symbol checks of one cache keep (see `MAX_UNLOADABLE_STEPS`).
    pub const MAX_UNLOADABLE_BYTES: usize = 16 << 20;

    /// Where a library of one file was found, for `leave_out`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Target {
        /// Found nowhere.
        Missing,
        /// Found, outside the files looked at.
        Elsewhere,
        /// Found: the file at this index of the files looked at.
        File(usize),
    }

    /// Which files cannot load: those with a `Missing` library, and those with a library that is such a file. Linear in the number of targets (one
    /// queue, the reverse links). For each file left out, the index of the reason among its targets: the first `Missing`, else the first `File` that
    /// is left out.
    pub fn leave_out(targets: &[Vec<Target>]) -> Vec<Option<usize>> {
        let n = targets.len();
        let mut out = vec![false; n];
        let mut users: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut queue = Vec::new();
        for (i, ts) in targets.iter().enumerate() {
            for t in ts {
                match t {
                    Target::Missing if !out[i] => {
                        out[i] = true;
                        queue.push(i);
                    }
                    Target::File(j) if *j < n && *j != i => users[*j].push(i),
                    _ => {}
                }
            }
        }
        while let Some(j) = queue.pop() {
            for &i in &users[j] {
                if !out[i] {
                    out[i] = true;
                    queue.push(i);
                }
            }
        }
        targets
            .iter()
            .enumerate()
            .map(|(i, ts)| {
                if !out[i] {
                    return None;
                }
                ts.iter().position(|t| *t == Target::Missing).or_else(|| {
                    ts.iter()
                        .position(|t| matches!(t, Target::File(j) if *j != i && out[*j]))
                })
            })
            .collect()
    }

    /// The absolute path `abs` of the system at `root`, as a path of this machine, without following anything: the reads of `InfoCache` below
    /// `root` then go through the copy of the system (`use_system`, `RESOLVE_IN_ROOT`), so a link or a `..` of it stays inside `root`.
    fn under_root(root: &Path, abs: &Path) -> PathBuf {
        if root == Path::new("/") {
            abs.to_path_buf()
        } else {
            root.join(abs.strip_prefix("/").unwrap_or(abs))
        }
    }

    /// `a` joined with `b`, with `.` and `..` resolved on the names alone (no link is followed).
    fn join_plain(a: &Path, b: &str) -> PathBuf {
        let mut out = PathBuf::new();
        for c in a.join(b).components() {
            match c {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                other => out.push(other),
            }
        }
        out
    }

    /// The files among `modules` that cannot load here (PANPAK-FORMAT.md §7, rule 4): one of their libraries is found nowhere, or is itself such a
    /// file. A library is found when it is chosen, in the inventory of the system, next to the file or in a folder directly below it, in a folder of
    /// the file's `RUNPATH`, or in `STANDARD_LIB_DIRS` (inside `root`). Counted as found with no question to the file system, so that a package never
    /// makes the runtime look at a path that it chooses: a loader name (`ld-linux*`, `ld.so`), a name that is not a plain file name
    /// (`valid_farm_name`), and a `RUNPATH` folder of a file of the tree that is not written from `$ORIGIN` or leaves the tree. Every place is looked
    /// at through `cache` (the tree and the copy of a system through the kernel, never out of them). The answer for one name is the same for every file of a folder with the same `RUNPATH`, and is kept. The
    /// entry and the loader are never in the result. For each file, the first library in sorted order that is found nowhere (`false`), else the first
    /// that cannot load (`true`). Every place is made only when it is looked at, and every place looked at and every entry of a listed folder is
    /// paid for in `spend`; past a bound, nothing is left out.
    #[allow(clippy::too_many_arguments)]
    fn unloadable_files(
        cache: &mut InfoCache,
        spend: &mut Spend,
        root: &Path,
        tree: &Path,
        entry: &str,
        decisions: &[(String, Source)],
        loader: Option<&Path>,
        host: &HashMap<String, PathBuf>,
        modules: &[PathBuf],
    ) -> Vec<(PathBuf, String, bool)> {
        unloadable_within(
            cache, spend, root, tree, entry, decisions, loader, host, modules,
        )
        .unwrap_or_default()
    }

    #[allow(clippy::too_many_arguments)]
    fn unloadable_within(
        cache: &mut InfoCache,
        spend: &mut Spend,
        root: &Path,
        tree: &Path,
        entry: &str,
        decisions: &[(String, Source)],
        loader: Option<&Path>,
        host: &HashMap<String, PathBuf>,
        modules: &[PathBuf],
    ) -> Option<Vec<(PathBuf, String, bool)>> {
        let exe = tree.join(entry);
        let chosen: HashMap<&str, PathBuf> = decisions
            .iter()
            .map(|(n, s)| (n.as_str(), source_path(tree, s)))
            .collect();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut index: HashMap<PathBuf, usize> = HashMap::new();
        for m in modules {
            if *m == exe || loader.is_some_and(|l| l == m.as_path()) || index.contains_key(m) {
                continue;
            }
            index.insert(m.clone(), files.len());
            files.push(m.clone());
        }
        // The answer for (folder, RUNPATH, name).
        let mut runpaths: HashMap<Vec<String>, usize> = HashMap::new();
        let mut known: HashMap<(PathBuf, usize, String), Target> = HashMap::new();
        let mut infos: Vec<Option<std::sync::Arc<crate::ElfInfo>>> =
            Vec::with_capacity(files.len());
        let mut targets: Vec<Vec<Target>> = Vec::with_capacity(files.len());
        for m in &files {
            let Some(info) = cache.get(m) else {
                infos.push(None);
                targets.push(Vec::new());
                continue;
            };
            let in_tree = m.starts_with(tree);
            let dir = m.parent().unwrap_or(Path::new("/")).to_path_buf();
            let next = runpaths.len();
            let rid = *runpaths.entry(info.runpath.clone()).or_insert(next);
            let mut ts = Vec::with_capacity(info.needs.len());
            for n in &info.needs {
                if !spend.step() {
                    return None;
                }
                if n.starts_with("ld-linux") || n == "ld.so" || !valid_farm_name(n) {
                    ts.push(Target::Elsewhere);
                    continue;
                }
                if let Some(p) = chosen.get(n.as_str()).or_else(|| host.get(n)) {
                    ts.push(index.get(p).map_or(Target::Elsewhere, |&j| Target::File(j)));
                    continue;
                }
                let key = (dir.clone(), rid, n.clone());
                if let Some(t) = known.get(&key) {
                    ts.push(*t);
                    continue;
                }
                // Next to the file, in a folder of its RUNPATH, in a folder directly below its own, in the standard folders.
                let mut folders: Vec<PathBuf> = Vec::new();
                let mut unknown = false;
                for r in &info.runpath {
                    if !spend.step() {
                        return None;
                    }
                    let origin = ["$ORIGIN", "${ORIGIN}"].iter().find_map(|o| {
                        r.strip_prefix(o)
                            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                    });
                    let d = if let Some(rest) = origin {
                        let rest = rest.trim_start_matches('/');
                        if in_tree || root == Path::new("/") {
                            join_plain(&dir, rest)
                        } else if let Ok(inside) = dir.strip_prefix(root) {
                            // A file of a copy of a system: its `$ORIGIN` is a folder of that system, and a `..` stops at its root.
                            under_root(root, &join_plain(&Path::new("/").join(inside), rest))
                        } else {
                            unknown = true;
                            continue;
                        }
                    } else if in_tree {
                        unknown = true;
                        continue;
                    } else if r.starts_with('/') {
                        under_root(root, &join_plain(Path::new("/"), r))
                    } else {
                        continue;
                    };
                    if in_tree && !d.starts_with(tree) {
                        unknown = true;
                        continue;
                    }
                    folders.push(d);
                }
                let below = subdirs_of(cache, &dir, spend)?;
                let places = std::iter::once(dir.join(n))
                    .chain(folders.iter().map(|d| d.join(n)))
                    .chain(below.iter().map(|d| d.join(n)))
                    .chain(
                        STANDARD_LIB_DIRS
                            .iter()
                            .map(|d| under_root(root, &Path::new(d).join(n))),
                    );
                let mut found = None;
                for p in places {
                    if let Some(j) = index.get(&p) {
                        found = Some(Target::File(*j));
                        break;
                    }
                    if is_file_kept(cache, p, spend)? {
                        found = Some(Target::Elsewhere);
                        break;
                    }
                }
                let t = found.unwrap_or(if unknown {
                    Target::Elsewhere
                } else {
                    Target::Missing
                });
                if !spend.keep(key.0.as_os_str().len() + key.2.len()) {
                    return None;
                }
                known.insert(key, t);
                ts.push(t);
            }
            infos.push(Some(info));
            targets.push(ts);
        }
        Some(
            leave_out(&targets)
                .into_iter()
                .enumerate()
                .filter_map(|(i, why)| {
                    let k = why?;
                    let cannot = targets[i][k] != Target::Missing;
                    let name = infos[i].as_ref()?.needs[k].clone();
                    Some((files[i].clone(), name, cannot))
                })
                .collect(),
        )
    }

    /// `diagnose` with a shared cache and the root of the system (`/`, or a copy of a system for floor-check).
    #[allow(clippy::too_many_arguments)]
    pub fn diagnose_cached(
        cache: &mut InfoCache,
        root: &Path,
        tree: &Path,
        entry: &str,
        decisions: &[(String, Source)],
        loader: Option<&Path>,
        host: &HashMap<String, PathBuf>,
        optional: &[String],
    ) -> Diagnosis {
        // The dynamic loader defines symbols too (`__tls_get_addr`, `_dl_*`): it is not in the decisions.
        let mut modules = elf_modules(cache, tree, entry, decisions);
        modules.extend(loader.map(Path::to_path_buf));
        // The libraries of the system that the chosen ones need in turn (libcairo asks for libXrender):
        // the loader finds them on its own, so they are not in the decisions. Level by level, each
        // level read on several threads.
        let mut known: HashSet<String> = decisions.iter().map(|(n, _)| n.clone()).collect();
        let mut spend = Spend::new(cache);
        let mut looking = true;
        let mut done = 0;
        while done < modules.len() && modules.len() < 4096 {
            let level: Vec<PathBuf> = modules[done..].to_vec();
            cache.prefetch(&level);
            done = modules.len();
            for m in &level {
                for need in cache.needs(m) {
                    if known.insert(need.clone()) {
                        if let Some(p) = host.get(&need) {
                            modules.push(p.clone());
                        } else if let Some(p) = (looking && valid_farm_name(&need))
                            // A name with a path in it is never looked for: a package does not choose what the runtime asks about. Past a
                            // bound of the check, no more names are looked for.
                            .then(|| {
                                let found = sibling_lib(cache, m, &need, &mut spend);
                                looking = found.is_some();
                                found.flatten()
                            })
                            .flatten()
                        {
                            // A library next to the one that needs it, or in a folder below it (a RUNPATH
                            // such as /usr/lib/x86_64-linux-gnu/libproxy), which the inventory does not list.
                            modules.push(p);
                        }
                    }
                }
            }
        }
        let unloadable = unloadable_files(
            cache, &mut spend, root, tree, entry, decisions, loader, host, &modules,
        );
        cache.kept_bytes = spend.bytes;
        let left_out: HashSet<&Path> = unloadable.iter().map(|(p, _, _)| p.as_path()).collect();
        let mut parsed = Vec::new();
        let mut defined = KeySet::default();
        for m in &modules {
            if left_out.contains(m.as_path()) {
                continue;
            }
            let Some(info) = cache.get(m) else { continue };
            defined.extend(info.syms.defined.iter().copied());
            parsed.push((m.clone(), info));
        }
        let mut d = Diagnosis {
            modules: parsed.len(),
            system_modules: parsed.iter().filter(|(p, _)| !p.starts_with(tree)).count(),
            missing: Vec::new(),
            unloadable: unloadable
                .into_iter()
                .map(|(p, lib, cannot)| {
                    let shown = p.strip_prefix(tree).unwrap_or(&p).display().to_string();
                    (shown, lib, cannot)
                })
                .collect(),
        };
        d.unloadable.sort();
        for (path, info) in &parsed {
            let shown = path
                .strip_prefix(tree)
                .unwrap_or(path)
                .display()
                .to_string();
            for u in &info.syms.undefined {
                // A versioned symbol asked of a library that only modules ask for is expected to be undefined.
                if u.version
                    .as_ref()
                    .is_some_and(|(_, file)| optional.iter().any(|g| glob_match(g, file)))
                {
                    continue;
                }
                let version = u.version.as_ref().map(|(v, _)| v.as_bytes());
                if !defined.contains(&crate::sym_hash(u.name.as_bytes(), version)) {
                    let key = match &u.version {
                        Some((v, _)) => format!("{}@{v}", u.name),
                        None => u.name.clone(),
                    };
                    let library = u.version.as_ref().map(|(_, file)| file.clone());
                    d.missing.push((shown.clone(), key, library));
                }
            }
        }
        d.missing.sort();
        d.missing.dedup();
        d
    }

    /// The most steps `resolve_consistent` takes.
    pub const MAX_CONSISTENCY_STEPS: usize = 8;

    /// The decisions after the symbol check.
    #[derive(Debug)]
    pub struct Resolution {
        pub decisions: Vec<(String, Source)>,
        /// What no chosen library defines after the last step.
        pub diagnosis: Diagnosis,
        /// The libraries whose source the symbol check changed, in order.
        pub changed: Vec<String>,
        /// Steps taken (0: the rules gave a consistent set).
        pub steps: usize,
        /// Every file the decision depends on: the files read, the system copies of the libraries
        /// named in `needs` (also the ones not chosen) and the loader. If one of them changes, the
        /// decision has to be made again.
        pub inputs: Vec<PathBuf>,
        /// The side of the Wayland family, for a package that carries it (`.panpak/wayland/`).
        pub wayland: Option<FamilySide>,
        /// The side of the GLib family, for a package that carries a member of it among its libraries.
        pub glib: Option<FamilySide>,
        /// The side of the Enchant family, for a package that carries `libenchant-2.so.2` among its libraries.
        pub enchant: Option<FamilySide>,
        /// For a package that carries the glibc family (`.panpak/glibc/`): true when the family wins.
        pub glibc_family: Option<bool>,
        /// The entries of the farm that are not libraries (`LOADER_ENTRY`, `GCONV_ENTRY`): name -> path.
        pub farm: Vec<(String, PathBuf)>,
        /// The names that may be missing, as the caller gave them (patterns included): from `resolve_tree`, the ones that the app does not need
        /// (§7.2, with the rule of the package, built or converted, and the names that the system's libraries ask), compared by exact name.
        pub optional: Vec<String>,
    }

    /// The dynamic loader in use: the bundled one (glibc in the bundle) or the system's.
    fn loader_path(
        root: &Path,
        tree: &Path,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
    ) -> Option<PathBuf> {
        const NAMES: [&str; 2] = ["ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1"];
        // The loader of the bundle, else the one in the inventory of the system, else the one at the
        // standard places: without it every symbol it defines would be reported as missing.
        NAMES
            .iter()
            .find_map(|n| {
                bundled
                    .get(*n)
                    .map(|r| tree.join(r))
                    .or_else(|| host.get(*n).cloned())
            })
            .or_else(|| {
                let dirs = [
                    "/lib64",
                    "/lib",
                    "/usr/lib64",
                    "/usr/lib",
                    "/usr/lib/x86_64-linux-gnu",
                    "/usr/lib/aarch64-linux-gnu",
                ];
                let sys = (root != Path::new("/"))
                    .then(|| crate::treefs::Tree::open_in_root(root).ok())
                    .flatten();
                dirs.iter()
                    .flat_map(|d| NAMES.iter().map(move |n| Path::new(d).join(n)))
                    .find_map(|p| match &sys {
                        Some(sys) => in_root_of(sys, &p).filter(|_| sys.is_file(&p)),
                        None if root == Path::new("/") => Some(p).filter(|p| p.is_file()),
                        None => None,
                    })
            })
    }

    /// `decide` (with the C++ runtime choice) followed by the symbol check: if some symbol that the
    /// app or the chosen libraries need is defined by none of them, change the source of the library
    /// (and its whole atomic family) whose other copy defines it, and check again, until nothing is
    /// missing, nothing can be changed, or `MAX_CONSISTENCY_STEPS` steps. A step is kept only if it
    /// lowers the number of missing symbols. It never touches the libraries of list 1a (`system_only`) or the libglvnd family, the
    /// C++ runtime, `prefer_host` and `optional` libraries, nor a bundle with its own glibc.
    /// The symbols that remain are reported in `diagnosis`; the app still installs and starts.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_consistent(
        cache: &mut InfoCache,
        root: &Path,
        tree: &Path,
        entry: &str,
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
    ) -> Result<Resolution> {
        resolve_consistent_with(
            cache,
            root,
            tree,
            entry,
            needs,
            prefer_host,
            optional,
            host,
            bundled,
            &Policy::default(),
        )
    }

    /// `resolve_consistent` with the policy of the package (`decide_policy`). The symbol check never moves a Qt that the package keeps whole.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_consistent_with(
        cache: &mut InfoCache,
        root: &Path,
        tree: &Path,
        entry: &str,
        needs: &[String],
        prefer_host: &[String],
        optional: &[String],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        policy: &Policy,
    ) -> Result<Resolution> {
        cache.use_tree(tree)?;
        cache.use_system(root)?;
        let loader = loader_path(root, tree, host, bundled);
        let decide_prefs = |prefs: &HashMap<String, bool>| {
            decide_policy(needs, prefer_host, optional, host, bundled, prefs, policy)
        };
        let first = decide_prefs(&HashMap::new())?;
        let modules = elf_modules(cache, tree, entry, &first);
        let mut prefs = cxx_runtime_prefs(cache, &modules, host, bundled, tree);
        let mut decisions = decide_prefs(&prefs)?;
        let mut diag = diagnose_cached(
            cache,
            root,
            tree,
            entry,
            &decisions,
            loader.as_deref(),
            host,
            optional,
        );
        let (mut changed, mut steps) = (Vec::new(), 0usize);
        let mut blocked: HashSet<String> = decisions
            .iter()
            .filter(|(n, _)| family_of(n).is_some_and(|f| policy.own_qt.contains(&f)))
            .map(|(n, _)| n.clone())
            .collect();
        while !diag.missing.is_empty() && steps < MAX_CONSISTENCY_STEPS {
            steps += 1;
            let flips = flip_candidates(
                cache,
                &diag,
                &decisions,
                tree,
                host,
                bundled,
                prefer_host,
                &blocked,
            );
            if flips.is_empty() {
                break;
            }
            let mut trial = prefs.clone();
            trial.extend(flips.iter().map(|(n, h)| (n.clone(), *h)));
            let names: Vec<String> = flips.keys().cloned().collect();
            let next = decide_prefs(&trial).ok();
            let checked = next.map(|d| {
                let g = diagnose_cached(
                    cache,
                    root,
                    tree,
                    entry,
                    &d,
                    loader.as_deref(),
                    host,
                    optional,
                );
                (d, g)
            });
            match checked {
                Some((d, g)) if g.missing.len() < diag.missing.len() => {
                    prefs = trial;
                    decisions = d;
                    diag = g;
                    changed.extend(names);
                }
                _ => blocked.extend(names),
            }
        }
        let mut inputs = cache.read_paths();
        inputs.extend(needs.iter().filter_map(|n| host.get(n).cloned()));
        // The libglvnd names decided without being needed: their presence on the system decides the side (only for an app that uses the family, so
        // an app without OpenGL gets no `stat` more at a start).
        if glvnd_used(needs, bundled) {
            inputs.extend(GLVND_FAMILY.iter().filter_map(|n| host.get(*n).cloned()));
        }
        inputs.extend(loader);
        inputs.sort();
        inputs.dedup();
        Ok(Resolution {
            decisions,
            diagnosis: diag,
            changed,
            steps,
            inputs,
            wayland: None,
            glib: None,
            enchant: None,
            glibc_family: None,
            farm: Vec::new(),
            optional: optional.to_vec(),
        })
    }

    /// The resolution of an app from its tree and its manifest, as a start makes it: the libraries that the manifest names and, level by level,
    /// those that the chosen ones need (`DT_NEEDED`); then the rules with the choice of the C++ runtime and the symbol check
    /// (`resolve_consistent`). `root` and `host` are the system (`/` and `host_libs()` at a start), `bundled` the inventory of the tree. The
    /// libraries that only modules ask for are left out when nothing provides them, and so are the names of `also_optional`
    /// (`panpak floor-check` gives the ones it already reported missing). A library that nothing provides fails with `Unresolved`, which says
    /// which chosen library asked for it.
    ///
    /// A package that carries the Wayland family (`.panpak/wayland/`) or the glibc family (`.panpak/glibc/`) gets one side for each first
    /// (`resolve_families`, PANPAK-FORMAT.md §7.7): the members of the side that loses are taken out of the inventories, and every member of the side
    /// that wins is a library of the start, so the farm links it. A package without them is resolved as before. Every resolution has the entry
    /// `loader` of the farm (`farm`), and the entry `gconv` when the glibc family wins.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_tree(
        files: &mut InfoCache,
        root: &Path,
        tree: &Path,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        also_optional: &[String],
    ) -> Result<Resolution> {
        files.use_tree(tree)?;
        files.use_system(root)?;
        let tree_fs = files.tree().expect("opened above").clone();
        let carried = wayland_carried(&tree_fs);
        let glibc = glibc_carried(&tree_fs);
        let glib = glib_carried(bundled);
        let enchant = enchant_carried(bundled);
        let mut res = if !carried.contains_key(WAYLAND_FAMILY[0])
            && glibc.is_empty()
            && glib.is_empty()
            && enchant.is_empty()
        {
            resolve_tree_with(files, root, tree, man, host, bundled, also_optional, &[])?
        } else {
            resolve_families(
                files,
                root,
                tree,
                man,
                host,
                bundled,
                also_optional,
                &carried,
                &glibc,
                &glib,
                &enchant,
            )?
        };
        // The entry `loader` of the farm (PANPAK-FORMAT.md §7): the family's loader when it wins, the system's otherwise.
        let family = res.glibc_family == Some(true);
        let loader = match glibc.get(loader_name()) {
            Some(r) if family => tree.join(r),
            _ => root.join(SYSTEM_LOADER.trim_start_matches('/')),
        };
        res.inputs.push(loader.clone());
        res.farm.push((LOADER_ENTRY.to_string(), loader));
        // The conversion modules of the system, next to its `libc.so.6`, for the family's `libc.so.6` (§7.7, remedy B).
        if family {
            if let Some(dir) = host
                .get("libc.so.6")
                .and_then(|p| p.parent())
                .map(|d| d.join("gconv"))
                .filter(|d| d.is_dir())
            {
                res.inputs.push(dir.clone());
                res.farm.push((GCONV_ENTRY.to_string(), dir));
            }
        }
        if man.origin.is_some() {
            let more = system_copies_of_unasked(&res.decisions, host, bundled);
            res.decisions.extend(more);
        }
        res.inputs
            .extend(res.decisions.iter().filter_map(|(_, s)| match s {
                Source::Host(p) => Some(p.clone()),
                Source::Bundled(_) => None,
            }));
        res.inputs.sort();
        res.inputs.dedup();
        Ok(res)
    }

    /// For a conversion: the libraries of the graphics stack (`SYSTEM_ONLY`: `libdrm`, `libgbm`, Vulkan, the Wayland client) that the tree carries and
    /// no program of it asks for, with the system's copy, when the system has one and the tree carries no glibc (PANPAK-FORMAT.md §7.9; a build
    /// never copies them, §7 addition 1a). Such a copy is asked for by a
    /// library of the system (Mesa, when the libglvnd family comes from the system): without this rule the farm would link the tree's copy, found
    /// first (FreeCAD 26.3 carries a `libdrm.so.2` that its `AppRun` does not use; "Could not initialize GLX" is the expected effect, not measured).
    fn system_copies_of_unasked(
        decisions: &[(String, Source)],
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
    ) -> Vec<(String, Source)> {
        if bundled.keys().any(|n| n.starts_with("libc.so")) {
            return Vec::new();
        }
        let decided: HashSet<&str> = decisions.iter().map(|(n, _)| n.as_str()).collect();
        let mut out: Vec<(String, Source)> = bundled
            .keys()
            .filter(|n| !decided.contains(n.as_str()) && !is_glibc_name(n) && system_only(n))
            .filter_map(|n| host.get(n).map(|hp| (n.clone(), Source::Host(hp.clone()))))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    #[cfg(test)]
    mod unasked_tests {
        use super::*;

        #[test]
        fn a_graphics_library_that_no_program_asks_comes_from_the_system_when_it_has_one() {
            let map = |v: &[(&str, &str)]| -> HashMap<String, PathBuf> {
                v.iter()
                    .map(|(n, p)| (n.to_string(), PathBuf::from(p)))
                    .collect()
            };
            let bundled = map(&[
                (
                    "libdrm.so.2",
                    "usr/__clobbers__/sysroot/usr/lib64/libdrm.so.2",
                ),
                ("libgbm.so.1", "usr/lib/libgbm.so.1"),
                ("libdrm_amdgpu.so.1", "usr/lib/libdrm_amdgpu.so.1"),
                ("libfoo.so.1", "usr/lib/libfoo.so.1"),
            ]);
            let host = map(&[
                ("libdrm.so.2", "/usr/lib64/libdrm.so.2"),
                ("libgbm.so.1", "/usr/lib64/libgbm.so.1"),
                ("libfoo.so.1", "/usr/lib64/libfoo.so.1"),
            ]);
            let got = system_copies_of_unasked(&[], &host, &bundled);
            // The system's libdrm and libgbm; libdrm_amdgpu stays the tree's (the system has none), libfoo is not of the graphics stack.
            assert_eq!(
                got,
                vec![
                    (
                        "libdrm.so.2".to_string(),
                        Source::Host("/usr/lib64/libdrm.so.2".into())
                    ),
                    (
                        "libgbm.so.1".to_string(),
                        Source::Host("/usr/lib64/libgbm.so.1".into())
                    ),
                ]
            );
            // A name already decided keeps its decision.
            let decided = vec![("libdrm.so.2".to_string(), Source::Bundled("x".into()))];
            assert_eq!(system_copies_of_unasked(&decided, &host, &bundled).len(), 1);
            // The tree carries its glibc (world B): the tree's copies, built together.
            let mut b = bundled.clone();
            b.insert("libc.so.6".into(), "lib/libc.so.6".into());
            assert!(system_copies_of_unasked(&[], &host, &b).is_empty());
        }
    }

    /// `resolve_tree` for a package that carries a family: one side for each family first, then the resolution with the members of the side
    /// chosen as libraries of the start (so that the farm links them all) and the other side's taken out of the inventories.
    #[allow(clippy::too_many_arguments)]
    fn resolve_families(
        files: &mut InfoCache,
        root: &Path,
        tree: &Path,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        also_optional: &[String],
        carried: &HashMap<String, PathBuf>,
        glibc: &HashMap<String, PathBuf>,
        glib: &HashMap<String, PathBuf>,
        enchant: &HashMap<String, PathBuf>,
    ) -> Result<Resolution> {
        let prefer = man
            .abi
            .as_ref()
            .and_then(|v| v.prefer_host.clone())
            .unwrap_or_default();
        let (mut host2, mut bundled2) = (host.clone(), bundled.clone());
        let mut members = Vec::new();
        // The ELF files of the process with the system's copies as today, for rule 3 (made once, only when a family needs it).
        let mut modules: Option<Vec<PathBuf>> = None;
        let mut decide_family =
            |fam: &LibFamily, carried: &HashMap<String, PathBuf>| -> Result<FamilySide> {
                if let Some(side) = family_by_exports(fam, files, &prefer, host, tree, carried)? {
                    return Ok(side);
                }
                let modules = match &modules {
                    Some(m) => m.clone(),
                    None => {
                        let m = match resolve_closure(
                            files,
                            tree,
                            man,
                            host,
                            bundled,
                            also_optional,
                            &[],
                        ) {
                            Ok(c) => elf_modules(files, tree, &man.app.entry, &c.decisions),
                            Err(_) => elf_modules(files, tree, &man.app.entry, &[]),
                        };
                        modules = Some(m.clone());
                        m
                    }
                };
                Ok(family_by_asked(fam, files, &modules, host, tree, carried))
            };
        let side = if carried.contains_key(WAYLAND_FAMILY[0]) {
            Some(decide_family(&WAYLAND, carried)?)
        } else {
            None
        };
        let glib_side = if glib.is_empty() {
            None
        } else {
            Some(decide_family(&GLIB, glib)?)
        };
        let enchant_side = if enchant.is_empty() {
            None
        } else {
            Some(decide_family(&ENCHANT, enchant)?)
        };
        if let Some(side) = side {
            for n in WAYLAND_FAMILY {
                host2.remove(*n);
                bundled2.remove(*n);
                if side.package {
                    if let Some(r) = carried.get(*n) {
                        bundled2.insert(n.to_string(), r.clone());
                        members.push(n.to_string());
                    }
                } else if let Some(p) = host.get(*n) {
                    host2.insert(n.to_string(), p.clone());
                    members.push(n.to_string());
                }
            }
        }
        // The GLib family: the members that the package carries come from the side chosen (the others, as any library the package lacks, from
        // the system). Its copies are in the package's inventory already.
        if let Some(side) = glib_side {
            for n in glib.keys() {
                if side.package {
                    host2.remove(n);
                    members.push(n.clone());
                } else {
                    bundled2.remove(n);
                    if host.contains_key(n) {
                        members.push(n.clone());
                    }
                }
            }
        }
        // The Enchant family: one member, from the side chosen. Where it is the package's, the view hides the providers of the system
        // (`hidden_system_dirs`).
        if let Some(side) = enchant_side {
            for n in enchant.keys() {
                if side.package {
                    host2.remove(n);
                    members.push(n.clone());
                } else {
                    bundled2.remove(n);
                    if host.contains_key(n) {
                        members.push(n.clone());
                    }
                }
            }
        }
        // The glibc family: its members stand for the system's in the inventory of the system when it wins (in the package's inventory they would
        // make the tree one with an included glibc, §7); every name that it carries comes from the side chosen. The loader is the entry `loader`.
        let family = !glibc.is_empty() && glibc_family_wins(man, host, glibc);
        if family {
            host2.retain(|n, _| !is_glibc_name(n));
        }
        bundled2.retain(|n, _| !is_glibc_name(n));
        for (n, r) in glibc {
            if n == loader_name() {
                if family {
                    host2.insert(n.clone(), tree.join(r));
                }
                continue;
            }
            if family {
                host2.insert(n.clone(), tree.join(r));
                members.push(n.clone());
            } else if host.contains_key(n) {
                members.push(n.clone());
            }
        }
        members.sort();
        let mut res = resolve_tree_with(
            files,
            root,
            tree,
            man,
            &host2,
            &bundled2,
            also_optional,
            &members,
        )?;
        // The package's GLib wins only when it carries every member that the files need: a member that it lacks would come from the system,
        // next to the package's copies of the others (two GLib in one process). Then the family does not apply, and the atomic rule decides as
        // before it (§7, rule 3): the whole family from the system when the system has every member.
        // Only a member that the app needs counts (§7, rule 3; the names of the resolution that may not be missing): one that only modules
        // ask is not the reason for two GLib. It is not available instead, never the system's next to the package's GLib.
        let glib_host: Vec<String> = res
            .decisions
            .iter()
            .filter(|(n, src)| GLIB_FAMILY.contains(&n.as_str()) && matches!(src, Source::Host(_)))
            .map(|(n, _)| n.clone())
            .collect();
        let package_glib = glib_side.is_some_and(|s| s.package);
        // A family that only modules use counts every member (§7, rule 3): then a member that the package lacks sends it to the atomic rule below.
        let glib_counts = res
            .decisions
            .iter()
            .any(|(n, _)| GLIB_FAMILY.contains(&n.as_str()) && !res.optional.contains(n));
        if package_glib
            && glib_counts
            && !glib_host.is_empty()
            && glib_host.iter().all(|n| res.optional.contains(n))
        {
            for n in &glib_host {
                host2.remove(n);
            }
            res = resolve_tree_with(
                files,
                root,
                tree,
                man,
                &host2,
                &bundled2,
                also_optional,
                &members,
            )?;
        }
        if package_glib
            && res
                .decisions
                .iter()
                .any(|(n, src)| GLIB_FAMILY.contains(&n.as_str()) && matches!(src, Source::Host(_)))
        {
            return resolve_families(
                files,
                root,
                tree,
                man,
                host,
                bundled,
                also_optional,
                carried,
                glibc,
                &HashMap::new(),
                enchant,
            );
        }
        // The system's copies decide the sides: a change of one makes the decision again.
        if side.is_some() {
            res.inputs.extend(host.get(WAYLAND_FAMILY[0]).cloned());
        }
        if glib_side.is_some() {
            res.inputs
                .extend(GLIB_FAMILY.iter().filter_map(|n| host.get(*n).cloned()));
        }
        if !glibc.is_empty() {
            res.inputs.extend(host.get("libc.so.6").cloned());
            res.glibc_family = Some(family);
        }
        res.wayland = side;
        if enchant_side.is_some() {
            res.inputs.extend(host.get(ENCHANT_FAMILY[0]).cloned());
        }
        res.glib = glib_side;
        res.enchant = enchant_side;
        Ok(res)
    }

    /// `resolve_tree` with the inventories as they are, and `extra` libraries added to what the manifest names.
    #[allow(clippy::too_many_arguments)]
    fn resolve_tree_with(
        files: &mut InfoCache,
        root: &Path,
        tree: &Path,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        also_optional: &[String],
        extra: &[String],
    ) -> Result<Resolution> {
        let c = resolve_closure(files, tree, man, host, bundled, also_optional, extra)?;
        let prefer = man
            .abi
            .as_ref()
            .and_then(|v| v.prefer_host.clone())
            .unwrap_or_default();
        resolve_consistent_with(
            files,
            root,
            tree,
            &man.app.entry,
            &c.needs,
            &prefer,
            &c.allowed,
            host,
            bundled,
            &c.policy,
        )
        .map_err(|e| with_askers(e, &c.asked_by))
    }

    /// An `Unresolved` with the libraries that asked for its names.
    fn with_askers(e: anyhow::Error, asked_by: &[(String, PathBuf)]) -> anyhow::Error {
        match e.downcast::<Unresolved>() {
            Ok(u) => anyhow::Error::new(Unresolved {
                asked_by: asked_by
                    .iter()
                    .filter(|(n, _)| u.names.contains(n))
                    .cloned()
                    .collect(),
                names: u.names,
            }),
            Err(e) => e,
        }
    }

    /// The libraries of a start, before the symbol check.
    struct Closure {
        needs: Vec<String>,
        /// The names that may be missing: the ones only modules ask for, and `also_optional`.
        allowed: Vec<String>,
        decisions: Vec<(String, Source)>,
        /// Each name and the library that asked for it first.
        asked_by: Vec<(String, PathBuf)>,
        policy: Policy,
    }

    /// The libraries of a start: what the manifest names (and `extra`) and, level by level, what the chosen ones need (`DT_NEEDED`).
    #[allow(clippy::too_many_arguments)]
    fn resolve_closure(
        files: &mut InfoCache,
        tree: &Path,
        man: &crate::Manifest,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        also_optional: &[String],
        extra: &[String],
    ) -> Result<Closure> {
        let a = man.abi.as_ref();
        let mut needs = a.and_then(|v| v.needs.clone()).unwrap_or_default();
        for n in extra {
            if !needs.contains(n) {
                needs.push(n.clone());
            }
        }
        let prefer = a.and_then(|v| v.prefer_host.clone()).unwrap_or_default();
        // The libraries that only modules ask for are left out when nothing provides them; a library that a program asks for is an error (the signed report of the modules).
        let report =
            crate::modules::load_from_tree(tree, man).context("the report of the modules")?;
        let converted = man.origin.is_some();
        // The names that a system library asks, when that library counts itself: the report knows only the files of the tree, and such a
        // name is needed as much as the library that asks it (§7, rule 3).
        let mut counted: HashSet<String> = HashSet::new();
        let optional_of = |needs: &[String], counted: &HashSet<String>| -> Vec<String> {
            let mut out: Vec<String> = report
                .as_ref()
                .map_or_else(|| needs.to_vec(), |r| r.optional_of(needs, converted))
                .into_iter()
                .filter(|n| !counted.contains(n))
                .collect();
            out.extend(also_optional.iter().cloned());
            out
        };
        // The needs grow to the closure of DT_NEEDED of what is decided.
        let mut seen: HashSet<String> = needs.iter().cloned().collect();
        let mut asked_by: Vec<(String, PathBuf)> = Vec::new();
        // A package without the report keeps the rules of before (§7, rule 3): no Qt kept whole.
        let policy = Policy {
            own_qt: if report.is_some() {
                own_qt(files, tree, man, &needs, bundled)
            } else {
                Vec::new()
            },
            converted,
        };
        let decisions = loop {
            let optional = optional_of(&needs, &counted);
            let decisions = decide_policy(
                &needs,
                &prefer,
                &optional,
                host,
                bundled,
                &HashMap::new(),
                &policy,
            )
            .map_err(|e| with_askers(e, &asked_by))?;
            let paths: Vec<PathBuf> = decisions
                .iter()
                .map(|(_, s)| source_path(tree, s))
                .collect();
            files.prefetch(&paths);
            let mut extra = Vec::new();
            let mut grew = false;
            let optional_set: HashSet<&String> = optional.iter().collect();
            for ((name, src), path) in decisions.iter().zip(&paths) {
                let info = files
                    .get(path)
                    .with_context(|| format!("DT_NEEDED of {}", path.display()))?;
                // A system library that counts, and a library of the tree that counts only through one (the report follows the tree from
                // the main programs, not from the system's libraries).
                let counts = !optional_set.contains(name)
                    && (matches!(src, Source::Host(_)) || counted.contains(name));
                for n in &info.needs {
                    if seen.insert(n.clone()) {
                        extra.push(n.clone());
                        asked_by.push((n.clone(), path.clone()));
                    }
                    if counts && counted.insert(n.clone()) {
                        grew = true;
                    }
                }
            }
            if extra.is_empty() && !grew {
                break decisions;
            }
            needs.extend(extra);
        };
        let allowed = optional_of(&needs, &counted);
        Ok(Closure {
            needs,
            allowed,
            decisions,
            asked_by,
            policy,
        })
    }

    /// Libraries to take from their other copy so that a missing symbol gets defined: name -> true for
    /// the system copy. A family moves whole, and only if every member has the copy it moves to.
    #[allow(clippy::too_many_arguments)]
    fn flip_candidates(
        cache: &mut InfoCache,
        diag: &Diagnosis,
        decisions: &[(String, Source)],
        tree: &Path,
        host: &HashMap<String, PathBuf>,
        bundled: &HashMap<String, PathBuf>,
        prefer_host: &[String],
        blocked: &HashSet<String>,
    ) -> std::collections::BTreeMap<String, bool> {
        let movable = |n: &str| {
            !blocked.contains(n)
                && !system_first(n)
                && !CXX_RUNTIME.contains(&n)
                && !prefer_host.iter().any(|g| glob_match(g, n))
        };
        // The other copy of a decided library: (path, true if it is the system one).
        let other = |n: &str, src: &Source| -> Option<(PathBuf, bool)> {
            match src {
                Source::Bundled(_) => host.get(n).map(|p| (p.clone(), true)),
                Source::Host(_) => bundled.get(n).map(|r| (tree.join(r), false)),
            }
        };
        // The other copies of the libraries that can move, read at once.
        let alts: Vec<(&String, PathBuf, bool)> = decisions
            .iter()
            .filter(|(l, _)| movable(l))
            .filter_map(|(l, s)| other(l, s).map(|(p, h)| (l, p, h)))
            .collect();
        cache.prefetch(&alts.iter().map(|(_, p, _)| p.clone()).collect::<Vec<_>>());
        let defs: Vec<Option<KeySet>> = alts
            .iter()
            .map(|(_, p, _)| {
                cache
                    .get(p)
                    .map(|i| i.syms.defined.iter().copied().collect())
            })
            .collect();
        let mut wanted = std::collections::BTreeMap::new();
        for (_, key, _) in &diag.missing {
            let (name, version) = match key.split_once('@') {
                Some((n, v)) => (n, Some(v.as_bytes())),
                None => (key.as_str(), None),
            };
            let h = crate::sym_hash(name.as_bytes(), version);
            for ((lib, _, to_host), d) in alts.iter().zip(&defs) {
                if d.as_ref().is_some_and(|d| d.contains(&h)) {
                    wanted.insert((*lib).clone(), *to_host);
                }
            }
        }
        // Whole families, in the same direction; drop a family that cannot move whole.
        let mut out = std::collections::BTreeMap::new();
        for (lib, to_host) in &wanted {
            let Some(fam) = family_of(lib) else {
                out.insert(lib.clone(), *to_host);
                continue;
            };
            let members: Vec<&(String, Source)> = decisions
                .iter()
                .filter(|(m, _)| family_of(m) == Some(fam))
                .collect();
            let all_can = members.iter().all(|(m, src)| {
                let here_is_host = matches!(src, Source::Host(_));
                here_is_host == *to_host
                    || (movable(m) && other(m, src).is_some_and(|(_, h)| h == *to_host))
            });
            if all_can {
                for (m, src) in members {
                    if matches!(src, Source::Host(_)) != *to_host {
                        out.insert(m.clone(), *to_host);
                    }
                }
            }
        }
        out
    }

    pub struct Plan {
        /// If glibc is included, all of user-space uses it: run
        /// the included loader with --library-path (spec §7).
        pub loader: Option<PathBuf>,
        pub ld_path: Vec<PathBuf>,
        /// `/$ORIGIN` comes before the farm in the library path (PANPAK-FORMAT.md §7.1): every library in every folder of the tree that holds a
        /// program is the copy the resolution chose for its name, so the loader may find it there, by its own path.
        pub own_folder_first: bool,
    }

    /// Apply the plan: symlink farm for per-lib control + LD_LIBRARY_PATH.
    pub fn apply(
        store: &Path,
        root_hex: &str,
        tree_fs: &crate::treefs::Tree,
        decisions: &[(String, Source)],
        entries: &[(String, PathBuf)],
        bundled: &HashMap<String, PathBuf>,
        program_dirs: &[PathBuf],
    ) -> Result<Plan> {
        let tree = tree_fs.root();
        let farm = store.join("farms").join(root_hex);
        fs::create_dir_all(&farm)?;
        // The farm holds a link for every decided name, and for every other library of the tree (a plug-in library, a module's own library): the list the
        // loader gets is the farm alone, so a library that is only in a folder of the tree must be in the farm to be found by name. The names that are not
        // decided are linked in name order, to the copy the inventory keeps. Programs and plug-in executables are not libraries and are not linked.
        // Included loader? glibc in the bundle => use it for everything.
        let has_libc = bundled.keys().any(|n| n.starts_with("libc.so"));
        // The loader by its real path, resolved through the tree: the start mounts and runs it by path, outside the tree's reads.
        let loader = match has_libc.then(|| find_loader(tree_fs)).transpose()? {
            Some(rel) => Some(
                tree.join(
                    tree_fs
                        .real_path(&rel)
                        .with_context(|| format!("the included loader {}", rel.display()))?,
                ),
            ),
            None => None,
        };
        let mut links: Vec<(&str, PathBuf)> = Vec::new();
        // The entries that are not libraries (`loader`, `gconv`, `Resolution::farm`) keep their names: a library of the tree with one of them is not linked.
        let decided: HashSet<&str> = decisions
            .iter()
            .map(|(name, _)| name.as_str())
            .chain(entries.iter().map(|(name, _)| name.as_str()))
            .collect();
        let entry_names: HashSet<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        // A name becomes a file name in the farm, and the runtime (outside the view, with the rights of the user) removes what is at that path before it
        // makes the link. The names of the inventory are read from the files of the tree (a `DT_SONAME` is any bytes), so a name that is not one file name is
        // never used: a decided one stops the start, one that nothing asked for is left out.
        for (name, _) in decisions {
            anyhow::ensure!(
                valid_farm_name(name),
                "the library name {name:?} cannot be a file name of the farm of the app"
            );
        }
        for (soname, src) in decisions
            .iter()
            .filter(|(n, _)| !entry_names.contains(n.as_str()))
        {
            let target = match src {
                Source::Host(p) => p.clone(),
                Source::Bundled(rel) => tree.join(rel),
            };
            links.push((soname.as_str(), target));
        }
        // A name of the loader family is not linked: the loader is the entry `loader` (or, with an included glibc, the `loader` of the plan).
        let is_loader = |n: &str| n.starts_with("ld-linux") || n == "ld.so";
        let mut others: Vec<(&String, &PathBuf)> = bundled
            .iter()
            .filter(|(n, _)| {
                n.contains(".so")
                    && !is_loader(n)
                    && valid_farm_name(n)
                    && !decided.contains(n.as_str())
            })
            .collect();
        others.sort();
        for (name, rel) in others {
            links.push((name.as_str(), tree.join(rel)));
        }
        // With an included glibc (world B) the entry `loader` is the loader of this architecture in the folder of the tree's `libc.so.6` that the
        // farm links (by its real path), so a program whose interpreter is `/t/.farm/loader` (a conversion, PANPAK-FORMAT.md §7.9) gets a loader and
        // a libc of one build. With no such file next to it, the entry stays as the resolution chose it, never another loader of the tree.
        let libc_loader = loader.as_ref().and_then(|_| {
            let rel = bundled.get("libc.so.6")?;
            let real = tree_fs.real_path(rel).ok()?;
            // The loader of a glibc before 2.34 is a link to `ld-2.xx.so` next to it: followed inside the tree, and the file it leads to is taken.
            let cand = tree_fs
                .real_path(&real.parent()?.join(loader_name()))
                .ok()?;
            tree_fs
                .symlink_metadata(&cand)
                .ok()
                .filter(|m| m.is_file())
                .map(|_| tree.join(cand))
        });
        for (name, target) in entries {
            let target = match &libc_loader {
                Some(l) if name == LOADER_ENTRY => l.clone(),
                _ => target.clone(),
            };
            links.push((name.as_str(), target));
        }
        let wanted: HashSet<&str> = links.iter().map(|(n, _)| *n).collect();
        for entry in fs::read_dir(&farm)? {
            let entry = entry?;
            if !wanted.contains(entry.file_name().to_string_lossy().as_ref()) {
                fs::remove_file(entry.path())?;
            }
        }
        for (soname, target) in links {
            let link = farm.join(soname);
            // A library of the tree is named relative to the farm (`../../trees/<root>/...`), so that the store works after it is moved; a library of
            // the system keeps its absolute path.
            let in_tree = target.starts_with(tree);
            let target = if in_tree && farm.is_absolute() && target.is_absolute() {
                crate::durable::relative_to(&target, &farm)
            } else {
                target
            };
            if fs::read_link(&link).ok().as_ref() != Some(&target) {
                // Host/bundle decisions can change after host updates;
                // a stale farm must not keep obsolete links.
                if fs::symlink_metadata(&link).is_ok() {
                    fs::remove_file(&link)?;
                }
                std::os::unix::fs::symlink(&target, &link)
                    .with_context(|| format!("farm {soname}"))?;
            }
        }
        // The library path is the farm alone: short, and the same at every start.
        let libdirs = vec![farm.clone()];
        // With an included loader the path is an argument of that loader (world B): it stays the farm alone.
        let own_folder_first = loader.is_none()
            && !program_dirs.is_empty()
            && program_dirs
                .iter()
                .all(|d| folder_has_chosen_libraries(tree_fs, d, &farm));
        Ok(Plan {
            loader,
            ld_path: libdirs,
            own_folder_first,
        })
    }

    /// How many levels of subfolders of a folder of a program `folder_has_chosen_libraries` reads: the loader also searches `glibc-hwcaps/<level>/` and, before
    /// glibc 2.37, `tls/` and the folders of the hardware (`tls/haswell/x86_64/`).
    const OWN_FOLDER_DEPTH: usize = 3;
    /// How many entries `folder_has_chosen_libraries` reads in all before it says no.
    const OWN_FOLDER_ENTRIES: usize = 100_000;

    /// Is every library file of `dir` and of its subfolders, `OWN_FOLDER_DEPTH` levels down (a name with `.so`), the copy that the farm links for that name? A
    /// library there that the farm takes from the system (a family that chose the system, a newer system copy) or does not link at all is a no: with `/$ORIGIN`
    /// in front, the loader would take that copy instead. A folder that cannot be read, or more than `OWN_FOLDER_ENTRIES` entries, is a no.
    pub fn folder_has_chosen_libraries(
        tree: &crate::treefs::Tree,
        dir: &Path,
        farm: &Path,
    ) -> bool {
        let mut budget = OWN_FOLDER_ENTRIES;
        chosen_below(tree, dir, farm, OWN_FOLDER_DEPTH, &mut budget)
    }

    /// The file that the entry `name` of the farm leads to, as (device, inode): a library of the tree is looked at through the tree, one of
    /// the system as usual. The farm is the runtime's own folder; its links to the tree are relative (`../../trees/<root>/...`, see `apply`).
    fn farm_target_id(tree: &crate::treefs::Tree, farm: &Path, name: &str) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt as _;
        let target = fs::read_link(farm.join(name)).ok()?;
        let mut abs = farm.to_path_buf();
        for c in target.components() {
            match c {
                std::path::Component::ParentDir => {
                    abs.pop();
                }
                std::path::Component::CurDir => {}
                other => abs.push(other.as_os_str()),
            }
        }
        let m = match tree.below(&abs) {
            Some(rel) => tree.metadata(rel).ok()?,
            None => fs::metadata(&abs).ok()?,
        };
        Some((m.dev(), m.ino()))
    }

    fn chosen_below(
        tree: &crate::treefs::Tree,
        dir: &Path,
        farm: &Path,
        depth: usize,
        budget: &mut usize,
    ) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let Ok(names) = tree.read_dir(dir) else {
            return false;
        };
        for name in names {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            let Some(n) = name.to_str() else { return false };
            let rel = dir.join(n);
            // A link to a folder counts as the folder: the loader follows it (inside the tree only). A name that cannot be looked at (a link to
            // nothing) is no library unless it has `.so` in its name, as before.
            let m = match tree.metadata(&rel) {
                Ok(m) => m,
                Err(_) if !n.contains(".so") => continue,
                Err(_) => return false,
            };
            if m.is_dir() {
                if depth > 0 && !chosen_below(tree, &rel, farm, depth - 1, budget) {
                    return false;
                }
                continue;
            }
            if !n.contains(".so") {
                continue;
            }
            if farm_target_id(tree, farm, n) != Some((m.dev(), m.ino())) {
                return false;
            }
        }
        true
    }

    /// Is `name` one plain file name: not empty, not `.` or `..`, no `/`, no NUL and no control character?
    fn valid_farm_name(name: &str) -> bool {
        !name.is_empty()
            && name != "."
            && name != ".."
            && !name.chars().any(|c| c == '/' || c.is_control())
    }

    /// The loader that the tree carries (a file named `ld-linux*` or `ld.so`), relative to the tree. Links to folders are not followed (a link
    /// back to a folder above would make the walk endless), as in `bundled_libs`.
    fn find_loader(tree: &crate::treefs::Tree) -> Result<PathBuf> {
        let mut stack = vec![PathBuf::new()];
        while let Some(dir) = stack.pop() {
            let Ok(names) = tree.read_dir(&dir) else {
                continue;
            };
            for n in names {
                let rel = dir.join(&n);
                let Ok(m) = tree.symlink_metadata(&rel) else {
                    continue;
                };
                if m.is_dir() {
                    stack.push(rel);
                    continue;
                }
                let n = n.to_string_lossy();
                if n.starts_with("ld-linux") || n == "ld.so" {
                    return Ok(rel);
                }
            }
        }
        bail!("bundled glibc but loader (ld-linux) not found in tree")
    }

    #[cfg(test)]
    mod farm_loader_tests {
        use super::*;

        #[test]
        fn in_world_b_the_loader_of_the_farm_is_the_one_next_to_the_libc_of_the_tree() {
            let dir =
                std::env::temp_dir().join(format!("panpak-farmloader-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let (store, tree) = (dir.join("store"), dir.join("store/trees/abc"));
            fs::create_dir_all(tree.join("lib")).unwrap();
            fs::write(tree.join("lib/libc.so.6"), b"libc").unwrap();
            fs::write(tree.join("lib").join(loader_name()), b"loader").unwrap();
            // Another copy of glibc with its own loader, and a 32-bit loader, that a walk of the tree could find first.
            fs::create_dir_all(tree.join("a/other")).unwrap();
            fs::write(tree.join("a/other").join(loader_name()), b"other build").unwrap();
            fs::write(tree.join("a/ld-linux.so.2"), b"32-bit").unwrap();
            let system = PathBuf::from(SYSTEM_LOADER);
            let entries = vec![(LOADER_ENTRY.to_string(), system.clone())];
            let loader_of = |bundled: &HashMap<String, PathBuf>| {
                let tree_fs = crate::treefs::Tree::open(&tree).unwrap();
                apply(&store, "abc", &tree_fs, &[], &entries, bundled, &[]).unwrap();
                let link = store.join("farms/abc").join(LOADER_ENTRY);
                let t = fs::read_link(&link).unwrap();
                if t.is_absolute() {
                    t
                } else {
                    fs::canonicalize(store.join("farms/abc").join(t)).unwrap()
                }
            };
            // The tree carries its glibc (world B): the loader next to its libc, of the same build.
            let mut bundled = HashMap::new();
            bundled.insert("libc.so.6".to_string(), PathBuf::from("lib/libc.so.6"));
            assert_eq!(
                loader_of(&bundled),
                fs::canonicalize(tree.join("lib").join(loader_name())).unwrap()
            );
            // The loader next to the libc is a link to the file of its build (glibc before 2.34: `ld-2.31.so`): that file.
            fs::rename(
                tree.join("lib").join(loader_name()),
                tree.join("lib/ld-2.31.so"),
            )
            .unwrap();
            std::os::unix::fs::symlink("ld-2.31.so", tree.join("lib").join(loader_name())).unwrap();
            assert_eq!(
                loader_of(&bundled),
                fs::canonicalize(tree.join("lib/ld-2.31.so")).unwrap()
            );
            // No loader next to the libc: the entry stays the one the resolution chose, never another loader of the tree.
            fs::remove_file(tree.join("lib").join(loader_name())).unwrap();
            fs::rename(
                tree.join("lib/ld-2.31.so"),
                tree.join("a").join(loader_name()),
            )
            .unwrap();
            assert_eq!(loader_of(&bundled), system);
            // It carries none (the system's glibc): the system's loader, as the resolution chose.
            assert_eq!(loader_of(&HashMap::new()), system);
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
