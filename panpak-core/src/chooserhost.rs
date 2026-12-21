// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host side of the file dialog: ask the portal for the dialog as a plain client of the session bus, wait for the user, open what was chosen and share
//! it with the app through the document portal. Run by the actor in the outer stub, one dialog at a time per copy of the app.

use crate::dbus::{Connection, Message, Value};
use crate::docshare::{self, Docs, Refused};
use crate::filechooser::{self, Call, Method, MAX_FILES};
use anyhow::{bail, Context, Result};
use std::{path::PathBuf, time::Duration};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
/// The user takes as long as they take; an abandoned dialog ends with the app or the session.
const DIALOG_WAIT: Duration = Duration::from_secs(8 * 3600);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// What the actor knows about the app.
#[derive(Debug, Clone)]
pub struct HostCtx {
    /// `panpak.<id>`.
    pub app_id: String,
    /// The name of the app as the user sees it, for the notifications of the actor.
    pub app_name: String,
    /// `$XDG_RUNTIME_DIR` of the user: the documents appear under `<it>/doc` for the app.
    pub runtime_dir: String,
    /// Folders the app can write on the host (its own, and the user folders and home paths with `rw`): a link inside one of them is not trusted. Set by
    /// the stub when it has worked them out, before the app starts; until then the list is empty.
    pub writable_roots: std::sync::Arc<std::sync::OnceLock<Vec<PathBuf>>>,
    /// The folders that the user gave the app (its user folders and the folders of its home paths), as paths of the host, each with whether the app
    /// can write in it. The dialog may start in one of them when the app asks (`start_folder`). Set by the stub with `writable_roots`.
    pub granted: std::sync::Arc<std::sync::OnceLock<Vec<(PathBuf, bool)>>>,
    /// The home of the user when the app runs in the isolated view: there the app also sees a granted folder at its place below `/panpak/home`.
    pub view_home: Option<PathBuf>,
}

/// Where the isolated view shows the folders of the home that it mounts (`HOME_MOUNTS` of the stub).
pub const VIEW_HOME_MOUNTS: &str = "/panpak/home";

impl HostCtx {
    pub fn roots(&self) -> &[PathBuf] {
        self.writable_roots.get().map_or(&[], Vec::as_slice)
    }

    /// The folder of the host where the dialog starts, for the folder `p` that the app names, or `None` (the dialog starts where it likes).
    ///
    /// Only a folder that the user gave the app, or a folder in one that the app cannot write: the app names it as it sees it (the path of the host,
    /// or in the view its place below `/panpak/home`). In a folder that the app can write, the dialog starts at the given folder itself, never below:
    /// the app could put a link there between this check and the dialog. The path is resolved on the host and must stay inside the given folder; when
    /// it ends below a folder that the app can write (`roots`, such as its own data inside a folder given read-only), the dialog starts at the given
    /// folder, or nowhere when the given folder is itself below one.
    pub fn start_folder(&self, p: &str) -> Option<String> {
        start_folder(
            self.granted.get().map_or(&[], Vec::as_slice),
            self.roots(),
            self.view_home.as_deref(),
            p,
        )
    }
}

fn start_folder(
    granted: &[(PathBuf, bool)],
    roots: &[PathBuf],
    view_home: Option<&std::path::Path>,
    p: &str,
) -> Option<String> {
    use std::path::Path;
    // An absolute path of plain names only (one `/` at the end is allowed): no `.`, `..` or empty names to reason about.
    let t = p.strip_suffix('/').unwrap_or(p);
    if !t.starts_with('/')
        || t.len() > 4096
        || t[1..]
            .split('/')
            .any(|n| n.is_empty() || n == "." || n == "..")
    {
        return None;
    }
    let p = Path::new(t);
    let host = match (view_home, p.strip_prefix(VIEW_HOME_MOUNTS)) {
        (Some(h), Ok(rel)) if !rel.as_os_str().is_empty() => h.join(rel),
        (_, Ok(_)) => return None,
        _ => p.to_path_buf(),
    };
    let holding = || granted.iter().filter(|(g, _)| host.starts_with(g));
    // In a folder that the app can write, even one given read-only inside it, the outermost such folder: its own name is in a folder that the app
    // cannot write. Elsewhere the innermost given folder, which the path must not leave.
    let (root, wanted) = match holding()
        .filter(|(_, w)| *w)
        .min_by_key(|(g, _)| g.components().count())
    {
        Some((g, _)) => (g, g.clone()),
        None => (
            &holding().max_by_key(|(g, _)| g.components().count())?.0,
            host.clone(),
        ),
    };
    let real_root = std::fs::canonicalize(root).ok()?;
    let real = std::fs::canonicalize(&wanted).ok()?;
    if !real.starts_with(&real_root) || !real.is_dir() {
        return None;
    }
    // Every folder that the app can write, resolved: a path strictly below one of them has names that the app could swap for a link.
    let writable: Vec<PathBuf> = roots
        .iter()
        .chain(granted.iter().filter(|(_, w)| *w).map(|(g, _)| g))
        .filter_map(|w| std::fs::canonicalize(w).ok())
        .collect();
    let swappable = |p: &Path| writable.iter().any(|w| p != w && p.starts_with(w));
    let start = if swappable(&real) { real_root } else { real };
    (!swappable(&start))
        .then(|| start.into_os_string().into_string().ok())
        .flatten()
}

/// How a dialog ended.
#[derive(Debug)]
pub enum Outcome {
    /// The user chose: the `a{sv}` of the answer, with the addresses of the shared documents.
    Done(Value),
    /// The user closed the dialog (1) or it ended another way (2), with a line for the log and, when the user should read something, a message.
    Ended {
        code: u32,
        log: String,
        user: Option<String>,
    },
}

fn random_token() -> Result<String> {
    use std::io::Read;
    let mut b = [0u8; 6];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(format!(
        "panpak{}",
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    ))
}

fn handle_of(conn: &Connection, token: &str) -> String {
    format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        conn.unique_name.trim_start_matches(':').replace('.', "_")
    )
}

fn add_match(conn: &mut Connection, path: &str) -> Result<()> {
    let rule = format!(
        "type='signal',interface='org.freedesktop.portal.Request',member='Response',path='{path}'"
    );
    conn.call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "AddMatch",
        vec![Value::str(&rule)],
        vec![],
    )?;
    Ok(())
}

fn version_of_chooser(conn: &mut Connection) -> Result<u32> {
    let r = conn.call(
        PORTAL,
        PORTAL_PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        vec![Value::str(filechooser::IFACE), Value::str("version")],
        vec![],
    )?;
    match r.body.first() {
        Some(Value::Variant(v)) => match **v {
            Value::U32(n) => Ok(n),
            _ => bail!("the version of FileChooser is not a number"),
        },
        _ => bail!("the version of FileChooser was not given"),
    }
}

fn owner_of(conn: &mut Connection, name: &str) -> Result<String> {
    let r = conn.call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        vec![Value::str(name)],
        vec![],
    )?;
    match r.body.first() {
        Some(Value::Str(o)) if o.starts_with(':') => Ok(o.clone()),
        _ => bail!("GetNameOwner: unexpected reply"),
    }
}

fn entries(v: Option<&Value>) -> Vec<(String, Value)> {
    let Some(Value::Array(_, items)) = v else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|e| match e {
            Value::Entry(k, v) => match (&**k, &**v) {
                (Value::Str(k), Value::Variant(inner)) => Some((k.clone(), (**inner).clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn ended(code: u32, log: impl Into<String>) -> Outcome {
    Outcome::Ended {
        code,
        log: log.into(),
        user: None,
    }
}

/// Show the dialog and share what the user chose. Never panics on what the portal says.
pub fn run(ctx: &HostCtx, call: &Call) -> Outcome {
    match run_inner(ctx, call) {
        Ok(o) => o,
        Err(e) => {
            let user = e.downcast_ref::<Refused>().map(|r| r.0.clone());
            Outcome::Ended {
                code: 2,
                log: format!("{e:#}"),
                user,
            }
        }
    }
}

fn run_inner(ctx: &HostCtx, call: &Call) -> Result<Outcome> {
    let mut conn = Connection::session(CALL_TIMEOUT).context("cannot reach the session bus")?;
    let owner = owner_of(&mut conn, PORTAL).context("the desktop portal is not running")?;
    let version = version_of_chooser(&mut conn).context("the portal has no file chooser")?;
    if call.method == Method::SaveFiles && version < 4 {
        bail!("the portal's FileChooser is version {version}: SaveFiles needs 4");
    }
    let token = random_token()?;
    let mut handle = handle_of(&conn, &token);
    add_match(&mut conn, &handle)?;
    let r = conn.call(
        PORTAL,
        PORTAL_PATH,
        filechooser::IFACE,
        call.method.name(),
        filechooser::portal_args(call, &token),
        vec![],
    )?;
    if let Some(Value::Path(h)) = r.body.first() {
        if *h != handle {
            handle = h.clone();
            add_match(&mut conn, &handle)?;
        }
    }
    let want = handle.clone();
    let sig: Option<Message> = conn.wait_signal(DIALOG_WAIT, |m| {
        m.interface.as_deref() == Some("org.freedesktop.portal.Request")
            && m.member.as_deref() == Some("Response")
            && m.path.as_deref() == Some(want.as_str())
            && m.sender.as_deref() == Some(owner.as_str())
    })?;
    let Some(sig) = sig else {
        return Ok(ended(2, "the dialog was not answered in time"));
    };
    let (Some(Value::U32(code)), results) = (sig.body.first(), sig.body.get(1)) else {
        bail!("Response: unexpected body")
    };
    if *code != 0 {
        return Ok(ended(
            (*code).min(2),
            format!("the dialog ended with code {code}"),
        ));
    }
    let results = entries(results);
    let uris: Vec<String> = match results.iter().find(|(k, _)| k == "uris") {
        Some((_, Value::Array(_, items))) => items
            .iter()
            .filter_map(|i| {
                if let Value::Str(s) = i {
                    Some(s.clone())
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    if uris.is_empty() {
        return Ok(ended(1, "the dialog gave no files"));
    }
    if uris.len() > MAX_FILES {
        bail!("the dialog gave {} files: at most {MAX_FILES}", uris.len());
    }
    let paths: Vec<PathBuf> = uris
        .iter()
        .map(|u| filechooser::file_uri_to_path(u))
        .collect::<Result<_>>()
        .context("the portal gave an address that is not a file")?;
    // What the app can already reach (under a folder it can write) is given as the real address: no document, nothing opened by the host.
    let mut out_uris: Vec<String> = vec![String::new(); paths.len()];
    let mut to_share: Vec<usize> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        match docshare::under_roots(p, ctx.roots()) {
            Some(real) => out_uris[i] = docshare::real_uri(&real),
            None => to_share.push(i),
        }
    }
    if !to_share.is_empty() {
        let mut docs_conn = conn;
        let dv = docshare::documents_version(&mut docs_conn)
            .context("the document portal is not running")?;
        // The places where a link may be the app's doing: its own folders, and the folders the user gave it through the portal with write.
        let mut link_roots = ctx.roots().to_vec();
        link_roots.extend(
            docshare::granted_dirs(&mut docs_conn, &ctx.app_id)
                .context("cannot read the folders given to the app")?,
        );
        let mut docs = Docs {
            conn: &mut docs_conn,
            version: dv,
            app_id: &ctx.app_id,
        };
        match call.method {
            Method::OpenFile => {
                let items: Vec<docshare::Opened> = to_share
                    .iter()
                    .map(|&i| docshare::open_existing(&paths[i], &link_roots))
                    .collect::<Result<_>>()?;
                let ids = docs.share_existing(&items, call.writable)?;
                for ((&i, it), id) in to_share.iter().zip(&items).zip(&ids) {
                    out_uris[i] = filechooser::document_uri(&ctx.runtime_dir, id, &it.name);
                }
            }
            Method::SaveFile | Method::SaveFiles => {
                for &i in &to_share {
                    let p = &paths[i];
                    let (parent, name) = docshare::open_parent(p, &link_roots)?;
                    // An existing link under the chosen name is how an app would redirect a save: refused, as for an open.
                    if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
                        return Err(Refused(docshare::link_message(p)).into());
                    }
                    let id = docs.share_new(&parent, &name)?;
                    out_uris[i] = filechooser::document_uri(&ctx.runtime_dir, &id, &name);
                }
            }
        }
    }
    Ok(Outcome::Done(filechooser::result_dict(&out_uris, &results)))
}

// ---- Files dropped on the app (drag and drop) -----------------------------------------------------------------------

const FILE_TRANSFER: &str = "org.freedesktop.portal.FileTransfer";
const DOCS_PATH: &str = "/org/freedesktop/portal/documents";
/// The most files of one drag: far above what a person drags, only against abuse.
pub const MAX_DROP_FILES: usize = 4096;
/// Descriptors in one call of the document portal: GTK sends 16, to stay below the limit of the bus for one message.
const FDS_PER_CALL: usize = 16;

/// What became of a drag.
#[derive(Debug)]
pub enum Dropped {
    /// The addresses of the files for the app, in the order of the drag.
    Files(Vec<String>),
    /// Nothing given: a line for the log and, when the user should read something, a message.
    Ended { log: String, user: Option<String> },
}

/// The files of a drag, for the app: `RetrieveFiles` with the key, asked on the host as a host program (the portal then answers with the real paths,
/// and stops the transfer when it was started with `autostop`, as GTK, Qt and Chromium do), then each file opened here and shared with the app for the
/// session, as the file dialog does. A file the app can already reach (under a folder it can write) is given as its real path. Never panics on what the
/// portal says.
pub fn retrieve(ctx: &HostCtx, key: &str) -> Dropped {
    match retrieve_inner(ctx, key) {
        Ok(f) => Dropped::Files(f),
        Err(e) => Dropped::Ended {
            log: format!("{e:#}"),
            user: e.downcast_ref::<Refused>().map(|r| r.0.clone()),
        },
    }
}

fn retrieve_inner(ctx: &HostCtx, key: &str) -> Result<Vec<String>> {
    let mut conn = Connection::session(CALL_TIMEOUT).context("cannot reach the session bus")?;
    let r = conn
        .call(
            docshare::DOCUMENTS,
            DOCS_PATH,
            FILE_TRANSFER,
            "RetrieveFiles",
            vec![Value::str(key), Value::Array("{sv}".into(), Vec::new())],
            vec![],
        )
        .context("RetrieveFiles")?;
    let paths: Vec<PathBuf> = match r.body.first() {
        Some(Value::Array(_, items)) if items.len() <= MAX_DROP_FILES => items
            .iter()
            .map(|v| match v {
                Value::Str(p) if p.starts_with('/') && !p.contains('\0') => Ok(PathBuf::from(p)),
                _ => bail!("RetrieveFiles gave something that is not a path"),
            })
            .collect::<Result<_>>()?,
        Some(Value::Array(_, items)) => {
            bail!(
                "the drag has {} files: at most {MAX_DROP_FILES}",
                items.len()
            )
        }
        _ => bail!("RetrieveFiles: unexpected reply"),
    };
    if paths.is_empty() {
        bail!("the drag has no files");
    }
    let mut out: Vec<String> = vec![String::new(); paths.len()];
    let mut to_share: Vec<usize> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        match docshare::under_roots(p, ctx.roots()) {
            Some(real) => out[i] = docshare::real_uri(&real),
            None => to_share.push(i),
        }
    }
    if !to_share.is_empty() {
        // What the app does not reach yet: the destination decides (a link the app made is never seen: the sender opened the file through it). It is
        // decided on the object that was opened (below), so a link put in place after a first look changes nothing. Without a known home folder
        // nothing is given: the rules of hidden places, of the home and of the main folders could not hold.
        let Some(home) = dirs::home_dir().and_then(|h| std::fs::canonicalize(h).ok()) else {
            bail!("the home folder is not known, so nothing of the drag is given");
        };
        let mains = main_folders(&home);
        let Ok(runtime) = std::fs::canonicalize(&ctx.runtime_dir) else {
            bail!("the runtime folder of the user is not known, so nothing of the drag is given");
        };
        let dv =
            docshare::documents_version(&mut conn).context("the document portal is not running")?;
        let mut link_roots = ctx.roots().to_vec();
        link_roots.extend(
            docshare::granted_dirs(&mut conn, &ctx.app_id)
                .context("cannot read the folders given to the app")?,
        );
        // Every file is opened and checked before any is shared: a drag that is refused gives nothing, not the files before the refused one. Each
        // object is shared through the descriptor that was checked, so nothing is looked up again.
        ensure_descriptors(to_share.len());
        let mut items: Vec<docshare::Opened> = Vec::with_capacity(to_share.len());
        for &i in &to_share {
            let it = docshare::open_existing(&paths[i], &link_roots)?;
            let real = opened_path(&it)?;
            if let Some(why) = drop_problem(
                &ctx.app_name,
                &real,
                it.is_dir,
                Some(&home),
                Some(&runtime),
                &mains,
            ) {
                return Err(Refused(why).into());
            }
            items.push(it);
        }
        // A few at a time: the descriptors of one call stay below the limit of the bus.
        for (part, opened) in to_share
            .chunks(FDS_PER_CALL)
            .zip(items.chunks(FDS_PER_CALL))
        {
            let mut docs = Docs {
                conn: &mut conn,
                version: dv,
                app_id: &ctx.app_id,
            };
            let ids = docs.share_dropped(opened)?;
            for ((&i, it), id) in part.iter().zip(opened).zip(&ids) {
                out[i] = filechooser::document_uri(&ctx.runtime_dir, id, &it.name);
            }
        }
    }
    Ok(out)
}

/// Room for `n` more descriptors: the soft limit of this process is raised towards its hard limit when it is lower than what a drag of `n`
/// files holds open at once (an O_PATH descriptor for each, while all are checked). Best effort: when it cannot be raised, an open fails with
/// an error and nothing of the drag is given.
fn ensure_descriptors(n: usize) {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct given.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return;
    }
    let want = (n as libc::rlim_t).saturating_add(256);
    if lim.rlim_cur < want {
        lim.rlim_cur = want.min(lim.rlim_max);
        // SAFETY: setrlimit reads the struct given; a soft limit at most the hard one is always allowed.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) };
    }
}

/// Where an opened file or folder is, from its descriptor (`/proc/self/fd`): the object that will be shared, whatever links led to it.
fn opened_path(it: &docshare::Opened) -> Result<PathBuf> {
    use std::os::fd::AsRawFd;
    let p = std::fs::read_link(format!("/proc/self/fd/{}", it.fd.as_raw_fd()))
        .context("cannot tell where a dragged file is")?;
    // A file that was deleted meanwhile is named with " (deleted)": it is not given.
    if !p.is_absolute() || p.as_os_str().as_encoded_bytes().ends_with(b" (deleted)") {
        bail!("cannot tell where a dragged file is");
    }
    Ok(p)
}

/// What counts as the main folders of the user (desktop, documents, downloads, music, pictures, videos), as they are on disk.
#[derive(Debug, PartialEq, Eq)]
enum Mains {
    /// From `user-dirs.dirs`, or the default names.
    Listed(Vec<PathBuf>),
    /// `user-dirs.dirs` is there but could not be read whole: every folder directly in the home folder counts.
    Unknown,
}

fn main_folders(home: &std::path::Path) -> Mains {
    use std::io::Read;
    const MAX: u64 = 64 << 10;
    let Some(file) = dirs::config_dir().map(|c| c.join("user-dirs.dirs")) else {
        return Mains::Listed(main_folders_from(None, home));
    };
    let text = match std::fs::File::open(&file) {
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
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
            .collect(),
    )
}

/// The main folders that the text of `user-dirs.dirs` names, or the default name of each one it does not name. This reading only refuses, so it
/// is wider than the one that grants folders (`userdirs`): a folder outside the home folder counts too, and a line it does not understand is
/// skipped. A folder pointed at the home folder itself is left out (the rule of the home covers it).
fn main_folders_from(text: Option<&str>, home: &std::path::Path) -> Vec<PathBuf> {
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

/// A text for a notification: a control character, or one that turns the direction of the text, becomes `?`; the three characters of markup are
/// written as entities, since notification services may read markup in the body; at most 200 characters.
fn clean_text(s: &str) -> String {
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
fn shown(real: &std::path::Path, home: Option<&std::path::Path>) -> String {
    clean_text(&match home.and_then(|h| real.strip_prefix(h).ok()) {
        Some(rel) => format!("~/{}", rel.display()),
        None => real.display().to_string(),
    })
}

/// Why a file or folder of a drag, which the app does not reach yet, is not given: a place of the system (`/proc`, `/sys`, `/dev`, the runtime
/// folder of the user), anything hidden in the home folder, the home folder or a folder that holds it, a main folder as a whole. `None` for anything else. `real` is the destination with its links followed.
fn drop_problem(
    name: &str,
    real: &std::path::Path,
    is_dir: bool,
    home: Option<&std::path::Path>,
    runtime_dir: Option<&std::path::Path>,
    mains: &Mains,
) -> Option<String> {
    use crate::{i18n, messages as m};
    let name = || ("name", clean_text(name));
    let place = || vec![name(), ("place", shown(real, home))];
    // The runtime folder of the user (`$XDG_RUNTIME_DIR`) and all it holds: the sockets of the keyring and of GnuPG, the folder of the document
    // portal with the documents of other apps. Not `/run` as a whole: removable drives are under `/run/media`. What is inside its `gvfs`
    // folder passes: the network shares and the other mounts of GVfs, which the file manager shows as ordinary folders (owner decision of
    // 2026-12-21); the `gvfs` folder itself, as a whole, does not.
    let in_runtime = runtime_dir.is_some_and(|r| {
        let gvfs = r.join("gvfs");
        real.starts_with(r) && !(real.starts_with(&gvfs) && real != gvfs)
    });
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|p| real.starts_with(p))
        || in_runtime
    {
        return Some(i18n::fill(&i18n::tr(m::DROP_SYSTEM), &place()));
    }
    if let Some(h) = home {
        if h.starts_with(real) {
            return Some(i18n::fill(&i18n::tr(m::DROP_HOME), &[name()]));
        }
        if let Ok(rel) = real.strip_prefix(h) {
            if rel
                .components()
                .next()
                .is_some_and(|c| c.as_os_str().as_encoded_bytes().first() == Some(&b'.'))
            {
                return Some(i18n::fill(&i18n::tr(m::DROP_HIDDEN), &place()));
            }
        }
    }
    let main = match mains {
        Mains::Listed(list) => list.iter().any(|f| f == real),
        Mains::Unknown => is_dir && home.is_some_and(|h| real.parent() == Some(h)),
    };
    if main {
        let folder = real
            .file_name()
            .map_or_else(String::new, |n| clean_text(&n.to_string_lossy()));
        return Some(i18n::fill(
            &i18n::tr(m::DROP_MAIN),
            &[name(), ("folder", folder)],
        ));
    }
    None
}

/// Tell the user something in a notification of the desktop (a refused file, a failed argument). Best effort.
pub fn notify(summary: &str, body: &str) {
    let Ok(mut conn) = Connection::session(CALL_TIMEOUT) else {
        return;
    };
    let args = vec![
        Value::str("Panpak"),
        Value::U32(0),
        Value::str("dialog-warning-symbolic"),
        Value::str(summary),
        Value::str(body),
        Value::Array("s".into(), Vec::new()),
        Value::Array("{sv}".into(), Vec::new()),
        Value::I32(10_000),
    ];
    let _ = conn.call(
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        args,
        vec![],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    #[test]
    fn a_drag_never_gives_a_place_of_the_system_a_hidden_folder_the_home_or_a_main_folder() {
        let home = Path::new("/home/u");
        // A localized name (Italian for Pictures) on purpose: the rule takes the names of user-dirs.dirs.
        let mains = Mains::Listed(vec![
            PathBuf::from("/home/u/Immagini"),
            PathBuf::from("/home/u/Documents"),
        ]);
        let why = |p: &str| {
            crate::i18n::in_english(|| {
                drop_problem(
                    "Example",
                    Path::new(p),
                    !p.ends_with(".txt") && !p.contains("id_"),
                    Some(home),
                    Some(Path::new("/run/user/1000")),
                    &mains,
                )
            })
        };
        assert!(why("/proc/self/environ").unwrap().contains(
            "Example cannot receive /proc/self/environ by drag and drop: it is part of the system"
        ));
        assert!(why("/dev/shm").is_some() && why("/sys").is_some());
        // The runtime folder of the user and all it holds (the documents of the portal too) are part of the system; removable drives are not.
        for p in [
            "/run/user/1000",
            "/run/user/1000/keyring/control",
            "/run/user/1000/doc/4f2a/secret.txt",
            "/run/user/1000/gvfs",
        ] {
            assert!(why(p).unwrap().contains("part of the system"), "{p}");
        }
        let hidden = why("/home/u/.ssh/id_ed25519").unwrap();
        assert!(
            hidden.contains("~/.ssh/id_ed25519") && hidden.contains("hidden in your home folder"),
            "{hidden}"
        );
        assert!(why("/home/u/.config").is_some() && why("/home/u/.bashrc").is_some());
        assert!(why("/home/u").unwrap().contains("whole home folder"));
        assert!(why("/home").is_some() && why("/").is_some());
        let main = why("/home/u/Immagini").unwrap();
        assert!(
            main.contains("whole Immagini folder") && main.contains("Choose Folder"),
            "{main}"
        );
        // Files and folders inside a main folder, a hidden name deeper down, and places out of the home pass.
        for ok in [
            "/run/media/u/USB/f.txt",
            "/run/user/1000/gvfs/sftp:host=localhost/f.txt",
            "/run/user/1000/gvfs/smb-share:server=nas,share=photos",
            "/media/u/USB/f.txt",
            "/run/user/10000",
            "/home/u/Immagini/2026",
            "/home/u/Documents/a.txt",
            "/home/u/src/x/.git",
            "/home/uu",
            "/srv/share/f",
            "/tmp/f",
        ] {
            assert_eq!(why(ok), None, "{ok}");
        }
        // Control characters of a name are not shown as they are.
        assert!(why("/home/u/.x\u{1b}[2J").unwrap().contains("~/.x?[2J"));
    }

    #[test]
    fn the_rule_reads_the_object_that_was_opened_not_the_path() {
        let base = std::env::temp_dir().join(format!("panpak-opened-{}", std::process::id()));
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".secret/keys")).unwrap();
        std::fs::create_dir_all(home.join("Dragged")).unwrap();
        // A folder of the path swapped for a link after a first look (the case of a race): the path has no hidden name, but the object it opens is
        // inside the hidden folder, and that is what the rule sees.
        symlink(home.join(".secret"), home.join("Dragged/ordinary-name")).unwrap();
        let it = docshare::open_existing(&home.join("Dragged/ordinary-name/keys"), &[]).unwrap();
        let real = opened_path(&it).unwrap();
        assert_eq!(
            real,
            std::fs::canonicalize(home.join(".secret/keys")).unwrap()
        );
        let home = std::fs::canonicalize(&home).unwrap();
        let why = crate::i18n::in_english(|| {
            drop_problem(
                "Example",
                &real,
                it.is_dir,
                Some(&home),
                None,
                &Mains::Listed(Vec::new()),
            )
        });
        assert!(why.unwrap().contains("hidden in your home folder"));
        let _ = std::fs::remove_dir_all(&base);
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
        // The localized names of a file as xdg-user-dirs writes it (Italian, as Fedora writes it), with an unknown key that is not taken.
        let it = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Scrivania\"\nXDG_DOWNLOAD_DIR=\"$HOME/Scaricati\"\nXDG_TEMPLATES_DIR=\"$HOME/Modelli\"\n\
                  XDG_DOCUMENTS_DIR=\"$HOME/Documenti\"\nXDG_MUSIC_DIR=\"$HOME/Musica\"\nXDG_PICTURES_DIR=\"$HOME/Immagini\"\nXDG_VIDEOS_DIR=\"$HOME/Video\"\n";
        assert_eq!(
            names(Some(it)),
            [
                "/home/u/Scrivania",
                "/home/u/Documenti",
                "/home/u/Scaricati",
                "/home/u/Musica",
                "/home/u/Immagini",
                "/home/u/Video"
            ]
        );
        // A folder outside the home counts (this reading only refuses); one pointed at the home is left out; a line not understood is skipped and
        // the default name stays; the last line of a key wins.
        // Spaces around `=`, as GLib reads them.
        assert!(names(Some("XDG_PICTURES_DIR = \"$HOME/Bilder\"\n"))
            .contains(&"/home/u/Bilder".to_string()));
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
        // A file that is there but cannot be read whole: every folder directly in the home counts as a main folder.
        let why = |p: &str| {
            crate::i18n::in_english(|| {
                drop_problem(
                    "Example",
                    Path::new(p),
                    !p.ends_with(".txt"),
                    Some(home),
                    None,
                    &Mains::Unknown,
                )
            })
        };
        assert!(why("/home/u/Bilder")
            .unwrap()
            .contains("whole Bilder folder"));
        assert_eq!(why("/home/u/Bilder/2026"), None);
        assert_eq!(why("/home/u/notes.txt"), None);
    }

    #[test]
    fn a_path_in_a_notification_has_no_markup_and_no_turn_of_direction() {
        let shown = shown(Path::new("/srv/<b>a&b</b>\u{202e}txt.exe"), None);
        assert_eq!(shown, "/srv/&lt;b&gt;a&amp;b&lt;/b&gt;?txt.exe");
    }

    /// A home with a writable `Downloads`, a read-only `Music` and an ungiven `Private`, in a folder of the test.
    fn lab(tag: &str) -> (PathBuf, Vec<(PathBuf, bool)>) {
        let home = std::env::temp_dir().join(format!("panpak-start-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in ["Downloads/sub", "Music/album", "Private/secret"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let granted = vec![(home.join("Downloads"), true), (home.join("Music"), false)];
        (home, granted)
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn the_dialog_starts_in_a_given_folder_only() {
        let (home, g) = lab("given");
        let real = |p: &Path| s(&std::fs::canonicalize(p).unwrap());
        // A given folder, by its path or, in the view, by its place below /panpak/home.
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Downloads"))),
            Some(real(&home.join("Downloads")))
        );
        assert_eq!(
            start_folder(
                &g,
                &[],
                Some(&home),
                &format!("{VIEW_HOME_MOUNTS}/Downloads")
            ),
            Some(real(&home.join("Downloads")))
        );
        // A folder inside a read-only given folder: there.
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Music/album"))),
            Some(real(&home.join("Music/album")))
        );
        // Inside a writable given folder: the given folder itself, never below (a link could be put there in between).
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Downloads/sub"))),
            Some(real(&home.join("Downloads")))
        );
        // Not given, the home itself, a file, a missing folder, relative paths, `..` and `.`: dropped.
        for p in [
            s(&home.join("Private")),
            s(&home.join("Private/secret")),
            s(&home),
            "/etc".to_string(),
            s(&home.join("Music/missing")),
            "Downloads".to_string(),
            format!("{}/Downloads/../Private", s(&home)),
            format!("{}/Music/./album", s(&home)),
            format!("{}/Music//album", s(&home)),
            "/".to_string(),
            VIEW_HOME_MOUNTS.to_string(),
            format!("{VIEW_HOME_MOUNTS}/Private"),
            format!("{VIEW_HOME_MOUNTS}/../etc"),
        ] {
            assert_eq!(start_folder(&g, &[], Some(&home), &p), None, "{p}");
        }
        std::fs::write(home.join("Music/song"), b"x").unwrap();
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Music/song"))),
            None
        );
        // Without the view, /panpak/home means nothing.
        assert_eq!(
            start_folder(&g, &[], None, &format!("{VIEW_HOME_MOUNTS}/Music")),
            None
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_link_never_takes_the_dialog_out_of_the_given_folder() {
        let (home, g) = lab("link");
        // A link in a read-only given folder that leads out of it (put there by the user or by another program): dropped.
        symlink(home.join("Private"), home.join("Music/out")).unwrap();
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Music/out"))),
            None
        );
        // A link inside a writable given folder: the dialog starts at the given folder, whatever the link leads to.
        symlink(home.join("Private"), home.join("Downloads/out")).unwrap();
        let downloads = s(&std::fs::canonicalize(home.join("Downloads")).unwrap());
        assert_eq!(
            start_folder(&g, &[], Some(&home), &s(&home.join("Downloads/out"))),
            Some(downloads.clone())
        );
        // A folder that the app can write inside a folder given read-only (its own data, with XDG_DATA_HOME there): never below it, the dialog
        // starts at the given folder; a given folder that is itself below one is dropped.
        std::fs::create_dir_all(home.join("Music/data/app/sub")).unwrap();
        let own = vec![home.join("Music/data/app")];
        let music = s(&std::fs::canonicalize(home.join("Music")).unwrap());
        assert_eq!(
            start_folder(&g, &own, Some(&home), &s(&home.join("Music/data/app/sub"))),
            Some(music.clone())
        );
        assert!(
            start_folder(&g, &own, Some(&home), &s(&home.join("Music/album")))
                .is_some_and(|p| p.ends_with("Music/album"))
        );
        let inside = vec![(home.join("Music/data/app/sub"), false)];
        assert_eq!(
            start_folder(
                &inside,
                &own,
                Some(&home),
                &s(&home.join("Music/data/app/sub"))
            ),
            None
        );
        // A link of the user in a folder given read-only that leads into a folder the app can write: the given folder.
        symlink(home.join("Music/data/app/sub"), home.join("Music/to-own")).unwrap();
        assert_eq!(
            start_folder(&g, &own, Some(&home), &s(&home.join("Music/to-own"))),
            Some(music)
        );
        // A read-only folder given inside a writable one counts as writable: its own name could be swapped.
        let nested = vec![
            (home.join("Downloads"), true),
            (home.join("Downloads/sub"), false),
        ];
        assert_eq!(
            start_folder(&nested, &[], Some(&home), &s(&home.join("Downloads/sub"))),
            Some(downloads)
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
